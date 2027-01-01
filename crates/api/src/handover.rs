//! A session that an officer has handed to a witness or an interpreter. Until the officer proves who they are, it can
//! show one version of one statement and take one signature. See CONTRACT section 22.

use crate::api::PREFIX;
use crate::auth;
use crate::crypto::token_hash;
use crate::ctx::{COOKIE, Ctx, cookie};
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::limits;
use crate::state::AppState;
use crate::util::text;
use axum::http::{HeaderMap, Method};
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// Left alone for so long, the session ends altogether. A signature starts the time again, reading does not.
const MINUTES: i64 = 30;

#[derive(Clone, FromRow)]
pub struct Handover {
    pub statement: Uuid,
    pub department: Uuid,
    pub version: i32,
    pub role: String,
    pub signed: bool,
    pub last_seen_at: OffsetDateTime,
}
/// For a SELECT from sessions s.
const COLUMNS: &str =
    "s.handover_statement AS statement, s.handover_department AS department, s.handover_version AS version, s.handover_role AS role,
    s.handover_signed_at IS NOT NULL AS signed, s.last_seen_at";

pub async fn of_session(state: &AppState, session: Uuid) -> Result<Option<Handover>> {
    let sql = format!("SELECT {COLUMNS} FROM sessions s WHERE s.id = $1 AND s.handover_at IS NOT NULL");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(session).fetch_optional(&state.db).await?)
}
pub fn refused() -> AppError {
    AppError::denied("handed_over", "This device is handed over for a signature. The officer has to take it back first.")
}

impl Handover {
    /// The only requests that a handed-over session may make. `path` is the whole path as it was sent.
    pub fn allows(&self, method: &Method, path: &str) -> bool {
        let Some(path) = path.strip_prefix(PREFIX) else { return false };
        match method.as_str() {
            "GET" => path == "/me" || path == format!("/statements/{}/signing", self.statement),
            "POST" => ["/me/handover/end", "/auth/step-up"].contains(&path) || path == format!("/statements/{}/sign", self.statement),
            _ => false,
        }
    }
    pub async fn value(&self, state: &AppState, user: Uuid) -> Result<Value> {
        let local: bool =
            sqlx::query_scalar("SELECT password_hash IS NOT NULL FROM users WHERE id = $1").bind(user).fetch_one(&state.db).await?;
        Ok(json!({"handover": {"statement_id": self.statement, "version": self.version, "role": self.role,
            "ends_at": text(self.last_seen_at + Duration::minutes(MINUTES)), "ends_with": if local { "password" } else { "sso" }}}))
    }
    async fn audit(&self, tx: &mut Tx, session: Uuid, action: &'static str, more: Value) -> Result<()> {
        let item: Option<Uuid> =
            sqlx::query_scalar("SELECT item_id FROM statements WHERE id = $1").bind(self.statement).fetch_optional(&mut **tx).await?;
        let mut detail = json!({"statement_id": self.statement, "version": self.version, "role": self.role, "session_id": session, "signed": self.signed});
        if let (Some(detail), Some(more)) = (detail.as_object_mut(), more.as_object()) {
            detail.extend(more.clone());
        }
        tx.audit(Some(self.department), action, ("item", item.unwrap_or(self.statement)), detail);
        Ok(())
    }
}

/// The caller has checked that the person may take signatures on this version.
pub async fn start(tx: &mut Tx, session: Uuid, department: Uuid, statement: Uuid, version: i32, role: &str) -> Result<Handover> {
    let sql = format!(
        "UPDATE sessions s SET handover_statement = $2, handover_department = $3, handover_version = $4, handover_role = $5, handover_at = now(),
           handover_signed_at = NULL, last_seen_at = now() WHERE s.id = $1 AND s.handover_at IS NULL AND s.revoked_at IS NULL RETURNING {COLUMNS}"
    );
    let h: Option<Handover> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(session)
        .bind(statement)
        .bind(department)
        .bind(version)
        .bind(role)
        .fetch_optional(&mut **tx)
        .await?;
    let h = h.ok_or_else(refused)?;
    h.audit(tx, session, "handover.started", json!({})).await?;
    Ok(h)
}

