//! The identity provider ends a sign-in: OpenID Connect Back-Channel Logout 1.0. See CONTRACT section 26.

use super::Origin;
use super::oidc::{bad, claims, provider};
use crate::config::OidcConfig;
use crate::crypto::sha256;
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::handover;
use crate::measures::raise;
use crate::state::AppState;
use crate::util::now;
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::net::IpAddr;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";
/// Longer than any sign-in can be under way: the ticket for the second step lives 30 minutes.
const UNDER_WAY: Duration = Duration::hours(1);

struct Notice {
    subject: Option<String>,
    sid: Option<String>,
    issued_at: i64,
    expires_at: OffsetDateTime,
    jti: String,
}

/// None when the token is signed with a key that is not known.
fn check(cfg: &OidcConfig, keys: &[Value], token: &str, unix: i64) -> Result<Option<Notice>> {
    let Some(c) = claims(cfg, keys, token, unix)? else {
        return Ok(None);
    };
    // An id token has a nonce and no event. It must not end a session.
    if c.get("nonce").is_some() {
        return Err(bad("nonce"));
    }
    if !c["events"][EVENT].is_object() {
        return Err(bad("event"));
    }
    let name = |key: &str| match c.get(key) {
        None => Ok(None),
        Some(Value::String(s)) if !s.is_empty() => Ok(Some(s.clone())),
        Some(_) => Err(bad(key)),
    };
    let (subject, sid) = (name("sub")?, name("sid")?);
    if subject.is_none() && sid.is_none() {
        return Err(bad("neither sub nor sid"));
    }
    let time = |key: &str| c[key].as_i64().ok_or_else(|| bad("time"));
    Ok(Some(Notice {
        subject,
        sid,
        issued_at: time("iat")?,
        expires_at: OffsetDateTime::from_unix_timestamp(time("exp")?).map_err(|_| bad("time"))?,
        jti: name("jti")?.ok_or_else(|| bad("jti"))?,
    }))
}

/// Every token is checked, however many bad ones came before it, so nobody can keep a good one out. What is limited is what
/// a bad one can set off: questions to the provider and events for administrators.
pub async fn receive(state: &AppState, token: &str, ip: IpAddr) -> Result<()> {
    let cfg = state.cfg.oidc.clone().ok_or_else(AppError::not_found)?;
    let unix = now().unix_timestamp();
    let known = provider(state, &cfg, false).await.map_err(unreachable)?;
    let mut checked = check(&cfg, &known.keys, token, unix);
    if matches!(checked, Ok(None)) && state.limits.take_for("logout-key", ip, 6.0, 6.0).is_ok() {
        let fresh = provider(state, &cfg, true).await.map_err(unreachable)?;
        checked = check(&cfg, &fresh.keys, token, unix);
    }
    let notice = match checked {
        Ok(Some(notice)) => notice,
        Ok(None) => return Err(refused(state, ip, "token refused: unknown key")),
        Err(e) => return Err(refused(state, ip, &e.source.map(|s| s.to_string()).unwrap_or_default())),
    };
    if apply(state, &cfg, &notice).await? { Ok(()) } else { Err(refused(state, ip, "token refused: used before")) }
}
fn unreachable(e: AppError) -> AppError {
    // Not an error of ours, and a stranger can ask for it again and again.
    tracing::warn!(cause = ?e.source, "the keys of the identity provider cannot be read");
    AppError::new(StatusCode::SERVICE_UNAVAILABLE, "provider_unavailable", "The keys of the sign-in service cannot be read.")
}
/// `why` names a check and nothing that the token says.
pub fn refused(state: &AppState, ip: IpAddr, why: &str) -> AppError {
    if state.limits.take("logout-refused", 1.0, 5.0).is_ok() {
        let message =
            format!("A request to end sessions was refused, because it did not come from the sign-in service as it should ({why}).");
        state.system_event("warn", "oidc", "logout_refused", json!({"from": ip}), message);
    }
    match state.limits.take_for("logout-refused", ip, 10.0, 20.0) {
        Ok(()) => AppError::bad("invalid_logout_token", "This logout token is not valid."),
        Err(e) => e,
    }
}

