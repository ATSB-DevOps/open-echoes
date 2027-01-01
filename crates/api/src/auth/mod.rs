//! Local sign-in: passwords, second factors, tickets, step-up and sessions.

pub mod device;
pub mod logout;
pub mod oidc;
pub mod totp;

use crate::authz::Access;
use crate::crypto::{new_token, place, same_secret, token_hash};
use crate::ctx::{COOKIE, Ctx};
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::limits;
use crate::mail::{self, Mail, Recipient};
use crate::state::AppState;
use anyhow::anyhow;
use argon2::password_hash::phc::PasswordHash;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use axum::http::{HeaderMap, StatusCode, header};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use std::net::IpAddr;
use std::sync::atomic::Ordering;
use time::OffsetDateTime;
use uuid::Uuid;

pub const RESEND_AFTER: i64 = 60;
const MAX_TRIES: i32 = 5;
const CODES_PER_HOUR: i64 = 6;

#[derive(FromRow, Clone)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub password_hash: Option<String>,
    pub mfa_method: String,
    pub totp_sealed: Option<Vec<u8>>,
    pub totp_last_step: i64,
    pub local_allowed: bool,
    pub locale: String,
    pub disabled: bool,
}

pub async fn user(conn: &mut PgConnection, id: Uuid) -> Result<User> {
    let sql = "SELECT id, email, display_name, password_hash, mfa_method, totp_sealed, totp_last_step, local_allowed, locale, disabled
               FROM users WHERE id = $1 AND kind = 'person'";
    sqlx::query_as(sql).bind(id).fetch_optional(conn).await?.ok_or_else(AppError::not_found)
}

pub fn clean_email(email: &str) -> Result<String> {
    let email = email.trim().to_lowercase();
    let ok = email.len() <= 254
        && email.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.contains('@'))
        && !email.chars().any(|c| c.is_whitespace() || c.is_control() || "<>,;\"".contains(c));
    if ok { Ok(email) } else { Err(AppError::invalid("That is not an e-mail address.")) }
}

pub fn check_password(password: &str) -> Result<()> {
    match password.chars().count() {
        12..=200 => Ok(()),
        _ => Err(AppError::bad("weak_password", "The password must have at least 12 characters.")),
    }
}

pub async fn hash_password(state: &AppState, password: String) -> Result<String> {
    let _permit = state.hashing.acquire().await.map_err(|e| anyhow!(e))?;
    tokio::task::spawn_blocking(move || {
        let salt: [u8; 16] = rand::random();
        Argon2::default().hash_password_with_salt(password.as_bytes(), &salt).map(|h| h.to_string())
    })
    .await
    .map_err(|e| anyhow!(e))?
    .map_err(|_| anyhow!("password hashing failed").into())
}

/// Always does the same work, so that an unknown account takes as long as a wrong password.
pub async fn verify_password(state: &AppState, password: String, stored: Option<String>) -> Result<bool> {
    const DUMMY: &str = "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let _permit = state.hashing.acquire().await.map_err(|e| anyhow!(e))?;
    let known = stored.is_some();
    let hash = stored.unwrap_or_else(|| DUMMY.into());
    let ok = tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
    })
    .await
    .map_err(|e| anyhow!(e))?;
    Ok(ok && known)
}

/// The counter of wrong tries by one visitor for one account.
pub fn pair(ip: IpAddr, email: &str) -> String {
    format!("pair:{}:{email}", limits::visitor(ip))
}

/// The counter of wrong codes for one account from anywhere.
pub fn everywhere(user: Uuid) -> String {
    format!("codes:{user}")
}

/// The counter of wrong proofs within one session.
pub fn step_tries(session: Uuid) -> String {
    format!("step:{session}")
}

/// Failures that were only counted go into the audit log together, once a minute.
pub async fn write_counts(state: &AppState) -> Result<()> {
    let sso = state.limits.sso_failures.swap(0, Ordering::Relaxed);
    if sso > 0 {
        let message = format!(
            "Single sign-on failed {sso} more times in the last minute. These are counted here instead of being written down one by one."
        );
        state.system_event("warn", "oidc", "failures_counted", json!({"count": sso}), message);
    }
    let (unknown, known) = state.limits.take_counts();
    if unknown + known == 0 {
        return Ok(());
    }
    let mut tx = Tx::system(state).await?;
    let detail = json!({"unknown_accounts": unknown, "known_accounts": known, "count": unknown + known});
    tx.audit(None, "sign_in.failures_counted", ("installation", "sign_in"), detail);
    tx.commit().await
}

