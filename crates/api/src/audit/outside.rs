//! The signed heads of all chains, kept outside the database once a day and on demand: a file in a folder, a mail, or both. Whoever
//! controls the database can make its chains look whole again after cutting them, but not change what was saved here.

use super::{compare, covers_nothing, heads};
use crate::background;
use crate::crypto::sha256_hex;
use crate::db::{Scope, Tx};
use crate::error::Result;
use crate::mail::{self, Mail, Recipient};
use crate::measures::health::ahead;
use crate::measures::raise;
use crate::state::AppState;
use crate::util::{now, parse_time, start_of_today, text, text_opt};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const FOLDER: &str = "heads:folder";
const COMPARED: &str = "heads:compared";
/// So long may pass without a saved copy before somebody is told.
const OVERDUE: Duration = Duration::days(2);
/// Far more than the heads of any installation take.
const LARGEST: u64 = 32 * 1024 * 1024;

fn day() -> String {
    start_of_today().date().to_string()
}
fn file_name(day: &str) -> String {
    format!("heads-{day}.json")
}
/// For a file that is made on demand: the day and the time to the millisecond, so that it has a name of its own.
fn moment() -> String {
    let t = now().to_offset(start_of_today().offset());
    format!("{}-{:02}{:02}{:02}{:03}", t.date(), t.hour(), t.minute(), t.second(), t.millisecond())
}
/// The day and the time in the name of a file of heads. The daily one has no time.
fn stamp(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("heads-")?.strip_suffix(".json")?;
    let (day, time) = if rest.len() == 10 { (rest, "") } else { (rest.get(..10)?, rest.get(10..)?.strip_prefix('-')?) };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let right = day.bytes().all(|b| b.is_ascii_digit() || b == b'-') && digits(time) && matches!(time.len(), 0 | 9);
    right.then_some((day, time))
}

/// Writes a file that is either whole or not there. False when there is one by that name already: it is never replaced.
fn create(folder: &Path, name: &str, data: &str) -> io::Result<bool> {
    let path = folder.join(name);
    if path.try_exists()? {
        return Ok(false);
    }
    let write = |path: &Path| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o444).open(path)?;
        f.write_all(data.as_bytes())?;
        f.sync_all()
    };
    let draft = folder.join(format!(".{name}.{}", Uuid::new_v4()));
    let result = write(&draft).and_then(|()| match std::fs::hard_link(&draft, &path) {
        // Some network folders have no hard links.
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => write(&path),
        other => other,
    });
    let _ = std::fs::remove_file(&draft);
    match result {
        Ok(()) => std::fs::File::open(folder)?.sync_all().map(|()| true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}
/// Every file of heads in the folder, the oldest first by the day and time in the names.
fn saved_files(folder: &Path) -> io::Result<Vec<String>> {
    let mut names = vec![];
    for entry in std::fs::read_dir(folder)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if stamp(&name).is_some() {
            names.push(name);
        }
    }
    names.sort_by(|a, b| stamp(a).cmp(&stamp(b)));
    Ok(names)
}
/// The files to compare with: the oldest and the newest that say anything. When the newest is of a day that has not come yet,
/// the clock was wrong once; the newest up to today then counts as well, or nothing newer would be looked at for years.
fn ends(folder: &Path, today: &str, empty: impl Fn(&Value) -> bool) -> io::Result<Vec<(String, Option<Value>)>> {
    let names = saved_files(folder)?;
    let first = |names: &mut dyn Iterator<Item = &String>| {
        names.map(|n| (n.clone(), read(&folder.join(n)))).find(|(_, saved)| !saved.as_ref().is_some_and(&empty))
    };
    let past = |n: &&String| stamp(n).is_some_and(|(day, _)| day <= today);
    let mut found: Vec<(String, Option<Value>)> = vec![];
    for one in [first(&mut names.iter()), first(&mut names.iter().rev().filter(past)), first(&mut names.iter().rev())] {
        if let Some(one) = one.filter(|o| found.iter().all(|f| f.0 != o.0)) {
            found.push(one);
        }
    }
    Ok(found)
}
fn read(path: &Path) -> Option<Value> {
    let small = std::fs::metadata(path).ok()?.len() <= LARGEST;
    small.then(|| std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()))?
}

async fn remember(conn: &mut PgConnection, key: &str, value: &Value) -> Result<()> {
    sqlx::query("INSERT INTO settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = $2, updated_at = now()")
        .bind(key)
        .bind(value)
        .execute(conn)
        .await?;
    Ok(())
}
async fn remembered(conn: &mut PgConnection, key: &str) -> Result<Value> {
    let value: Option<Option<Value>> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = $1").bind(key).fetch_optional(conn).await?;
    Ok(value.flatten().unwrap_or_default())
}

