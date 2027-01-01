//! Setup, sign-in, links, the current user and their sessions.

use super::org::create_department;
use crate::api::{Api, doc};
use crate::auth::{self, Device, Purpose, StepUp, device, totp};
use crate::authz::Access;
use crate::crypto::{place, same_secret, token_hash};
use crate::ctx::{COOKIE, ClientIp, Ctx, cookie};
use crate::custody;
use crate::db::{self, Tx};
use crate::error::{AppError, Result};
use crate::handover;
use crate::limits;
use crate::mail::{self, Mail, Recipient};
use crate::mail_trust;
use crate::state::AppState;
use crate::util::{Body, Id, list, require_text, text};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::{Extension, Json};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Session";
    api.get("/status", status, doc(T, "Installation status, readable before sign-in").public().ok("{setup_required: bool, version: string, ai: {configured: bool, provider_host: string, is_google: bool, tier: string, enabled: bool}, mail: {configured: bool, working: bool}, oidc_enabled: bool, public_url: string}"));
    api.post("/setup", setup, doc(T, "Create the first administrator. Works once.").public().body::<Setup>().ok("SignInStep"));
    api.post("/auth/login", login, doc(T, "Check e-mail and password").public().body::<Login>().ok("SignInStep"));
    api.post("/auth/code", code, doc(T, "Finish signing in with a code").public().body::<Code>().ok("{me: Me}"));
    api.post("/auth/totp", code, doc(T, "Same as /auth/code").public().body::<Code>().ok("{me: Me}"));
    api.post(
        "/auth/code/resend",
        resend,
        doc(T, "Send a new e-mail code").public().body::<Resend>().ok("{sent_to: string, resend_after_s: int}"),
    );
    api.post(
        "/auth/invite/accept",
        accept_invite,
        doc(T, "Choose a password from an invitation").public().body::<LinkPassword>().ok("SignInStep"),
    );
    api.post(
        "/auth/reset/request",
        request_reset,
        doc(T, "Ask for a password reset link")
            .public()
            .body::<EmailOnly>()
            .status(202)
            .note("Always answers 202. A link is mailed only to people who use an authenticator app."),
    );
    api.post("/auth/reset/complete", complete_reset, doc(T, "Set a new password from a reset link").public().body::<LinkPassword>());
    api.post("/auth/step-up", step_up, doc(T, "Start a fresh second-factor check for a sensitive action").ok("StepUpTicket"));
    api.post("/auth/logout", logout, doc(T, "Sign out"));
    api.get(
        "/me",
        me,
        doc(T, "The signed-in person and their access").ok("Me | HandedOver").note("While the device is handed over it says only that."),
    );
    api.patch("/me", patch_me, doc(T, "Change my name or language").body::<PatchMe>().ok("Me"));
    api.get("/me/sessions", sessions, doc(T, "My open sessions").ok("{items: [Session], next: string?}"));
    api.delete("/me/sessions/{id}", end_session, doc(T, "End one of my sessions"));
    api.post("/me/password", change_password, doc(T, "Change my password").body::<ChangePassword>());
    api.post(
        "/me/mfa/totp/begin",
        begin_totp,
        doc(T, "Get a secret for an authenticator app").ok("{totp_uri: string, totp_secret: string}"),
    );
    api.put("/me/mfa", set_mfa, doc(T, "Change my second step").body::<SetMfa>());
}

async fn status(State(state): State<AppState>) -> Result<Json<Value>> {
    let mut conn = state.db.acquire().await?;
    let done: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM settings WHERE key = 'setup_done')").fetch_one(&mut *conn).await?;
    let ai = crate::settings::AiSettings::load(&mut conn, &state).await?;
    let mail_on = mail::configured(&mut conn, &state).await?.is_some();
    let (works, _, _) = mail::status(&mut conn).await?;
    Ok(Json(json!({
        "setup_required": !done, "version": env!("CARGO_PKG_VERSION"),
        "ai": {"configured": ai.key.is_some(), "provider_host": state.cfg.provider_host(), "is_google": state.cfg.is_google(), "tier": ai.tier, "enabled": ai.enabled},
        "mail": {"configured": mail_on, "working": mail_on && works},
        "oidc_enabled": state.cfg.oidc.is_some(), "public_url": state.cfg.public_url,
    })))
}