pub fn already_signed() -> AppError {
    AppError::conflict("already_signed", "This has been signed. Please hand the device back to the officer.")
}
/// The officer's own session says nothing about who held the pen, so nobody else signs in it.
pub fn needed(role: &str) -> AppError {
    AppError::conflict("handover_needed", format!("The {role} signs on a device that was handed over. Hand the device over first."))
}

/// One signature for each handover. Fails when the officer has taken the device back in the meantime.
pub async fn signed(tx: &mut Tx, session: Uuid) -> Result<()> {
    let done = sqlx::query(
        "UPDATE sessions SET handover_signed_at = now(), last_seen_at = now() WHERE id = $1 AND handover_at IS NOT NULL AND handover_signed_at IS NULL",
    )
    .bind(session)
    .execute(&mut **tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(already_signed());
    }
    Ok(())
}

pub enum Proof<'a> {
    Password(String),
    StepUp(&'a auth::StepUp),
}
/// The officer takes the device back.
pub async fn end(ctx: &Ctx, proof: Proof<'_>) -> Result<()> {
    let (Some(session), Some(h)) = (ctx.session_id, &ctx.handover) else {
        return Err(AppError::conflict("not_handed_over", "This device is not handed over."));
    };
    let how = match proof {
        Proof::StepUp(proof) => auth::require_step_up(ctx, Some(proof)).await?,
        Proof::Password(password) => {
            check_password(ctx, session, h, password).await?;
            "password".into()
        }
    };
    let mut tx = ctx.tx().await?;
    let done = sqlx::query(
        "UPDATE sessions SET handover_statement = NULL, handover_department = NULL, handover_version = NULL, handover_role = NULL, handover_at = NULL,
           handover_signed_at = NULL, last_seen_at = now() WHERE id = $1 AND handover_at IS NOT NULL AND revoked_at IS NULL",
    )
    .bind(session)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() > 0 {
        h.audit(&mut tx, session, "handover.ended", json!({"proved_by": how})).await?;
    }
    tx.commit().await
}
async fn check_password(ctx: &Ctx, session: Uuid, h: &Handover, password: String) -> Result<()> {
    let mut conn = ctx.state.db.acquire().await?;
    let stored = auth::user(&mut conn, ctx.user_id()).await?.password_hash;
    drop(conn);
    if stored.is_none() {
        return Err(AppError::conflict("no_password", "This account has no password in Echoes. Sign in again through your organisation."));
    }
    // The same counter as for codes, so that a witness gets no more tries by changing between them.
    let tries = auth::step_tries(session);
    ctx.state.limits.check(&tries)?;
    ctx.state.limits.count(&tries, &limits::PAIR);
    if !auth::verify_password(&ctx.state, password.chars().take(200).collect(), stored).await? {
        let mut tx = ctx.tx().await?;
        h.audit(&mut tx, session, "handover.end_failed", json!({})).await?;
        tx.commit().await?;
        return Err(AppError::bad("wrong_password", "The password is not right."));
    }
    ctx.state.limits.cleared(&tries);
    Ok(())
}