/// The first few problems. None when there are none.
fn in_words<'a>(problems: impl Iterator<Item = &'a str>) -> Option<String> {
    let some: Vec<&str> = problems.take(5).collect();
    (!some.is_empty()).then(|| some.join("; "))
}

/// Compares the chains with the oldest and the newest file in the folder. What it finds goes into the platform's log once.
pub async fn check(state: &AppState) -> Result<()> {
    let Some(folder) = state.cfg.heads_dir.clone() else { return Ok(()) };
    let own = state.clone();
    let files = tokio::task::spawn_blocking(move || ends(&folder, &day(), |saved| covers_nothing(&own.signing, saved)))
        .await
        .map_err(crate::error::AppError::internal)?;
    // A folder that cannot be read is reported when the next file cannot be written.
    let Ok(files) = files else { return Ok(()) };
    let mut tx = Tx::system(state).await?;
    let mut problems = vec![];
    for (name, saved) in &files {
        let found = match saved {
            Some(saved) => compare(&mut tx, &state.signing, saved).await?,
            None => vec!["the file is damaged".into()],
        };
        problems.extend(found.into_iter().map(|p| format!("{name}: {p}")));
    }
    let before = remembered(&mut tx, COMPARED).await?;
    let names: Vec<&String> = files.iter().map(|f| &f.0).collect();
    remember(&mut tx, COMPARED, &json!({"at": text(now()), "files": names, "problems": problems})).await?;
    if let Some(words) = in_words(problems.iter().map(String::as_str)) {
        raise::raise(&mut tx, state, &raise::heads_differ(&words)).await?;
    }
    if !problems.is_empty() && before["problems"] != json!(problems) {
        tx.audit(None, "audit.heads_differ", ("audit_log", ""), json!({"files": names, "problems": problems}));
        state.system_event(
            "error",
            "audit",
            "heads_differ",
            json!({"files": names}),
            "The audit logs do not match the heads saved outside the database.",
        );
    }
    tx.commit().await
}