#[derive(Deserialize, JsonSchema)]
struct Setup {
    setup_token: String,
    organisation: String,
    email: String,
    display_name: String,
    password: String,
    /// The first department. Left out or empty: none yet.
    department: Option<String>,
    /// The person setting up is its administrator as well.
    #[serde(default)]
    department_admin: bool,
}
async fn setup(State(state): State<AppState>, Extension(ip): Extension<ClientIp>, Body(b): Body<Setup>) -> Result<Json<Value>> {
    state.limits.take_for("setup", ip.0, 5.0, 10.0)?;
    let closed = || AppError::conflict("setup_done", "Echoes is already set up.");
    let expected = state
        .cfg
        .setup_token
        .as_deref()
        .ok_or_else(|| AppError::denied("setup_token_invalid", "No setup code is configured on the server."))?;
    if !same_secret(expected, b.setup_token.trim()) {
        return Err(AppError::denied("setup_token_invalid", "The setup code is not right."));
    }
    let organisation = require_text(&b.organisation, "The organisation name", 120)?;
    let name = require_text(&b.display_name, "Your name", 120)?;
    let department =
        b.department.as_deref().filter(|d| !d.trim().is_empty()).map(|d| require_text(d, "The department", 120)).transpose()?;
    if b.department_admin && department.is_none() {
        return Err(AppError::invalid("Name the department that you are to administer."));
    }
    let email = auth::clean_email(&b.email)?;
    auth::check_password(&b.password)?;
    let hash = auth::hash_password(&state, b.password).await?;
    let mut tx = Tx::system(&state).await?;
    let first =
        sqlx::query("INSERT INTO settings (key, value) VALUES ('setup_done', 'true') ON CONFLICT DO NOTHING").execute(&mut *tx).await?;
    if first.rows_affected() == 0 {
        return Err(closed());
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES ('organisation', $1)")
        .bind(json!({"name": organisation}))
        .execute(&mut *tx)
        .await?;
    let method = if mail::configured(&mut tx, &state).await?.is_some() { "email" } else { "totp" };
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, email, display_name, password_hash, mfa_method, local_allowed) VALUES ($1,$2,$3,$4,$5,true)")
        .bind(id)
        .bind(&email)
        .bind(name)
        .bind(hash)
        .bind(method)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO grants (id, user_id, scope, role) VALUES ($1,$2,'platform','admin')")
        .bind(Uuid::new_v4())
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.audit(None, "setup.completed", ("user", id), json!({"second_step": method}));
    if let Some(name) = department {
        let (department, _) = create_department(&mut tx, &state, &name).await?;
        if b.department_admin {
            tx.manage_access().await?;
            let grant = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO grants (id, user_id, scope, department_id, role, created_by) VALUES ($1,$2,'department',$3,'admin',$2)",
            )
            .bind(grant)
            .bind(id)
            .bind(department)
            .execute(&mut *tx)
            .await?;
            let detail = json!({"grant_id": grant, "scope": "department", "scope_id": department, "role": "admin", "first_admin": true});
            tx.audit(None, "grant.added", ("user", id), detail.clone());
            tx.audit(Some(department), "grant.added", ("user", id), detail);
        }
    }
    let user = auth::user(&mut tx, id).await?;
    let mut step = auth::start(&mut tx, &state, &user, Purpose::SignIn { origin: None }).await?;
    step["enrol_token"] = step["ticket"].clone();
    tx.commit().await?;
    Ok(Json(step))
}

/// The least time that a failed sign-in takes, whether or not the account exists.
const FAILED_TAKES: Duration = Duration::from_millis(250);

