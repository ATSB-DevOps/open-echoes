//! Whether each part of the system works, for platform staff.

use crate::api::{Api, doc};
use crate::audit::outside;
use crate::authz::Role;
use crate::ctx::Ctx;
use crate::db::Scope;
use crate::error::Result;
use crate::forwarded::untrusted_proxy;
use crate::metrics::disk_space;
use crate::state::AppState;
use crate::util::{Page, Q, now, parse_time, text, text_opt};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "System";
    api.get("/system/health", health, doc(T, "State of every part of the system").ok("SystemHealth"));
    api.get(
        "/system/events",
        events,
        doc(T, "Operational log, without content").query::<EventQuery>().ok("{items: [SystemEvent], next: string?}"),
    );
}

/// Waiting jobs, and the longest time in seconds for which a person or a batch that could be served was not. Batches that wait
/// for a cost limit or for the provider are not stuck.
pub async fn queue(conn: &mut PgConnection, state: &AppState) -> Result<(i64, Option<f64>)> {
    let depth =
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE status = 'queued' AND run_after <= now()").fetch_one(&mut *conn).await?;
    let lanes = crate::jobs::queue::lanes(conn, state, &crate::jobs::KINDS.map(str::to_owned)).await?;
    Ok((depth, lanes.iter().map(|l| l.waited).max_by(f64::total_cmp)))
}

/// Clocks that are right differ by less than this. A time further ahead was written while the clock was wrong. It says nothing
/// about how long ago something was, so it never counts as recent.
const SKEW: Duration = Duration::minutes(5);
pub fn ahead(at: OffsetDateTime) -> bool {
    at > now() + SKEW
}

/// What the backup scripts last wrote.
pub struct Backup {
    pub at: OffsetDateTime,
    pub ok: bool,
    /// Whether it also reached the other place. None when no other place is set up, and while it is on its way.
    copied: Option<bool>,
    /// It is to be copied, and nobody has said yet how that ended.
    on_its_way: bool,
    /// Whether the older ones beside it are in order. One that is damaged, or something unknown among them, stops their removal, too.
    old_ok: bool,
}
pub async fn last_backup(state: &AppState) -> Option<Backup> {
    let raw = tokio::fs::read(state.cfg.data_dir.join("last_backup.json")).await.ok()?;
    let v: Value = serde_json::from_slice(&raw).ok()?;
    let at = OffsetDateTime::parse(v["at"].as_str()?, &time::format_description::well_known::Rfc3339).ok()?;
    let copied = &v["copied"];
    Some(Backup {
        at,
        ok: v["ok"].as_bool().unwrap_or(false),
        copied: copied.as_bool(),
        on_its_way: !copied.is_null() && !copied.is_boolean(),
        old_ok: v["old_ok"].as_bool().unwrap_or(true),
    })
}
const BACKUP_HOURS: i64 = 26;
/// So long after the backup began its copy has to be done.
const COPY_HOURS: i64 = 6;
/// What is wrong with the last backup, and whether that is critical. None when all is well. `installed` is given where a new
/// installation has a day before it needs one.
pub fn backup_problem(last: Option<&Backup>, installed: Option<OffsetDateTime>) -> Option<(bool, String)> {
    let old = |at: OffsetDateTime| ahead(at) || now() - at > Duration::hours(BACKUP_HOURS);
    let found = match last {
        None if installed.is_none_or(old) => (false, "No backup has been recorded.".into()),
        None => return None,
        Some(b) if !b.ok => (true, "The last backup failed.".into()),
        Some(b) if ahead(b.at) => (
            false,
            "The last backup is dated in the future, so its age is not known. Check the clock of the server and make a new backup.".into(),
        ),
        Some(b) if old(b.at) => (false, format!("The last backup is older than {BACKUP_HOURS} hours.")),
        Some(b) if b.copied == Some(false) => (
            false,
            "The last backup is good, but the copy at the other place could not be confirmed. Until it is, take it that the backup would be lost together with this server."
                .into(),
        ),
        // Nothing can report a copy that was cut off together with the server. So its silence counts.
        Some(b) if b.on_its_way && now() - b.at > Duration::hours(COPY_HOURS) => (
            false,
            format!(
                "The last backup is good, but {COPY_HOURS} hours later nothing has been heard of its copy at the other place. The copying may hang, or it was cut off."
            ),
        ),
        Some(b) if !b.old_ok => (
            false,
            "The last backup is good, but the older ones are not in order: one is damaged, or something unknown is among them. \
             No old one is removed until somebody has looked. The log of the daily backup names it."
                .into(),
        ),
        Some(_) => return None,
    };
    Some(found)
}