/// What came of saving. None: not set up. Ok(true): done now, Ok(false): today's was already there, or there is nothing to save yet.
pub struct Saved {
    /// No log has an entry yet.
    pub nothing: bool,
    pub folder: Option<std::result::Result<bool, String>>,
    pub mail: Option<std::result::Result<bool, String>>,
}
/// Saves today's heads where that has not been done yet. On demand: saves them now, beside what is there already.
pub async fn save(state: &AppState, actor: &str, on_demand: bool) -> Result<Saved> {
    let (today, mut saved) = (day(), Saved { nothing: false, folder: None, mail: None });
    let mut name = if on_demand { moment() } else { today.clone() };
    let mut tx = Tx::system(state).await?;
    let mailed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM mail_outbox WHERE kind = $1 AND status IN ('pending', 'sent') AND created_at >= $2 AND created_at < $2 + interval '1 day')",
    )
    .bind(mail::HEADS)
    .bind(start_of_today())
    .fetch_one(&mut *tx)
    .await?;
    drop(tx);
    let there = match state.cfg.heads_dir.clone() {
        Some(_) if on_demand => false,
        Some(folder) => {
            let (own, today) = (state.clone(), today.clone());
            // Today's file, whether it says nothing, and whether another one of today says something.
            let look = move || {
                let says = |n: &str| !read(&folder.join(n)).is_some_and(|v| covers_nothing(&own.signing, &v));
                let daily = file_name(&today);
                let exists = folder.join(&daily).try_exists().unwrap_or(false);
                let mut others = saved_files(&folder).unwrap_or_default();
                others.retain(|n| *n != daily && stamp(n).is_some_and(|(d, _)| d == today));
                (exists, exists && !says(&daily) && !others.iter().any(|n| says(n)))
            };
            let (exists, useless) = tokio::task::spawn_blocking(look).await.map_err(crate::error::AppError::internal)?;
            if useless {
                // Made before the setup by an earlier version. It is never replaced, so today's heads go beside it.
                name = moment();
            }
            exists && !useless
        }
        None => true,
    };
    let to_mail = state.cfg.heads_to.as_deref().filter(|_| on_demand || !mailed);
    if state.cfg.heads_dir.is_some() {
        saved.folder = Some(Ok(false));
    }
    if state.cfg.heads_to.is_some() {
        saved.mail = Some(Ok(false));
    }
    if there && to_mail.is_none() {
        return Ok(saved);
    }
    background::seal(state).await?;
    let mut tx = Tx::begin(state, Scope::System, actor.to_owned()).await?;
    let file = heads(&mut tx, &state.signing, None, false).await?;
    let chains = file["chains"].as_array().map_or(0, Vec::len);
    if chains == 0 {
        // A file from before the setup would stand for the whole first day and prove nothing about it.
        saved.nothing = true;
        return Ok(saved);
    }
    let data = serde_json::to_string_pretty(&file)?;
    let mut detail = json!({"sha256": sha256_hex(data.as_bytes()), "chains": chains});
    if let Some(folder) = state.cfg.heads_dir.clone().filter(|_| !there) {
        let (path, copy) = (file_name(&name), data.clone());
        detail["file"] = path.as_str().into();
        let written = tokio::task::spawn_blocking(move || create(&folder, &path, &copy)).await.map_err(crate::error::AppError::internal)?;
        let before = remembered(&mut tx, FOLDER).await?;
        let (at, error) = match &written {
            Ok(_) => (json!(text(now())), None),
            Err(e) => (before["at"].clone(), Some(format!("The folder for the audit heads cannot be written ({}).", e.kind()))),
        };
        remember(&mut tx, FOLDER, &json!({"at": at, "error": error})).await?;
        if let Some(e) = &error {
            detail["file"] = Value::Null;
            if before["error"] != json!(error) {
                state.system_event("error", "audit", "heads_not_saved", json!({}), e.clone());
            }
        }
        saved.folder = Some(error.map_or(Ok(written.unwrap_or(false)), Err));
    }
    if let Some(to) = to_mail {
        saved.mail = Some(if mail::configured(&mut tx, state).await?.is_none() {
            Err("No e-mail transport is set up.".into())
        } else {
            // This one takes the place of those that a wrong clock dated ahead.
            sqlx::query("DELETE FROM mail_outbox WHERE kind = $1 AND greatest(created_at, finished_at) > now() + interval '5 minutes'")
                .bind(mail::HEADS)
                .execute(&mut *tx)
                .await?;
            let message = Mail::Heads { day: &name, file: &data, chains };
            detail["mail_id"] = json!(mail::enqueue(&mut tx, state, Recipient { user_id: None, email: to, locale: "en" }, message).await?);
            Ok(true)
        });
    }
    if matches!(saved.folder, Some(Ok(true))) || matches!(saved.mail, Some(Ok(true))) {
        tx.audit(None, "audit.heads_exported", ("audit_log", ""), detail);
    }
    tx.commit().await?;
    Ok(saved)
}
/// Compares first: once today's heads are saved they are the newest.
pub async fn run(state: &AppState) -> Result<()> {
    check(state).await?;
    save(state, "system", false).await.map(drop)
}

/// For the health page and the alerts.
pub struct Status {
    pub problems: Option<String>,
    /// Nothing was saved for too long, in words.
    pub unsaved: Option<String>,
    /// The last saved copy bears a time that has not come yet.
    pub ahead: bool,
    note: Option<String>,
    folder: bool,
    mail: bool,
    saved_at: Option<OffsetDateTime>,
    compared_at: Option<OffsetDateTime>,
}
impl Status {
    pub fn value(&self) -> Value {
        let problem = self.problems.as_ref().map(|p| format!("The audit logs do not match the heads that were saved: {p}."));
        let ok = problem.is_none() && self.unsaved.is_none();
        json!({"ok": ok, "message": problem.or(self.unsaved.clone()).or(self.note.clone()), "folder": self.folder, "mail": self.mail,
            "last_saved_at": text_opt(self.saved_at), "last_compared_at": text_opt(self.compared_at)})
    }
}
/// Mails of heads ($1 is their kind) with a time that has not come yet.
const MAIL_AHEAD: &str =
    "SELECT EXISTS (SELECT 1 FROM mail_outbox WHERE kind = $1 AND greatest(created_at, finished_at) > now() + interval '5 minutes')";