/// What the identity provider calls a sign-in, so that it can end what came of it.
#[derive(Clone)]
pub struct Origin {
    pub subject: String,
    /// The provider's own session. Not every provider names it.
    pub sid: Option<String>,
    /// When the id token was made, in seconds.
    pub issued_at: i64,
}

/// The account at the identity provider that is to be joined to the one here.
pub struct Link {
    pub issuer: String,
    pub groups: Vec<String>,
}

pub enum Purpose {
    /// `origin` for single sign-on.
    SignIn {
        origin: Option<Origin>,
    },
    /// Single sign-on by somebody whose address belongs to an account here. The step proves that it is theirs.
    Join {
        origin: Origin,
        link: Link,
    },
    StepUp {
        session: Uuid,
    },
}

fn code_hash(state: &AppState, ticket: &[u8], code: &str) -> Vec<u8> {
    let mut message = ticket.to_vec();
    message.extend_from_slice(code.as_bytes());
    state.master.platform.derive("echoes:v1:codes").mac(&message).into_bytes()
}

fn new_code() -> String {
    format!("{:06}", rand::random_range(0..1_000_000u32))
}

fn mail_unavailable() -> AppError {
    AppError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "mail_unavailable",
        "Your sign-in codes are sent by e-mail, and e-mail is not working. Ask an administrator to fix it or to reset your second step.",
    )
}

async fn codes_last_hour(conn: &mut PgConnection, user: Uuid) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM mail_outbox WHERE user_id = $1 AND kind = 'sign_in_code' AND created_at > now() - interval '1 hour'",
    )
    .bind(user)
    .fetch_one(conn)
    .await?)
}

async fn mail_code(tx: &mut Tx, state: &AppState, user: &User, ticket: &[u8]) -> Result<Value> {
    if codes_last_hour(tx, user.id).await? >= CODES_PER_HOUR {
        return Err(AppError::rate_limited(900));
    }
    if mail::configured(tx, state).await?.is_none() || mail::down(tx).await? {
        return Err(mail_unavailable());
    }
    let code = new_code();
    mail::enqueue(tx, state, Recipient { user_id: Some(user.id), email: &user.email, locale: &user.locale }, Mail::Code { code: &code })
        .await?;
    sqlx::query("UPDATE auth_tickets SET code_hash = $2, code_expires_at = now() + interval '10 minutes', last_sent_at = now() WHERE token_hash = $1")
        .bind(ticket)
        .bind(code_hash(state, ticket, &code))
        .execute(&mut **tx)
        .await?;
    Ok(json!({"sent_to": mail::mask(&user.email), "resend_after_s": RESEND_AFTER}))
}