/// A sign-in that opens its session and a notice that ends it must not pass each other unseen.
async fn lock(tx: &mut Tx) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('echoes:oidc-logout'))").execute(&mut **tx).await?;
    Ok(())
}
/// Whether the provider ended this sign-in while it was under way.
pub async fn ended(tx: &mut Tx, origin: &Origin) -> Result<bool> {
    lock(tx).await?;
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM oidc_logouts WHERE sid = $2 OR ((sid IS NULL OR $2::text IS NULL) AND subject = $1 AND issued_at >= $3))",
    )
    .bind(&origin.subject)
    .bind(&origin.sid)
    .bind(origin.issued_at)
    .fetch_one(&mut **tx)
    .await?)
}

/// $1 is the subject and $2 the session of the provider. Where only one side names a session, the subject decides.
const MEANT: &str = "(s.oidc_sid = $2 OR (($2::text IS NULL OR s.oidc_sid IS NULL) AND s.oidc_subject = $1))";

/// False when the token was used before.
async fn apply(state: &AppState, cfg: &OidcConfig, notice: &Notice) -> Result<bool> {
    let mut tx = Tx::system(state).await?;
    lock(&mut tx).await?;
    let new = sqlx::query(
        "INSERT INTO oidc_logouts (jti_hash, subject, sid, issued_at, keep_until) VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
    )
    .bind(sha256(notice.jti.as_bytes()).as_slice())
    .bind(&notice.subject)
    .bind(&notice.sid)
    .bind(notice.issued_at)
    // A token is still taken a minute after its time. The limit is for a provider that writes a year far ahead.
    .bind((notice.expires_at.min(now() + Duration::days(366)) + Duration::minutes(2)).max(now() + UNDER_WAY))
    .execute(&mut *tx)
    .await?;
    if new.rows_affected() == 0 {
        return Ok(false);
    }
    let sql = format!(
        "UPDATE sessions s SET revoked_at = now() FROM users u WHERE u.id = s.user_id AND u.oidc_issuer = $3 AND s.sso AND s.revoked_at IS NULL
           AND s.expires_at > now() AND {MEANT} RETURNING s.id, s.user_id"
    );
    let ended: Vec<(Uuid, Uuid)> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(&notice.subject).bind(&notice.sid).bind(&cfg.issuer).fetch_all(&mut *tx).await?;
    let named = if notice.sid.is_some() { "session" } else { "person" };
    for (session, user) in &ended {
        tx.audit(None, "session.ended_by_provider", ("user", user), json!({"session_id": session, "named": named}));
    }
    let (sessions, users): (Vec<Uuid>, Vec<Uuid>) = ended.into_iter().unzip();
    let sql = format!("DELETE FROM auth_tickets s WHERE s.session_id = ANY($3) OR (s.sso AND {MEANT})");
    sqlx::query(sqlx::AssertSqlSafe(sql)).bind(&notice.subject).bind(&notice.sid).bind(&sessions).execute(&mut *tx).await?;
    handover::ended_by_provider(&mut tx, &sessions).await?;
    end_emergencies(&mut tx, &sessions, &users).await?;
    tx.commit().await?;
    Ok(true)
}

async fn end_emergencies(tx: &mut Tx, sessions: &[Uuid], users: &[Uuid]) -> Result<()> {
    // Those opened before Echoes noted the session go with any session of the person.
    let ended: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE break_glass SET ended_at = now() WHERE ended_at IS NULL AND expires_at > now()
           AND (session_id = ANY($1) OR (session_id IS NULL AND user_id = ANY($2))) RETURNING id, department_id",
    )
    .bind(sessions)
    .bind(users)
    .fetch_all(&mut **tx)
    .await?;
    for (id, department) in &ended {
        for chain in [None, Some(*department)] {
            tx.audit(
                chain,
                "break_glass.ended",
                ("break_glass", id),
                json!({"department_id": department, "because": "session_ended_by_provider"}),
            );
        }
    }
    if !ended.is_empty() {
        raise::refresh_emergencies(tx).await?;
    }
    Ok(())
}