#[derive(Deserialize, JsonSchema)]
struct Login {
    email: String,
    password: String,
}
async fn login(
    State(state): State<AppState>,
    Extension(ip): Extension<ClientIp>,
    headers: HeaderMap,
    Body(b): Body<Login>,
) -> Result<Json<Value>> {
    let started = Instant::now();
    let token = cookie(&headers, device::COOKIE);
    let email = auth::clean_email(&b.email);
    let known = match &email {
        Ok(email) if token.is_some() => device::known(&mut *state.db.acquire().await?, token, device::Account::Email(email)).await?,
        _ => None,
    };
    device::take(&state, "login", known.as_ref(), ip.0, 30.0, 60.0)?;
    let email = email?;
    let password: String = b.password.chars().take(200).collect();
    let account = format!("account:{email}");
    let tries = device::tries(known.as_ref(), ip.0, &email);
    state.limits.check(&tries)?;
    state.limits.count(&tries, &limits::PAIR);
    if known.is_none() && state.limits.tries(&account) >= limits::ACCOUNT.allowed() {
        tokio::time::sleep(limits::SLOW).await;
    }
    let mut tx = Tx::system(&state).await?;
    let found: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE lower(email) = $1 AND kind = 'person' AND NOT disabled")
        .bind(&email)
        .fetch_optional(&mut *tx)
        .await?;
    let user = match found {
        Some(id) => Some(auth::user(&mut tx, id).await?),
        None => None,
    };
    drop(tx);
    let ok = auth::verify_password(&state, password, user.as_ref().and_then(|u| u.password_hash.clone())).await?;
    let mut tx = Tx::system(&state).await?;
    let Some(user) = user.filter(|_| ok) else {
        let failures = state.limits.count(&account, &limits::ACCOUNT);
        match found {
            Some(id) if failures <= limits::ACCOUNT.allowed() => {
                tx.audit(None, "sign_in.failed", ("address", ip.0), json!({"known_account": true, "user_id": id}));
                tx.commit().await?;
            }
            // Anyone can cause these without end, so they are counted and written down together.
            Some(_) => _ = state.limits.known_accounts.fetch_add(1, Ordering::Relaxed),
            None => _ = state.limits.unknown_accounts.fetch_add(1, Ordering::Relaxed),
        }
        // Writing the entry must not show in the time taken.
        tokio::time::sleep(FAILED_TAKES.saturating_sub(started.elapsed())).await;
        return Err(AppError::new(StatusCode::UNAUTHORIZED, "sign_in_failed", "The e-mail address or password is not right."));
    };
    state.limits.uncount(&tries, &limits::PAIR);
    if !user.local_allowed && !auth::rules(&mut tx, &state).await?.local_all {
        return Err(AppError::denied("use_sso", "Your organisation asks you to use single sign-on."));
    }
    let step = auth::start(&mut tx, &state, &user, Purpose::SignIn { origin: None }).await?;
    tx.commit().await?;
    Ok(Json(step))
}

#[derive(Deserialize, JsonSchema)]
struct Code {
    ticket: String,
    code: String,
}
async fn code(
    State(state): State<AppState>,
    Extension(ip): Extension<ClientIp>,
    headers: HeaderMap,
    Body(b): Body<Code>,
) -> Result<Response> {
    let agent = auth::user_agent(&headers);
    let device = Device { ip: ip.0, user_agent: &agent, token: cookie(&headers, device::COOKIE) };
    let known = match device.token {
        Some(_) => device::known(&mut *state.db.acquire().await?, device.token, device::Account::Ticket(&b.ticket)).await?,
        None => None,
    };
    device::take(&state, "code", known.as_ref(), ip.0, 30.0, 60.0)?;
    let proved = auth::finish_sign_in(&state, &b.ticket, &b.code, &device).await?;
    let mut tx = Tx::begin(&state, crate::db::Scope::System, format!("user:{}", proved.user.id)).await?;
    let (session, cookies) = auth::open_session(&mut tx, &state, &proved.user, proved.origin.as_ref(), &proved.method, device).await?;
    let mut access = Access::load(&mut tx, proved.user.id, false).await?;
    let step = if proved.method == "enrol_totp" { auth::TOTP } else { &proved.method };
    let must = auth::needs_totp(&mut tx, &state, &access, Some(step)).await?;
    let totp_required = must && access.suspend_platform();
    let me = me_value(&mut tx, &access, Some(session), proved.origin.is_some(), totp_required).await?;
    handover::replaced(&mut tx, &headers).await?;
    tx.commit().await?;
    Ok((AppendHeaders(cookies.map(|c| (header::SET_COOKIE, c))), Json(json!({"me": me}))).into_response())
}

