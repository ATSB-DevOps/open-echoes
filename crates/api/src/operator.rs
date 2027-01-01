//! What someone with a shell on the server may decide. Such a person can read the database anyway, so nothing is asked
//! but the operating-system name, which goes into the audit log.

use crate::audit::outside;
use crate::custody;
use crate::db::{Scope, Tx};
use crate::error::{AppError, Result};
use crate::mail_trust;
use crate::measures::raise;
use crate::state::AppState;
use crate::util::text;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

/// Actors of the audit log that start with this ran a command on the server.
pub const PREFIX: &str = "server:";
pub const TITLE: &str = "server operator";

/// The name behind the real user id of this process. Environment variables could say anything.
fn os_user() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let id = status.lines().find_map(|l| l.strip_prefix("Uid:")).and_then(|l| l.split_whitespace().next()).unwrap_or("unknown").to_owned();
    let accounts = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let name = accounts.lines().find_map(|l| {
        let mut parts = l.split(':');
        let name = parts.next()?;
        (parts.nth(1)? == id && !name.is_empty()).then(|| name.to_owned())
    });
    name.unwrap_or_else(|| format!("uid {id}"))
}
/// Whoever runs this program, as the log names them.
pub fn actor() -> String {
    format!("{PREFIX}{}", os_user())
}
async fn tx(state: &AppState) -> Result<Tx> {
    Tx::begin(state, Scope::System, actor()).await
}

/// A new copy each time, beside the daily ones. The comparison comes first: this file is the newest once it is written.
pub async fn export_heads(state: &AppState) -> Result<outside::Saved> {
    outside::check(state).await?;
    outside::save(state, &actor(), true).await
}
/// False when there was nothing to confirm.
pub async fn confirm_mail(state: &AppState) -> Result<bool> {
    let mut tx = tx(state).await?;
    let done = mail_trust::confirm(&mut tx, None).await?;
    tx.commit().await?;
    Ok(done)
}
/// deploy/restore.sh leaves a row in the database that it puts in place. It becomes an entry in every log and an alert for
/// the administrators, once. Whoever can write the row could have written anything, so only a time and a hash are taken
/// from it. True when there was one.
pub async fn note_restore(state: &AppState) -> Result<bool> {
    let mut tx = Tx::system(state).await?;
    let Some(row): Option<Value> =
        sqlx::query_scalar("DELETE FROM settings WHERE key = 'restored' RETURNING value").fetch_optional(&mut *tx).await?
    else {
        return Ok(false);
    };
    let at = row["at"].as_str().and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok()).map(|t| text(t.to_offset(time::UtcOffset::UTC)));
    let sha = row["backup_sha256"].as_str().map(str::to_lowercase).filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    let mut detail = json!({"at": at, "backup_sha256": sha});
    if at.is_none() || sha.is_none() {
        detail["malformed"] = true.into();
    }
    let departments: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM departments ORDER BY id").fetch_all(&mut *tx).await?;
    let restore = Uuid::new_v4();
    let when = at.map(|t| format!(" at {t}")).unwrap_or_default();
    for department in std::iter::once(None).chain(departments.into_iter().map(Some)) {
        tx.audit(department, "system.restored", ("installation", "restore"), detail.clone());
        let c = raise::Condition {
            kind: raise::RESTORED,
            name: format!("restored:{restore}:{}", crate::audit::chain_id(department)),
            department,
            critical: false,
            message: format!(
                "Echoes was restored from a backup{when}. What was done after that backup is not here any more. Acknowledge this if you know about it, and call your security team if you do not."
            ),
        };
        raise::raise(&mut tx, state, &c).await?;
    }
    tx.commit().await?;
    Ok(true)
}
/// Returns what became of the proposal.
pub async fn approve_proposal(state: &AppState, id: Uuid) -> Result<&'static str> {
    let mut tx = tx(state).await?;
    let outcome = custody::approve_on_server(&mut tx, state, id).await.map_err(|e| {
        if e.code == "not_found" { AppError::bad("no_such_proposal", "There is no open proposal with this id.") } else { e }
    })?;
    tx.commit().await?;
    Ok(outcome)
}
