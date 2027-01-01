//! Whether the people behind the mail settings can be trusted with links and codes. Whoever runs the mail server reads
//! them, so settings entered in the app count only once a second person has confirmed them. See CONTRACT section 21.

use crate::custody;
use crate::db::Tx;
use crate::error::Result;
use crate::mail::{Stored, StoredSecrets};
use crate::measures::raise;
use crate::state::AppState;
use crate::util::text;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// How long a started second step can be used, so how far back its code may have been sent.
const TICKET_MINUTES: i64 = 30;

/// Whether mail would now go through other hands. The reply address and the notices do not matter here.
pub fn differs(old: (&Stored, &StoredSecrets), new: (&Stored, &StoredSecrets)) -> bool {
    let key = |s: &Stored| (s.provider.clone(), s.from.clone(), s.host.clone(), s.port, s.username.clone(), s.security.clone());
    key(old.0) != key(new.0) || old.1.token != new.1.token || old.1.password != new.1.password
}

async fn on_every_chain(tx: &mut Tx, action: &'static str, detail: Value) -> Result<()> {
    let departments: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM departments ORDER BY id").fetch_all(&mut **tx).await?;
    tx.audit(None, action, ("settings", "mail"), detail.clone());
    for d in departments {
        tx.audit(Some(d), action, ("settings", "mail"), detail.clone());
    }
    Ok(())
}

/// One change or confirmation at a time: each looks at what the one before it left.
pub async fn hold(tx: &mut Tx) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('echoes:mail-settings'))").execute(&mut **tx).await?;
    Ok(())
}
/// Notes a change made in the app. Earlier ones stay open beside it, because part of their settings may still be in use.
/// The transaction must see every department.
pub async fn changed(tx: &mut Tx, state: &AppState, by: Uuid, detail: Value) -> Result<()> {
    sqlx::query("INSERT INTO mail_changes (id, changed_by) VALUES ($1,$2)").bind(Uuid::new_v4()).bind(by).execute(&mut **tx).await?;
    for c in raise::mail_unconfirmed(tx).await? {
        raise::raise(tx, state, &c).await?;
    }
    on_every_chain(tx, "settings.mail_unconfirmed", detail).await
}
/// The settings of the server are in use again, or none. What was sent before then stays in doubt.
pub async fn ended(tx: &mut Tx) -> Result<()> {
    let open =
        sqlx::query("UPDATE mail_changes SET ended_at = now() WHERE confirmed_at IS NULL AND ended_at IS NULL").execute(&mut **tx).await?;
    sqlx::query("UPDATE mail_changes SET ended_at = now() WHERE ended_at IS NULL").execute(&mut **tx).await?;
    if open.rows_affected() > 0 {
        on_every_chain(tx, "settings.mail_withdrawn", json!({})).await?;
    }
    Ok(())
}
/// False when nothing waits. `by` is None on the server.
pub async fn confirm(tx: &mut Tx, by: Option<Uuid>) -> Result<bool> {
    hold(tx).await?;
    let who = open_changers(tx).await?;
    if who.is_empty() {
        return Ok(false);
    }
    sqlx::query("UPDATE mail_changes SET confirmed_at = now(), confirmed_by = $1 WHERE confirmed_at IS NULL AND ended_at IS NULL")
        .bind(by)
        .execute(&mut **tx)
        .await?;
    on_every_chain(tx, "settings.mail_confirmed", json!({"changed_by": who})).await?;
    Ok(true)
}

/// Everyone who changed the settings since they were last known to be good.
pub async fn open_changers(conn: &mut PgConnection) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT changed_by FROM mail_changes WHERE confirmed_at IS NULL AND ended_at IS NULL")
        .fetch_all(conn)
        .await?)
}
/// The last change that is in use: who, when, and whether everything since the last good settings is confirmed.
pub async fn last(conn: &mut PgConnection) -> Result<Option<(Uuid, OffsetDateTime, bool)>> {
    Ok(sqlx::query_as(
        "SELECT changed_by, changed_at, NOT EXISTS (SELECT 1 FROM mail_changes o WHERE o.confirmed_at IS NULL AND o.ended_at IS NULL)
         FROM mail_changes WHERE ended_at IS NULL ORDER BY changed_at DESC, id LIMIT 1",
    )
    .fetch_optional(conn)
    .await?)
}
pub async fn unconfirmed(conn: &mut PgConnection) -> Result<bool> {
    Ok(last(conn).await?.is_some_and(|l| !l.2))
}

/// Who could have read a message sent at `since` or later: the people behind settings that nobody confirmed.
pub async fn readers(conn: &mut PgConnection, since: OffsetDateTime) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT changed_by FROM mail_changes WHERE confirmed_at IS NULL AND (ended_at IS NULL OR ended_at > $1)",
    )
    .bind(since)
    .fetch_all(conn)
    .await?)
}
/// An account was changed by means of a mailed link. If someone else could have read it, the departments decide first.
pub async fn proved_by_link(tx: &mut Tx, user: Uuid, sent: OffsetDateTime, why: &'static str) -> Result<Vec<Uuid>> {
    let readers = readers(tx, sent).await?;
    if !readers.is_empty() {
        custody::suspend(tx, user, &readers, why, json!({"because": "mail_unconfirmed", "link_sent_at": text(sent)})).await?;
    }
    Ok(readers)
}
/// The same for a mailed code.
pub async fn proved_by_code(tx: &mut Tx, user: Uuid, why: &'static str) -> Result<()> {
    let readers = readers(tx, crate::util::now() - time::Duration::minutes(TICKET_MINUTES)).await?;
    if !readers.is_empty() {
        custody::suspend(tx, user, &readers, why, json!({"because": "mail_unconfirmed"})).await?;
    }
    Ok(())
}