pub async fn status(conn: &mut PgConnection, state: &AppState, installed: OffsetDateTime) -> Result<Status> {
    let time = |v: &Value| v.as_str().and_then(|t| parse_time(t, false).ok());
    let (folder, mail) = (state.cfg.heads_dir.is_some(), state.cfg.heads_to.is_some());
    let (written, compared) = (remembered(conn, FOLDER).await?, remembered(conn, COMPARED).await?);
    let sent: Option<OffsetDateTime> = sqlx::query_scalar(
        "SELECT max(finished_at) FROM mail_outbox WHERE kind = $1 AND status = 'sent' AND finished_at <= now() + interval '5 minutes'",
    )
    .bind(mail::HEADS)
    .fetch_one(&mut *conn)
    .await?;
    // One that a wrong clock dated ahead. It stays until the next mail is queued by a clock that is right.
    let mail_ahead: bool = sqlx::query_scalar(MAIL_AHEAD).bind(mail::HEADS).fetch_one(&mut *conn).await?;
    // The mail before this one could not be sent, or nothing is set up to send it.
    let refused: Option<String> = sqlx::query_scalar("SELECT error FROM mail_outbox WHERE kind = $1 ORDER BY created_at DESC LIMIT 1")
        .bind(mail::HEADS)
        .fetch_optional(&mut *conn)
        .await?
        .flatten();
    let unsent = if mail && mail::configured(conn, state).await?.is_none() {
        Some("No e-mail transport is set up.".into())
    } else {
        refused.filter(|_| mail)
    };
    let note: Vec<String> = written["error"].as_str().filter(|_| folder).map(str::to_owned).into_iter().chain(unsent).collect();
    // A time that has not come yet was written by a wrong clock and does not count as recent.
    let written_at = time(&written["at"]);
    let past = |at: Option<OffsetDateTime>| at.filter(|at| !ahead(*at));
    let saved_at = past(written_at).max(sent);
    let overdue = saved_at.max(past(Some(installed))).is_none_or(|at| at < now() - OVERDUE);
    let unsaved = overdue.then(|| match (folder || mail, note.is_empty()) {
        (false, _) => "The signed heads of the audit logs are not kept outside the database, so a cut by someone who controls it would not show. Set ECHOES_HEADS_DIR or AUDIT_HEADS_TO.".to_owned(),
        (true, true) => "The signed heads of the audit logs have not been saved outside the database for two days.".into(),
        (true, false) => format!("The signed heads of the audit logs have not been saved outside the database for two days. {}", note.join(" ")),
    });
    let problems = in_words(compared["problems"].as_array().into_iter().flatten().filter_map(Value::as_str));
    Ok(Status {
        problems: problems.filter(|_| folder),
        unsaved,
        ahead: written_at.is_some_and(ahead) || (mail && mail_ahead),
        note: (!note.is_empty()).then(|| note.join(" ")),
        folder,
        mail,
        saved_at,
        compared_at: time(&compared["at"]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_file_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let says_nothing = |v: &Value| v["chains"] == json!([]);
        let ends = |today: &str| ends(dir.path(), today, says_nothing).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>();
        assert!(ends("2026-01-03").is_empty());
        assert!(create(dir.path(), "heads-2026-01-02.json", "{\"a\":1}").unwrap());
        assert!(!create(dir.path(), "heads-2026-01-02.json", "{\"a\":2}").unwrap());
        assert_eq!(read(&dir.path().join("heads-2026-01-02.json")), Some(json!({"a": 1})));
        for d in ["2025-12-31", "2026-01-01", "2026-01-03"] {
            create(dir.path(), &file_name(d), "{").unwrap();
        }
        std::fs::write(dir.path().join("notes.json"), "").unwrap();
        assert_eq!(ends("2026-01-03"), ["heads-2025-12-31.json", "heads-2026-01-03.json"]);
        assert_eq!(read(&dir.path().join("heads-2026-01-03.json")), None);
        // No drafts are left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 5);
        // One made on demand is newer than the daily one of that day.
        create(dir.path(), "heads-2026-01-03-101500123.json", "{}").unwrap();
        assert_eq!(ends("2026-01-03")[1], "heads-2026-01-03-101500123.json");
        // Files that say nothing are passed over at both ends, and one from a clock that was wrong hides no other.
        for name in ["heads-2025-01-01.json", "heads-2026-01-04.json"] {
            create(dir.path(), name, "{\"chains\":[]}").unwrap();
        }
        create(dir.path(), "heads-2031-01-01.json", "{}").unwrap();
        assert_eq!(ends("2026-01-04"), ["heads-2025-12-31.json", "heads-2026-01-03-101500123.json", "heads-2031-01-01.json"]);
        for name in ["heads-2026-01-03-1015.json", "heads-2026-01-03-10150012x.json", "heads-2026-01-03.json.old", "heads-.json"] {
            assert_eq!(stamp(name), None, "{name}");
        }
        assert!(stamp(&file_name(&moment())).is_some_and(|(day, time)| day == super::day() && time.len() == 9));
        assert!(create(&dir.path().join("missing"), "heads-2026-01-02.json", "").is_err());
    }
}