/// Opens a ticket for the second factor and says what the person must do next.
pub async fn start(tx: &mut Tx, state: &AppState, user: &User, purpose: Purpose) -> Result<Value> {
    let (token, hash) = new_token();
    let mail = mail::configured(tx, state).await?.is_some();
    let method = match (user.mfa_method.as_str(), user.totp_sealed.is_some()) {
        ("totp", true) => "totp",
        ("totp", false) => "enrol_totp",
        _ if mail => "email",
        _ => return Err(mail_unavailable()),
    };
    let (kind, origin, link, session) = match purpose {
        Purpose::SignIn { origin } => ("sign_in", origin, None, None),
        Purpose::Join { origin, link } => ("sign_in", Some(origin), Some(link), None),
        Purpose::StepUp { session } => ("step_up", None, None, Some(session)),
    };
    if link.is_some() && method == "enrol_totp" {
        return Err(oidc::email_taken());
    }
    if kind == "step_up" && method == "enrol_totp" {
        return Err(AppError::conflict("no_second_step", "Set up an authenticator app under My account first."));
    }
    let row = data_encoding::HEXLOWER.encode(&hash);
    let mut answer = json!({"ticket": token});
    let mut enrol = None;
    if method == "enrol_totp" {
        let secret = totp::new_secret();
        enrol = Some(state.master.platform.seal(place("auth_tickets", "enrol", &row, None), &secret)?);
        answer["totp_secret"] = totp::secret_text(&secret).into();
        answer["totp_uri"] = totp::uri(&secret, &user.email, &organisation(tx).await?).into();
    }
    sqlx::query("DELETE FROM auth_tickets WHERE expires_at < now()").execute(&mut **tx).await?;
    sqlx::query(
        "INSERT INTO auth_tickets (token_hash, user_id, purpose, method, session_id, enrol_sealed, sso, oidc_subject, oidc_sid, oidc_issued_at,
           link_issuer, link_subject, link_groups, expires_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13, now() + interval '30 minutes')",
    )
    .bind(&hash)
    .bind(user.id)
    .bind(kind)
    .bind(method)
    .bind(session)
    .bind(enrol)
    .bind(origin.is_some())
    .bind(origin.as_ref().map(|o| &o.subject))
    .bind(origin.as_ref().and_then(|o| o.sid.as_ref()))
    .bind(origin.as_ref().map(|o| o.issued_at))
    .bind(link.as_ref().map(|l| &l.issuer))
    .bind(origin.as_ref().filter(|_| link.is_some()).map(|o| &o.subject))
    .bind(link.as_ref().map(|l| &l.groups))
    .execute(&mut **tx)
    .await?;
    if method == "email" {
        let sent = mail_code(tx, state, user, &hash).await?;
        if let (Some(a), Some(b)) = (answer.as_object_mut(), sent.as_object()) {
            a.extend(b.clone());
        }
    }
    if kind == "sign_in" {
        answer["next"] = if method == "email" { "email_code" } else { method }.into();
    } else {
        answer["method"] = method.into();
    }
    Ok(answer)
}

#[derive(FromRow)]
struct Ticket {
    user_id: Uuid,
    purpose: String,
    method: String,
    session_id: Option<Uuid>,
    enrol_sealed: Option<Vec<u8>>,
    code_hash: Option<Vec<u8>>,
    code_live: bool,
    seconds_since_sent: Option<i64>,
    oidc_subject: Option<String>,
    oidc_sid: Option<String>,
    oidc_issued_at: Option<i64>,
    link_issuer: Option<String>,
    link_groups: Option<Vec<String>>,
    attempts: i32,
}

fn ticket_expired() -> AppError {
    AppError::new(StatusCode::GONE, "ticket_expired", "This sign-in took too long or had too many wrong codes. Please start again.")
}

async fn ticket(conn: &mut PgConnection, hash: &[u8]) -> Result<Ticket> {
    sqlx::query_as(
        "SELECT user_id, purpose, method, session_id, enrol_sealed, code_hash, coalesce(code_expires_at > now(), false) AS code_live,
                extract(epoch FROM now() - last_sent_at)::bigint AS seconds_since_sent, oidc_subject, oidc_sid, oidc_issued_at, link_issuer, link_groups, attempts
         FROM auth_tickets WHERE token_hash = $1 AND expires_at > now() FOR UPDATE",
    )
    .bind(hash)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ticket_expired)
}

/// Sends a new code for a ticket. The old code stops working.
pub async fn resend(state: &AppState, token: &str, ip: IpAddr) -> Result<Value> {
    state.limits.take_for("resend", ip, 10.0, 20.0)?;
    let hash = token_hash(token);
    let mut tx = Tx::system(state).await?;
    let t = ticket(&mut tx, &hash).await?;
    if t.method != "email" {
        return Err(AppError::invalid("This sign-in does not use an e-mailed code."));
    }
    let waited = t.seconds_since_sent.unwrap_or(RESEND_AFTER);
    if waited < RESEND_AFTER {
        return Err(AppError::rate_limited((RESEND_AFTER - waited) as u64));
    }
    let person = user(&mut tx, t.user_id).await?;
    let sent = mail_code(&mut tx, state, &person, &hash).await?;
    tx.commit().await?;
    Ok(sent)
}

pub struct Proved {
    pub user: User,
    pub origin: Option<Origin>,
    pub method: String,
}