/// Whether the browser that sent this is in a witness's hands.
pub async fn of_browser(state: &AppState, headers: &HeaderMap) -> Result<bool> {
    let Some(token) = cookie(headers, COOKIE) else { return Ok(false) };
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sessions WHERE token_hash = $1 AND handover_at IS NOT NULL AND revoked_at IS NULL)",
    )
    .bind(token_hash(token))
    .fetch_one(&state.db)
    .await?)
}
/// When this person last handed over a device that is still out.
pub async fn newest(conn: &mut PgConnection, user: Uuid) -> Result<Option<OffsetDateTime>> {
    let sql = "SELECT max(handover_at) FROM sessions WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()";
    Ok(sqlx::query_scalar(sql).bind(user).fetch_one(conn).await?)
}
/// Someone signed in anew in this browser: the handed-over session is over.
pub async fn replaced(tx: &mut Tx, headers: &HeaderMap) -> Result<()> {
    let Some(token) = cookie(headers, COOKIE) else { return Ok(()) };
    let sql = format!(
        "UPDATE sessions s SET revoked_at = now() WHERE s.token_hash = $1 AND s.handover_at IS NOT NULL AND s.revoked_at IS NULL RETURNING s.id, {COLUMNS}"
    );
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(token_hash(token)).fetch_optional(&mut **tx).await?;
    if let Some(r) = row {
        r.handover.audit(tx, r.id, "handover.ended", json!({"proved_by": "sign_in"})).await?;
    }
    Ok(())
}
/// These sessions have just been ended by the identity provider.
pub async fn ended_by_provider(tx: &mut Tx, sessions: &[Uuid]) -> Result<()> {
    let sql = format!("SELECT s.id, {COLUMNS} FROM sessions s WHERE s.id = ANY($1) AND s.handover_at IS NOT NULL");
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(sessions).fetch_all(&mut **tx).await?;
    for r in rows {
        r.handover.audit(tx, r.id, "handover.ended", json!({"because": "session_ended_by_provider"})).await?;
    }
    Ok(())
}
#[derive(FromRow)]
struct Row {
    id: Uuid,
    #[sqlx(flatten)]
    handover: Handover,
}

/// Ends the sessions that were left handed over.
pub async fn expire(state: &AppState) -> Result<()> {
    let mut tx = Tx::system(state).await?;
    let sql = format!(
        "UPDATE sessions s SET revoked_at = now() WHERE s.handover_at IS NOT NULL AND s.revoked_at IS NULL
           AND (s.last_seen_at < now() - make_interval(mins => $1) OR s.expires_at < now()) RETURNING s.id, {COLUMNS}"
    );
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(MINUTES as i32).fetch_all(&mut *tx).await?;
    for r in rows {
        r.handover.audit(&mut tx, r.id, "handover.expired", json!({})).await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_one_statement_is_open() {
        let id = Uuid::new_v4();
        let h =
            Handover { statement: id, department: id, version: 2, role: "witness".into(), signed: false, last_seen_at: crate::util::now() };
        let ok = |m: &Method, p: &str| h.allows(m, p);
        for (m, p) in [
            (Method::GET, "/api/v1/me".to_owned()),
            (Method::GET, format!("/api/v1/statements/{id}/signing")),
            (Method::POST, format!("/api/v1/statements/{id}/sign")),
            (Method::POST, "/api/v1/me/handover/end".into()),
            (Method::POST, "/api/v1/auth/step-up".into()),
        ] {
            assert!(ok(&m, &p), "{m} {p}");
        }
        for (m, p) in [
            (Method::PATCH, "/api/v1/me".to_owned()),
            (Method::HEAD, "/api/v1/me".into()),
            (Method::GET, "/api/v1/me/".into()),
            (Method::GET, "/api/v1/me/../items".into()),
            (Method::GET, "/me".into()),
            (Method::GET, format!("/api/v1/statements/{id}")),
            (Method::GET, format!("/api/v1/statements/{id}/versions")),
            (Method::GET, format!("/api/v1/statements/{}/signing", Uuid::new_v4())),
            (Method::POST, format!("/api/v1/statements/{}/sign", Uuid::new_v4())),
            (Method::GET, format!("/api/v1/statements/{id}/signing/%2e%2e/versions")),
            (Method::POST, "/api/v1/me/handover".into()),
            (Method::POST, "/api/v1/me/active".into()),
            (Method::GET, "/api/v1/events".into()),
        ] {
            assert!(!ok(&m, &p), "{m} {p}");
        }
    }
}