#[derive(Deserialize, JsonSchema)]
struct Resend {
    ticket: String,
}
async fn resend(State(state): State<AppState>, Extension(ip): Extension<ClientIp>, Body(b): Body<Resend>) -> Result<Json<Value>> {
    Ok(Json(auth::resend(&state, &b.ticket, ip.0).await?))
}

#[derive(Deserialize, JsonSchema)]
struct LinkPassword {
    token: String,
    password: String,
}
async fn set_password_from_link(state: &AppState, tx: &mut Tx, b: LinkPassword, kind: &str) -> Result<auth::User> {
    auth::check_password(&b.password)?;
    let hash = auth::hash_password(state, b.password).await?;
    let auth::Used { user, made, mailed } = auth::use_link(tx, &b.token, kind).await?;
    // A reset link that an administrator made suspended the account when it was made.
    let readers = if mailed { mail_trust::proved_by_link(tx, user.id, made, "password_reset").await? } else { vec![] };
    // Whoever ran the mail server had this link in hand just as someone who was shown one.
    sqlx::query(
        "UPDATE users SET password_hash = $2, local_allowed = local_allowed OR $3, invite_seen_by = CASE WHEN $5 THEN $4 ELSE invite_seen_by END,
           email_unverified = email_unverified AND NOT $5 WHERE id = $1",
    )
    .bind(user.id)
    .bind(hash)
    .bind(kind == "invite")
    .bind(readers.first())
    .bind(mailed)
    .execute(&mut **tx)
    .await?;
    auth::revoke_sessions(tx, user.id, None).await?;
    // Wrong codes took the old password.
    state.limits.cleared(&auth::everywhere(user.id));
    Ok(user)
}
async fn accept_invite(
    State(state): State<AppState>,
    Extension(ip): Extension<ClientIp>,
    Body(b): Body<LinkPassword>,
) -> Result<Json<Value>> {
    state.limits.take_for("link", ip.0, 10.0, 20.0)?;
    let mut tx = Tx::system(&state).await?;
    let user = set_password_from_link(&state, &mut tx, b, "invite").await?;
    let step = auth::start(&mut tx, &state, &user, Purpose::SignIn { origin: None }).await?;
    tx.audit(None, "user.accepted_invite", ("user", user.id), json!({}));
    tx.commit().await?;
    Ok(Json(step))
}

#[derive(Deserialize, JsonSchema)]
struct EmailOnly {
    email: String,
}
async fn request_reset(State(state): State<AppState>, Extension(ip): Extension<ClientIp>, Body(b): Body<EmailOnly>) -> Result<StatusCode> {
    state.limits.take_for("reset", ip.0, 5.0, 10.0)?;
    let email = auth::clean_email(&b.email)?;
    // Done after the answer, so that its timing tells nothing about the account.
    tokio::spawn(async move {
        if let Err(e) = send_reset(&state, &email).await {
            tracing::error!(cause = ?e.source, code = e.code, "password reset request failed");
        }
    });
    Ok(StatusCode::ACCEPTED)
}
async fn send_reset(state: &AppState, email: &str) -> Result<()> {
    state.limits.take(&format!("reset-account:{email}"), 0.1, 3.0)?;
    let mut tx = Tx::system(state).await?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM users WHERE lower(email) = $1 AND kind = 'person' AND NOT disabled AND password_hash IS NOT NULL
           AND mfa_method = 'totp' AND totp_sealed IS NOT NULL",
    )
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = id else { return Ok(()) };
    if mail::configured(&mut tx, state).await?.is_none() {
        return Ok(());
    }
    let user = auth::user(&mut tx, id).await?;
    let token = auth::new_link(&mut tx, id, "reset", None, 1).await?;
    let url = format!("{}/reset#{token}", state.cfg.public_url);
    mail::enqueue(&mut tx, state, Recipient { user_id: Some(id), email: &user.email, locale: &user.locale }, Mail::Reset { url: &url })
        .await?;
    tx.audit(None, "password.reset_requested", ("user", id), json!({}));
    tx.commit().await
}
async fn complete_reset(
    State(state): State<AppState>,
    Extension(ip): Extension<ClientIp>,
    Body(b): Body<LinkPassword>,
) -> Result<StatusCode> {
    state.limits.take_for("link", ip.0, 10.0, 20.0)?;
    let mut tx = Tx::system(&state).await?;
    let user = set_password_from_link(&state, &mut tx, b, "reset").await?;
    mail::notice(&mut tx, &state, user.id, Mail::PasswordChanged).await?;
    tx.audit(None, "password.reset", ("user", user.id), json!({}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn step_up(ctx: Ctx) -> Result<Json<Value>> {
    let session = ctx.session_id.ok_or_else(|| AppError::forbidden("API keys cannot do this."))?;
    ctx.state.limits.take(&format!("step-up:{}", ctx.user_id()), 10.0, 10.0)?;
    let mut tx = ctx.tx().await?;
    let user = auth::user(&mut tx, ctx.user_id()).await?;
    let answer = auth::start(&mut tx, &ctx.state, &user, Purpose::StepUp { session }).await?;
    tx.commit().await?;
    Ok(Json(answer))
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response> {
    // The one route that reads the session by itself.
    if handover::of_browser(&state, &headers).await? {
        return Err(handover::refused());
    }
    if let Some(token) = cookie(&headers, COOKIE) {
        let mut tx = Tx::system(&state).await?;
        let row: Option<(Uuid, Uuid)> =
            sqlx::query_as("UPDATE sessions SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL RETURNING id, user_id")
                .bind(token_hash(token))
                .fetch_optional(&mut *tx)
                .await?;
        if let Some((id, user)) = row {
            tx.audit(None, "session.end", ("user", user), json!({"session_id": id}));
        }
        tx.commit().await?;
    }
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, auth::session_cookie(&state, "", 0))]).into_response())
}