/// The chains are checked every hour.
const CHECKED: Duration = Duration::hours(2);
/// What is known about the last check of a chain.
pub struct Chain {
    pub department: Option<Uuid>,
    /// None when it was never checked.
    pub valid: Option<bool>,
    pub checked_at: Option<OffsetDateTime>,
    /// Not checked for over two hours, or never although it is older than that.
    pub overdue: bool,
}
/// Every chain that there has to be, the platform's first, whether or not it was ever checked.
pub async fn chains(conn: &mut PgConnection) -> Result<Vec<Chain>> {
    let rows: Vec<(Option<Uuid>, Option<OffsetDateTime>, Option<Value>)> = sqlx::query_as(
        "SELECT c.id, c.since, s.value FROM (SELECT NULL::uuid AS id, (SELECT updated_at FROM settings WHERE key = 'setup_done') AS since
           UNION ALL SELECT id, created_at FROM departments) c
         LEFT JOIN settings s ON s.key = 'chain:' || coalesce(c.id, '00000000-0000-0000-0000-000000000000') ORDER BY c.id NULLS FIRST",
    )
    .fetch_all(conn)
    .await?;
    let old = |at: OffsetDateTime| ahead(at) || now() - at > CHECKED;
    Ok(rows
        .into_iter()
        .map(|(department, since, value)| {
            let value = value.unwrap_or_default();
            let checked_at = value["checked_at"].as_str().and_then(|t| parse_time(t, false).ok());
            // Before the setup nothing is due.
            Chain { department, valid: value["valid"].as_bool(), checked_at, overdue: checked_at.or(since).is_some_and(old) }
        })
        .collect())
}

/// What bears a time that has not come yet, in words. Then the clock is wrong, or it was.
pub async fn from_the_future(conn: &mut PgConnection, state: &AppState, chains: &[Chain], heads: bool) -> Result<Vec<&'static str>> {
    let worker: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM worker_heartbeats WHERE last_seen > now() + make_interval(secs => $1))")
            .bind(SKEW.as_seconds_f64())
            .fetch_one(conn)
            .await?;
    let found = [
        (worker, "the last sign of life of a worker"),
        (last_backup(state).await.is_some_and(|b| ahead(b.at)), "the last backup"),
        (chains.iter().any(|c| c.checked_at.is_some_and(ahead)), "the last check of an audit log"),
        (heads, "the last saved heads of the audit logs"),
    ];
    Ok(found.into_iter().filter(|f| f.0).map(|f| f.1).collect())
}

/// A notice only: the other limits around file tools still hold.
fn sandbox(landlock: Option<bool>) -> Value {
    match landlock {
        // The worker did not say.
        None => Value::Null,
        Some(true) => json!({"complete": true, "message": null}),
        Some(false) => json!({"complete": false, "message":
            "This server's kernel does not let Echoes shut the programs that open files into their own folder (Landlock is missing or off). \
             They still run without network access and with limits on memory, time and system calls. A newer kernel with Landlock turned on closes the gap."
        }),
    }
}