/// Checks a code against its ticket. A right code uses the ticket up; the fifth wrong one ends it.
async fn prove(state: &AppState, token: &str, code: &str, purpose: &str, session: Option<Uuid>, device: &Device<'_>) -> Result<Proved> {
    let hash = token_hash(token);
    let mut tx = Tx::system(state).await?;
    let t = ticket(&mut tx, &hash).await?;
    if t.purpose != purpose || t.session_id != session {
        return Err(ticket_expired());
    }
    let mut person = user(&mut tx, t.user_id).await?;
    if person.disabled {
        return Err(ticket_expired());
    }
    // Step-up has a counter of its own session, so that wrong tries elsewhere never get in the way of someone at work.
    let email = person.email.to_lowercase();
    let known = if session.is_none() { device::known(&mut tx, device.token, device::Account::Email(&email)).await? } else { None };
    let tries = session.map_or_else(|| device::tries(known.as_ref(), device.ip, &email), step_tries);
    let everywhere = everywhere(person.id);
    state.limits.check(&tries)?;
    // Whoever knows the password could otherwise keep the person out for good. Their own browser is held only by the counter above.
    if session.is_none() && known.is_none() {
        state.limits.check(&everywhere)?;
    }
    state.limits.count(&tries, &limits::PAIR);
    let unix = crate::util::now().unix_timestamp();
    let user_row = person.id.to_string();
    let platform = &state.master.platform;
    let ok = match t.method.as_str() {
        "email" => {
            let digits: String = code.chars().filter(|c| !c.is_whitespace()).collect();
            let given = code_hash(state, &hash, &digits);
            t.code_live && t.code_hash.is_some_and(|h| same_secret(&String::from_utf8_lossy(&h), &String::from_utf8_lossy(&given)))
        }
        "totp" => {
            let sealed = person.totp_sealed.as_deref().ok_or_else(ticket_expired)?;
            let secret = platform.open(place("users", "totp", &user_row, None), sealed)?;
            use_totp(&mut tx, person.id, &secret, code, person.totp_last_step, unix).await?
        }
        _ => {
            let sealed = t.enrol_sealed.as_deref().ok_or_else(ticket_expired)?;
            let row = data_encoding::HEXLOWER.encode(&hash);
            let secret = platform.open(place("auth_tickets", "enrol", &row, None), sealed)?;
            match totp::check(&secret, code, 0, unix) {
                Some(step) => {
                    save_totp(&mut tx, state, person.id, &secret, step).await?;
                    person.mfa_method = "totp".into();
                    true
                }
                None => false,
            }
        }
    };
    if ok {
        sqlx::query("DELETE FROM auth_tickets WHERE token_hash = $1").bind(&hash).execute(&mut *tx).await?;
        if t.method == "email" {
            sqlx::query("UPDATE users SET email_unverified = false WHERE id = $1 AND email_unverified")
                .bind(person.id)
                .execute(&mut *tx)
                .await?;
        }
        if let (Some(issuer), Some(groups), Some(subject)) = (&t.link_issuer, &t.link_groups, &t.oidc_subject) {
            oidc::join(&mut tx, person.id, (issuer, subject), groups, &t.method).await?;
        }
        tx.commit().await?;
        state.limits.cleared(&tries);
        let origin = t.oidc_subject.zip(t.oidc_issued_at).map(|(subject, issued_at)| Origin { subject, sid: t.oidc_sid, issued_at });
        return Ok(Proved { user: person, origin, method: t.method });
    }
    let last = t.attempts + 1 >= MAX_TRIES;
    if last {
        sqlx::query("DELETE FROM auth_tickets WHERE token_hash = $1").bind(&hash).execute(&mut *tx).await?;
    } else {
        sqlx::query("UPDATE auth_tickets SET attempts = attempts + 1 WHERE token_hash = $1").bind(&hash).execute(&mut *tx).await?;
    }
    if session.is_none() {
        state.limits.count(&everywhere, &limits::CODES);
    }
    tx.audit(None, "sign_in.code_failed", ("user", person.id), json!({"purpose": purpose, "method": t.method, "ticket_ended": last}));
    tx.commit().await?;
    Err(if last { ticket_expired() } else { AppError::bad("invalid_code", "That code is wrong or no longer valid.") })
}

/// Accepts a code once: the statement only matches while its time step is unused.
async fn use_totp(conn: &mut PgConnection, user: Uuid, secret: &[u8], code: &str, last: i64, unix: i64) -> Result<bool> {
    let Some(step) = totp::check(secret, code, last, unix) else {
        return Ok(false);
    };
    let updated = sqlx::query("UPDATE users SET totp_last_step = $2 WHERE id = $1 AND totp_last_step < $2")
        .bind(user)
        .bind(step)
        .execute(conn)
        .await?;
    Ok(updated.rows_affected() == 1)
}