pub async fn break_glass_list(conn: &mut PgConnection, condition: &str, id: Uuid) -> Result<Vec<Value>> {
    type Row = (Uuid, Uuid, String, Uuid, String, String, OffsetDateTime, OffsetDateTime, Option<OffsetDateTime>);
    let sql = format!(
        "SELECT b.id, b.department_id, d.name, b.user_id, u.display_name, b.reason, b.started_at, b.expires_at, b.ended_at
         FROM break_glass b JOIN departments d ON d.id = b.department_id JOIN users u ON u.id = b.user_id
         WHERE {condition} ORDER BY b.started_at DESC LIMIT 200"
    );
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id).fetch_all(conn).await?;
    Ok(rows
        .into_iter()
        .map(|(id, dep, dep_name, user, name, reason, start, end, ended)| {
            json!({"id": id, "department_id": dep, "department_name": dep_name, "user": {"id": user, "name": name}, "reason": reason,
                "started_at": text(start), "expires_at": text(end), "ended_at": ended.map(text)})
        })
        .collect())
}

async fn me_value(conn: &mut PgConnection, access: &Access, session: Option<Uuid>, sso: bool, totp_required: bool) -> Result<Value> {
    let user = auth::user(&mut *conn, access.user_id).await?;
    type G = (String, Option<Uuid>, Option<Uuid>, String);
    let grants: Vec<G> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT g.scope, g.department_id, g.workspace_id, g.role FROM grants g WHERE g.user_id = $1 AND {} ORDER BY g.created_at",
        custody::NOT_SUSPENDED
    )))
    .bind(user.id)
    .fetch_all(&mut *db::as_person(conn, user.id).await?)
    .await?;
    let grants: Vec<Value> = grants
        .into_iter()
        .filter(|g| !(totp_required && g.0 == "platform"))
        .map(|(scope, d, w, role)| json!({"scope": scope, "department_id": d, "workspace_id": w, "role": role}))
        .collect();
    let glass = if access.break_glass_only().is_empty() {
        vec![]
    } else {
        break_glass_list(
            &mut *db::as_person(conn, user.id).await?,
            "b.user_id = $1 AND b.ended_at IS NULL AND b.expires_at > now()",
            user.id,
        )
        .await?
    };
    let suspended = custody::suspended(&mut *conn, user.id).await?;
    let proposals: Vec<Value> = custody::proposals(&mut *conn, access, None).await?.into_iter().map(|p| p.1).collect();
    Ok(json!({
        "user": {"id": user.id, "email": user.email, "display_name": user.display_name, "mfa_method": user.mfa_method, "locale": user.locale},
        "text_ai": crate::broker::openai::notices(conn).await?,
        "grants": grants, "break_glass": glass, "organisation": auth::organisation(conn).await?, "session_id": session, "sso": sso,
        "totp_required": totp_required, "suspended": suspended, "admin_proposals": proposals,
    }))
}

