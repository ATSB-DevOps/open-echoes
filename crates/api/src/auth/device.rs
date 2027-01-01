//! Browsers that have signed in before. Whoever tries passwords at the same address must not keep their owners out, so each
//! has a counter of its own. Everybody else shares the one of the address. See CONTRACT section 32.

use super::pair;
use crate::crypto::{new_token, token_hash};
use crate::error::Result;
use crate::state::AppState;
use sqlx::PgConnection;
use std::net::IpAddr;
use uuid::Uuid;

pub const COOKIE: &str = "echoes_device";
/// A browser that nobody signed in with for so long is a stranger again.
pub const DAYS: i32 = 90;

/// The account that somebody is trying to sign in to.
pub enum Account<'a> {
    Email(&'a str),
    /// The ticket that the right password gave.
    Ticket(&'a str),
}
/// This browser at that account, when it has signed in to it before. To every other account it is a stranger.
pub struct Known {
    device: Uuid,
    user: Uuid,
}
pub async fn known(conn: &mut PgConnection, token: Option<&str>, account: Account<'_>) -> Result<Option<Known>> {
    let Some(token) = token else { return Ok(None) };
    let (email, ticket) = match account {
        Account::Email(email) => (Some(email), None),
        Account::Ticket(ticket) => (None, Some(token_hash(ticket))),
    };
    let found: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT d.id, d.user_id FROM known_devices d JOIN users u ON u.id = d.user_id
         WHERE d.token_hash = $1 AND d.last_used_at > now() - make_interval(days => $2)
           AND (lower(u.email) = $3 OR u.id = (SELECT t.user_id FROM auth_tickets t WHERE t.token_hash = $4))",
    )
    .bind(token_hash(token))
    .bind(DAYS)
    .bind(email)
    .bind(ticket)
    .fetch_optional(conn)
    .await?;
    Ok(found.map(|(device, user)| Known { device, user }))
}

/// The counter of wrong passwords and codes that a request belongs to.
pub fn tries(known: Option<&Known>, ip: IpAddr, email: &str) -> String {
    known.map_or_else(|| pair(ip, email), |k| format!("device:{}", k.device))
}
/// Limits how often somebody may ask at all: by address, but the browsers that belong to the account have a share of their
/// own. A flood from one desk would otherwise stop everybody behind the same address.
pub fn take(state: &AppState, what: &str, known: Option<&Known>, ip: IpAddr, per_minute: f64, burst: f64) -> Result<()> {
    match known {
        Some(k) => state.limits.take(&format!("{what}:known:{}", k.user), per_minute, burst),
        None => state.limits.take_for(what, ip, per_minute, burst),
    }
}

/// Makes strangers of all browsers of an account.
pub async fn forget(conn: &mut PgConnection, user: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM known_devices WHERE user_id = $1").bind(user).execute(conn).await?;
    Ok(())
}

/// Remembers the browser of somebody who has just signed in and returns its cookie. The token is new each time, so one that
/// somebody else had put there is worth nothing. The ids stay, or signing in to one account would clear the tries at another.
pub async fn remember(conn: &mut PgConnection, state: &AppState, token: Option<&str>, user: Uuid) -> Result<String> {
    let (new, hash) = new_token();
    if let Some(old) = token {
        sqlx::query("UPDATE known_devices SET token_hash = $2 WHERE token_hash = $1")
            .bind(token_hash(old))
            .bind(&hash)
            .execute(&mut *conn)
            .await?;
    }
    sqlx::query(
        "INSERT INTO known_devices (id, token_hash, user_id) VALUES ($1,$2,$3) ON CONFLICT (token_hash, user_id) DO UPDATE SET last_used_at = now()",
    )
    .bind(Uuid::new_v4())
    .bind(&hash)
    .bind(user)
    .execute(conn)
    .await?;
    let secure = if state.cfg.secure_cookies() { "; Secure" } else { "" };
    let seconds = i64::from(DAYS) * 86_400;
    Ok(format!("{COOKIE}={new}; Path=/api/v1/auth; HttpOnly; SameSite=Lax; Max-Age={seconds}{secure}"))
}