pub async fn save_totp(conn: &mut PgConnection, state: &AppState, user: Uuid, secret: &[u8], step: i64) -> Result<()> {
    let sealed = state.master.platform.seal(place("users", "totp", &user.to_string(), None), secret)?;
    sqlx::query("UPDATE users SET mfa_method = 'totp', totp_sealed = $2, totp_pending_sealed = NULL, totp_last_step = $3 WHERE id = $1")
        .bind(user)
        .bind(sealed)
        .bind(step)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn finish_sign_in(state: &AppState, token: &str, code: &str, device: &Device<'_>) -> Result<Proved> {
    prove(state, token, code, "sign_in", None, device).await
}

/// Proof of a fresh second factor, sent with a sensitive request.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct StepUp {
    pub ticket: String,
    pub code: String,
}
/// Returns how the person proved it: email or totp.
pub async fn require_step_up(ctx: &Ctx, proof: Option<&StepUp>) -> Result<String> {
    let session = ctx.session_id.ok_or_else(|| AppError::forbidden("API keys cannot do this."))?;
    let proof = proof.ok_or_else(|| AppError::denied("step_up_required", "Confirm this with your second step first."))?;
    let device = Device { ip: ctx.ip, user_agent: "", token: None };
    Ok(prove(&ctx.state, &proof.ticket, &proof.code, "step_up", Some(session), &device).await?.method)
}

pub struct Device<'a> {
    pub ip: IpAddr,
    pub user_agent: &'a str,
    /// What the browser was given when somebody last signed in with it.
    pub token: Option<&'a str>,
}
pub fn user_agent(headers: &HeaderMap) -> String {
    headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").chars().take(300).collect()
}

/// Creates the session and returns its id and the cookies to set, that of the session first.
pub async fn open_session(
    tx: &mut Tx,
    state: &AppState,
    user: &User,
    origin: Option<&Origin>,
    method: &str,
    device: Device<'_>,
) -> Result<(Uuid, [String; 2])> {
    if let Some(origin) = origin
        && logout::ended(tx, origin).await?
    {
        return Err(AppError::bad("sso_expired", "Your organisation has ended this sign-in. Please sign in again."));
    }
    let sso = origin.is_some();
    let (token, hash) = new_token();
    let id = Uuid::new_v4();
    let (seen_before, same_device): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM sessions WHERE user_id = $1), EXISTS (SELECT 1 FROM sessions WHERE user_id = $1 AND user_agent = $2)",
    )
    .bind(user.id)
    .bind(device.user_agent)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO sessions (id, user_id, token_hash, sso, ip, user_agent, second_step, oidc_subject, oidc_sid, expires_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9, now() + interval '12 hours')",
    )
    .bind(id)
    .bind(user.id)
    .bind(hash)
    .bind(sso)
    .bind(device.ip.to_string())
    .bind(device.user_agent)
    .bind(if method == "enrol_totp" { TOTP } else { method })
    .bind(origin.map(|o| &o.subject))
    .bind(origin.and_then(|o| o.sid.as_ref()))
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE users SET last_sign_in_at = now() WHERE id = $1").bind(user.id).execute(&mut **tx).await?;
    crate::offers::take(tx, user.id).await?;
    if seen_before && !same_device {
        mail::notice(tx, state, user.id, Mail::NewDevice).await?;
    }
    tx.audit(
        None,
        "session.start",
        ("user", user.id),
        json!({"session_id": id, "sso": sso, "second_step": method, "ip": device.ip.to_string()}),
    );
    let known = device::remember(tx, state, device.token, user.id).await?;
    Ok((id, [session_cookie(state, &token, 12 * 3600), known]))
}

pub fn session_cookie(state: &AppState, token: &str, max_age: i64) -> String {
    let secure = if state.cfg.secure_cookies() { "; Secure" } else { "" };
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
}