async fn me(ctx: Ctx) -> Result<Json<Value>> {
    if let Some(h) = &ctx.handover {
        return Ok(Json(h.value(&ctx.state, ctx.user_id()).await?));
    }
    let mut tx = ctx.tx().await?;
    Ok(Json(me_value(&mut tx, &ctx.access, ctx.session_id, ctx.sso, ctx.totp_required).await?))
}

#[derive(Deserialize, JsonSchema)]
struct PatchMe {
    display_name: Option<String>,
    /// "en" or "ms"
    locale: Option<String>,
}
async fn patch_me(ctx: Ctx, Body(b): Body<PatchMe>) -> Result<Json<Value>> {
    let name = b.display_name.map(|n| require_text(&n, "Your name", 120)).transpose()?;
    if b.locale.as_deref().is_some_and(|l| l != "en" && l != "ms") {
        return Err(AppError::invalid("The language must be en or ms."));
    }
    let mut tx = ctx.tx().await?;
    sqlx::query("UPDATE users SET display_name = coalesce($2, display_name), locale = coalesce($3, locale) WHERE id = $1")
        .bind(ctx.user_id())
        .bind(&name)
        .bind(&b.locale)
        .execute(&mut *tx)
        .await?;
    if name.is_some() {
        tx.audit(None, "user.renamed", ("user", ctx.user_id()), json!({}));
    }
    let me = me_value(&mut tx, &ctx.access, ctx.session_id, ctx.sso, ctx.totp_required).await?;
    tx.commit().await?;
    Ok(Json(me))
}

async fn sessions(ctx: Ctx) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    type Row = (Uuid, OffsetDateTime, OffsetDateTime, String, String);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, created_at, last_seen_at, ip, user_agent FROM sessions WHERE user_id = $1 AND revoked_at IS NULL
           AND expires_at > now() AND last_seen_at > now() - interval '30 minutes' ORDER BY last_seen_at DESC",
    )
    .bind(ctx.user_id())
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(list(
        rows.into_iter()
            .map(|(id, created, seen, ip, agent)| {
                json!({"id": id, "created_at": text(created), "last_seen_at": text(seen), "ip": ip, "user_agent": agent, "current": Some(id) == ctx.session_id})
            })
            .collect(),
    )))
}

async fn end_session(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    let done = sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL")
        .bind(id)
        .bind(ctx.user_id())
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::not_found());
    }
    tx.audit(None, "session.end", ("user", ctx.user_id()), json!({"session_id": id}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, JsonSchema)]
struct ChangePassword {
    current: String,
    new: String,
}
async fn change_password(ctx: Ctx, Body(b): Body<ChangePassword>) -> Result<StatusCode> {
    ctx.session_id.ok_or_else(|| AppError::forbidden("API keys cannot do this."))?;
    ctx.state.limits.take(&format!("password:{}", ctx.user_id()), 5.0, 5.0)?;
    auth::check_password(&b.new)?;
    let mut tx = ctx.tx().await?;
    let user = auth::user(&mut tx, ctx.user_id()).await?;
    drop(tx);
    if user.password_hash.is_none() {
        return Err(AppError::conflict("no_password", "You sign in through your organisation, so there is no password here."));
    }
    if !auth::verify_password(&ctx.state, b.current, user.password_hash).await? {
        return Err(AppError::bad("wrong_password", "Your current password is not right."));
    }
    let hash = auth::hash_password(&ctx.state, b.new).await?;
    let mut tx = ctx.tx().await?;
    // Whoever used the invitation of somebody else can change the password, too. A code sent to the address shows who it is.
    sqlx::query(
        "UPDATE users SET password_hash = $2, invite_seen_by = CASE WHEN EXISTS (SELECT 1 FROM sessions WHERE id = $3 AND second_step = 'email')
           THEN NULL ELSE invite_seen_by END WHERE id = $1",
    )
        .bind(user.id)
        .bind(hash)
        .bind(ctx.session_id)
        .execute(&mut *tx)
        .await?;
    let ended = auth::revoke_sessions(&mut tx, user.id, ctx.session_id).await?;
    mail::notice(&mut tx, &ctx.state, user.id, Mail::PasswordChanged).await?;
    tx.audit(None, "password.changed", ("user", user.id), json!({"sessions_ended": ended}));
    tx.commit().await?;
    ctx.state.limits.cleared(&auth::everywhere(user.id));
    Ok(StatusCode::NO_CONTENT)
}