async fn health(ctx: Ctx) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Viewer)?;
    let state = &ctx.state;
    let mut tx = ctx.tx_scope(Scope::System).await?;
    let workers: Vec<(String, OffsetDateTime, Option<String>, bool, Option<bool>)> = sqlx::query_as(
        "SELECT worker_id, last_seen, job_kind, last_seen > now() - interval '2 minutes' AND last_seen <= now() + interval '5 minutes', (capabilities->>'landlock')::boolean FROM worker_heartbeats WHERE last_seen > now() - interval '1 day' ORDER BY 1",
    )
    .fetch_all(&mut *tx)
    .await?;
    let call: Option<(OffsetDateTime, String, Option<String>)> = sqlx::query_as(
        "SELECT created_at, status, error_code FROM model_call_log WHERE provider IN ('google','test') AND status IN ('ok', 'error') ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let mut endpoints = vec![];
    for e in crate::broker::openai::list(&mut tx).await? {
        let last:Option<(OffsetDateTime,String)>=sqlx::query_as("SELECT created_at,status FROM model_call_log WHERE host=$1 AND model=$2 AND status IN ('ok','error') ORDER BY created_at DESC LIMIT 1").bind(&e.url).bind(e.model).fetch_optional(&mut *tx).await?;
        endpoints.push(json!({"name":e.name,"ok":last.as_ref().is_none_or(|v|v.1=="ok"),"last_call_at":last.map(|v|text(v.0))}));
    }
    let chains = chains(&mut tx).await?;
    let (depth, oldest) = queue(&mut tx, state).await?;
    let missing = crate::content::search::missing(&mut tx).await?;
    let installed: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT updated_at FROM settings WHERE key = 'setup_done'").fetch_optional(&mut *tx).await?;
    let kept = outside::status(&mut tx, state, installed.unwrap_or_else(now)).await?;
    drop(tx);
    let part = |ok: bool, message: Option<&str>| json!({"ok": ok, "message": message});
    let mut storage = match disk_space(state) {
        Some((free, total)) => {
            let ok = free as f64 >= total as f64 * 0.1;
            let mut v = part(ok, (!ok).then_some("Less than 10 percent of the storage is free."));
            v["free_bytes"] = free.into();
            v["total_bytes"] = total.into();
            v
        }
        None => {
            json!({"ok": false, "message": "The free space cannot be read.", "free_bytes": 0, "total_bytes": 0})
        }
    };
    if !state.blobs.writable().await {
        storage["ok"] = false.into();
        storage["message"] = "The storage folder cannot be written.".into();
    }
    let google = match &call {
        None => json!({"ok": true, "message": "No call has been made yet.", "last_call_at": null}),
        Some((at, status, code)) => {
            let ok = status == "ok";
            json!({"ok": ok, "message": (!ok).then(|| format!("The last call failed ({}).", code.as_deref().unwrap_or("unknown"))), "last_call_at": text(*at)})
        }
    };
    let last = last_backup(state).await;
    let problem = backup_problem(last.as_ref(), None).map(|p| p.1);
    let backup = json!({"ok": problem.is_none(), "message": problem, "last_at": last.map(|b| text(b.at))});
    let broken = chains.iter().filter(|c| c.valid == Some(false)).count();
    let overdue = chains.iter().filter(|c| c.overdue).count();
    let unchecked = chains.iter().filter(|c| c.valid.is_none()).count();
    let mut chain = part(broken == 0 && overdue == 0, None);
    // The oldest check. As long as one log was never checked there is no time by which all of them were.
    chain["last_verified_at"] = json!(if unchecked == 0 { chains.iter().filter_map(|c| c.checked_at).min().map(text) } else { None });
    let mut said = vec![];
    if broken > 0 {
        said.push(format!("{broken} audit logs failed their last check."));
    }
    if overdue > 0 {
        said.push(format!("{overdue} of {} audit logs have not been checked for over two hours.", chains.len()));
    } else if unchecked > 0 {
        said.push(format!("{unchecked} of {} audit logs have not been checked yet.", chains.len()));
    }
    if !said.is_empty() {
        chain["message"] = said.join(" ").into();
    }
    Ok(Json(json!({
        "api": {"ok": true, "message": null, "version": env!("CARGO_PKG_VERSION"), "uptime_s": state.started.elapsed().as_secs()},
        "pii":crate::broker::masks::health(state).await.map(|h|json!({"queue":h.queue,"seconds":h.seconds})),
        "database": part(true, None), "storage": storage,
        "search": {"missing":missing,"failures":crate::content::search::FAILURES.load(std::sync::atomic::Ordering::Relaxed),"damaged":crate::content::search::DAMAGED.load(std::sync::atomic::Ordering::Relaxed)},
        "workers": workers.into_iter().map(|(id, seen, kind, ok, landlock)| json!({"id": id, "ok": ok, "last_seen_at": text(seen), "current_job": kind, "sandbox": sandbox(landlock)})).collect::<Vec<_>>(),
        "google": google,"endpoints":endpoints, "backup": backup, "chain": chain, "heads": kept.value(), "queue": {"depth": depth, "oldest_wait_s": oldest},
        "untrusted_proxy": untrusted_proxy(state).map(|address| json!({"address": address})),
    })))
}

#[derive(Deserialize, JsonSchema)]
struct EventQuery {
    /// info, warn or error
    level: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}
async fn events(ctx: Ctx, Q(q): Q<EventQuery>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Viewer)?;
    let page = Page::new(q.cursor.as_deref(), q.limit)?;
    let mut tx = ctx.tx().await?;
    type Row = (Uuid, OffsetDateTime, String, String, String, Value, String);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, created_at, level, component, event, ids, message FROM system_events WHERE ($1::text IS NULL OR level = $1) AND (created_at, id) < ($2, $3)
         ORDER BY created_at DESC, id DESC LIMIT $4",
    )
    .bind(q.level.filter(|l| !l.is_empty()))
    .bind(page.before)
    .bind(page.before_id)
    .bind(page.limit)
    .fetch_all(&mut *tx)
    .await?;
    let next = page.next(&rows.iter().map(|r| (r.1, r.0)).collect::<Vec<_>>());
    let items: Vec<Value> = rows
        .into_iter()
        .map(|(id, at, level, component, event, ids, message)| {
            json!({"id": id, "at": text_opt(Some(at)), "level": level, "component": component, "event": event, "ids": ids, "message": message})
        })
        .collect();
    Ok(Json(json!({"items": items, "next": next})))
}