pub async fn revoke_sessions(conn: &mut PgConnection, user: Uuid, except: Option<Uuid>) -> Result<u64> {
    let r = sqlx::query("UPDATE sessions SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL AND id IS DISTINCT FROM $2")
        .bind(user)
        .bind(except)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM auth_tickets WHERE user_id = $1").bind(user).execute(&mut *conn).await?;
    device::forget(conn, user).await?;
    Ok(r.rows_affected())
}

/// A single-use link. The one before it ends, except that nobody can end an administrator's link by asking for one from
/// outside (`by` is None). Using any of them ends them all. Returns the token that goes after the # so that it never reaches a server log.
pub async fn new_link(conn: &mut PgConnection, user: Uuid, kind: &str, by: Option<Uuid>, hours: i32) -> Result<String> {
    let (token, hash) = new_token();
    sqlx::query(
        "UPDATE user_links SET used_at = now() WHERE user_id = $1 AND kind = $2 AND used_at IS NULL AND ($3 OR created_by IS NULL)",
    )
    .bind(user)
    .bind(kind)
    .bind(by.is_some())
    .execute(&mut *conn)
    .await?;
    sqlx::query("INSERT INTO user_links (token_hash, user_id, kind, created_by, expires_at) VALUES ($1,$2,$3,$4, now() + make_interval(hours => $5))")
        .bind(hash)
        .bind(user)
        .bind(kind)
        .bind(by)
        .bind(hours)
        .execute(conn)
        .await?;
    Ok(token)
}
/// A link that was just used.
pub struct Used {
    pub user: User,
    pub made: OffsetDateTime,
    /// It went out by mail, and nobody was shown it.
    pub mailed: bool,
}
pub async fn use_link(conn: &mut PgConnection, token: &str, kind: &str) -> Result<Used> {
    let row: Option<(Uuid, OffsetDateTime, bool)> = sqlx::query_as(
        "UPDATE user_links SET used_at = now() WHERE token_hash = $1 AND kind = $2 AND used_at IS NULL AND expires_at > now() RETURNING user_id, created_at,
           CASE kind WHEN 'reset' THEN created_by IS NULL ELSE (SELECT invite_seen_by IS NULL FROM users u WHERE u.id = user_id) END",
    )
    .bind(token_hash(token))
    .bind(kind)
    .fetch_optional(&mut *conn)
    .await?;
    let gone = || AppError::bad("link_invalid", "This link was already used or is too old. Ask for a new one.");
    let (id, made, mailed) = row.ok_or_else(gone)?;
    sqlx::query("UPDATE user_links SET used_at = now() WHERE user_id = $1 AND kind = $2 AND used_at IS NULL")
        .bind(id)
        .bind(kind)
        .execute(&mut *conn)
        .await?;
    let user = user(conn, id).await?;
    if user.disabled { Err(gone()) } else { Ok(Used { user, made, mailed }) }
}

pub async fn organisation(conn: &mut PgConnection) -> Result<String> {
    let v: Option<Value> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'organisation'").fetch_optional(conn).await?.flatten();
    Ok(v.and_then(|v| v["name"].as_str().map(str::to_owned)).unwrap_or_default())
}

/// Sign-in rules set by platform admins.
pub struct Rules {
    pub local_all: bool,
    pub totp_for_platform_admins: bool,
}
pub async fn rules(conn: &mut PgConnection, state: &AppState) -> Result<Rules> {
    let v: Value = sqlx::query_scalar::<_, Option<Value>>("SELECT value FROM settings WHERE key = 'sign_in'")
        .fetch_optional(conn)
        .await?
        .flatten()
        .unwrap_or_default();
    Ok(Rules {
        local_all: v["local_login"].as_str().map_or(state.cfg.oidc.is_none(), |s| s == "all"),
        totp_for_platform_admins: v["require_totp_for_platform_admins"].as_bool().unwrap_or(false),
    })
}

/// The second step of a session that satisfies the authenticator rule, whatever way the person signed in.
pub const TOTP: &str = "totp";
/// Whether the authenticator rule withholds this session's platform rights.
pub async fn needs_totp(conn: &mut PgConnection, state: &AppState, access: &Access, second_step: Option<&str>) -> Result<bool> {
    Ok(second_step != Some(TOTP) && access.platform_role().is_some() && rules(conn, state).await?.totp_for_platform_admins)
}

pub fn fresh(at: OffsetDateTime, minutes: i64) -> bool {
    crate::util::now() - at < time::Duration::minutes(minutes)
}