async fn begin_totp(ctx: Ctx) -> Result<Json<Value>> {
    ctx.session_id.ok_or_else(|| AppError::forbidden("API keys cannot do this."))?;
    let mut tx = ctx.tx().await?;
    let user = auth::user(&mut tx, ctx.user_id()).await?;
    let secret = totp::new_secret();
    let sealed = ctx.state.master.platform.seal(place("users", "totp_pending", &user.id.to_string(), None), &secret)?;
    sqlx::query("UPDATE users SET totp_pending_sealed = $2 WHERE id = $1").bind(user.id).bind(sealed).execute(&mut *tx).await?;
    let uri = totp::uri(&secret, &user.email, &auth::organisation(&mut tx).await?);
    tx.commit().await?;
    Ok(Json(json!({"totp_uri": uri, "totp_secret": totp::secret_text(&secret)})))
}

#[derive(Deserialize, JsonSchema)]
struct SetMfa {
    /// Only "totp". Going back to e-mailed codes needs an administrator's reset.
    method: String,
    /// The code the authenticator app shows for the new secret.
    code: String,
    step_up: Option<StepUp>,
}
async fn set_mfa(ctx: Ctx, Body(b): Body<SetMfa>) -> Result<StatusCode> {
    if b.method != "totp" {
        return Err(AppError::denied("mfa_downgrade", "Only an administrator's reset can bring back e-mailed codes."));
    }
    let mut tx = ctx.tx().await?;
    let user = auth::user(&mut tx, ctx.user_id()).await?;
    let mail = mail::configured(&mut tx, &ctx.state).await?.is_some();
    let started: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT created_at FROM sessions WHERE id = $1").bind(ctx.session_id).fetch_optional(&mut *tx).await?;
    let pending: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT totp_pending_sealed FROM users WHERE id = $1").bind(user.id).fetch_one(&mut *tx).await?;
    drop(tx);
    // The new app comes first: a slip there must not use up the proof of the old second step.
    let again = || AppError::invalid("Start again: no new authenticator app is waiting.");
    let pending = pending.ok_or_else(again)?;
    let secret = ctx.state.master.platform.open(place("users", "totp_pending", &user.id.to_string(), None), &pending)?;
    let step = totp::check(&secret, &b.code, 0, crate::util::now().unix_timestamp())
        .ok_or_else(|| AppError::bad("invalid_totp", "That code does not match the new authenticator app."))?;
    // Someone who came through single sign-on may have no second step in Echoes to prove yet.
    let nothing_to_prove = ctx.sso && user.totp_sealed.is_none() && !mail && started.is_some_and(|s| auth::fresh(s, 10));
    let proved = if nothing_to_prove { None } else { Some(auth::require_step_up(&ctx, b.step_up.as_ref()).await?) };
    let mut tx = ctx.tx().await?;
    let same: bool = sqlx::query_scalar("SELECT totp_pending_sealed IS NOT DISTINCT FROM $2 FROM users WHERE id = $1 FOR UPDATE")
        .bind(user.id)
        .bind(&pending)
        .fetch_one(&mut *tx)
        .await?;
    if !same {
        return Err(again());
    }
    if proved.as_deref() == Some("email") {
        mail_trust::proved_by_code(&mut tx, user.id, "mfa_reset").await?;
    }
    auth::save_totp(&mut tx, &ctx.state, user.id, &secret, step).await?;
    mail::notice(&mut tx, &ctx.state, user.id, Mail::MfaChanged).await?;
    // The step just proved the new app, so this session satisfies the authenticator rule.
    sqlx::query("UPDATE sessions SET second_step = 'totp' WHERE id = $1").bind(ctx.session_id).execute(&mut *tx).await?;
    tx.audit(None, "mfa.changed", ("user", user.id), json!({"from": user.mfa_method, "to": "totp"}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
