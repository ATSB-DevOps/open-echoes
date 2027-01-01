//! User accounts, their links and resets, grants and break-glass.

use super::reason;
use crate::api::{Api, doc};
use crate::auth::{self, StepUp, require_step_up};
use crate::authz::{self, Role, Scope};
use crate::ctx::Ctx;
use crate::custody::{self, AdminState};
use crate::db::{self, Tx};
use crate::error::{AppError, Result};
use crate::mail::{self, Mail, Recipient};
use crate::measures::raise;
use crate::offers;
use crate::util::{Body, Id, People, Q, list, newest, require_text, text, text_opt};
use axum::Json;
use axum::http::StatusCode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

const INVITE_HOURS: i32 = 72;
const RESET_HOURS: i32 = 24;

pub fn routes(api: &mut Api) {
    const T: &str = "People and access";
    api.get(
        "/users",
        users,
        doc(T, "Accounts")
            .ok("{items: [User], next: string?}")
            .note("Administrators of a department or workspace see the names of the people who have access to one of their departments, and nobody else. email is null for people whose access the caller does not manage: only administrators see addresses, each of the people in the department or workspace that is theirs. To give access to another person they type the whole e-mail address into POST /grants."),
    );
    api.post("/users", add_user, doc(T, "Add an account").body::<NewUser>().ok("User"));
    api.patch("/users/{id}", patch_user, doc(T, "Change or block an account").body::<PatchUser>().ok("User"));
    api.post("/users/{id}/invite", invite, doc(T, "Send an invitation link").ok("{invite_url: string?, mailed: bool}")
        .note("When e-mail works, the link goes only to the person and invite_url is null. Otherwise it is shown here, and the account records who saw it."));
    api.post("/users/{id}/reset-password", reset_password, doc(T, "Make a password reset link, shown once").ok("{reset_url: string}"));
    api.post("/users/{id}/reset-mfa", reset_mfa, doc(T, "Forget the authenticator app of an account"));
    api.delete("/users/{id}/sessions", end_sessions, doc(T, "Sign an account out everywhere"));
    api.get(
        "/grants",
        grants,
        doc(T, "Who has access to a scope")
            .query::<GrantQuery>()
            .ok("{items: [Grant], next: string?}")
            .note("Whoever may not give access there gets the names only: email is null, except one's own, and open offers are left out."),
    );
    api.post(
        "/grants",
        add_grant,
        doc(T, "Give access, or change a role given by hand")
            .body::<NewGrant>()
            .ok("Grant")
            .note("Only a department's own administrators give access to it. A platform administrator may name the first one of a department that is still empty. When the address is not of somebody whom the caller sees in GET /users, the answer is an offer (pending true), whether or not there is such an account: it becomes access when the person next signs in, within 14 days."),
    );
    api.delete("/grants/{id}", remove_grant, doc(T, "Take access away"));
    api.post(
        "/grants/{id}/confirm",
        confirm_offer,
        doc(T, "Confirm an offer that waits").ok("Grant").note(
            "An offer waits (waits: \"invitation_seen\") when the person signed in to an account whose invitation link was seen by somebody else, who could have used it. Whoever may give that access confirms that the account is in the right hands, and it becomes access at once.",
        ),
    );
    api.get(
        "/break-glass",
        glasses,
        doc(T, "Emergency access, open and past")
            .ok("{items: [BreakGlass], next: string?, total: int}")
            .note("The newest 200. total counts all."),
    );
    api.post("/break-glass", break_glass, doc(T, "Open emergency read access to a department").body::<NewGlass>().ok("BreakGlass"));
    api.post("/break-glass/{id}/end", end_glass, doc(T, "End emergency access").ok("BreakGlass"));
}

#[derive(sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    email: String,
    display_name: String,
    disabled: bool,
    mfa_method: String,
    local_allowed: bool,
    sso: bool,
    email_unverified: bool,
    invited: bool,
    created_at: OffsetDateTime,
    last_sign_in_at: Option<OffsetDateTime>,
    seen_id: Option<Uuid>,
    seen_name: Option<String>,
    /// The reader manages the access of this person.
    #[sqlx(default)]
    managed: bool,
}
impl UserRow {
    /// Who else has had the invitation link in hand and could have used it.
    fn seen_by(&self) -> Value {
        self.seen_id.map_or(Value::Null, |id| json!({"id": id, "name": self.seen_name}))
    }
    fn value(&self) -> Value {
        json!({"id": self.id, "email": self.email, "display_name": self.display_name, "disabled": self.disabled, "mfa_method": self.mfa_method,
            "local_allowed": self.local_allowed, "sso": self.sso, "email_unverified": self.email_unverified, "invited": self.invited, "created_at": text(self.created_at),
            "last_sign_in_at": text_opt(self.last_sign_in_at), "invite_seen_by": self.seen_by()})
    }
}
const USER: &str = "SELECT u.id, u.email, u.display_name, u.disabled, u.mfa_method, u.local_allowed, u.oidc_subject IS NOT NULL AS sso, u.email_unverified,
    u.password_hash IS NULL AND EXISTS (SELECT 1 FROM user_links l WHERE l.user_id = u.id AND l.kind = 'invite' AND l.used_at IS NULL AND l.expires_at > now()) AS invited,
    u.created_at, u.last_sign_in_at, s.id AS seen_id, s.display_name AS seen_name FROM users u LEFT JOIN users s ON s.id = u.invite_seen_by WHERE u.kind = 'person'";

/// Has access to one of the departments $2, or to a workspace in it.
const SHARED: &str = "EXISTS (SELECT 1 FROM grants g WHERE g.user_id = u.id AND g.department_id = ANY($2))";

async fn users(ctx: Ctx) -> Result<Json<Value>> {
    let platform = ctx.access.platform_role().is_some();
    if !platform && !ctx.access.is_any_admin() {
        return Err(AppError::forbidden("Only administrators can see the list of accounts."));
    }
    let mut tx = ctx.tx().await?;
    let managed = "EXISTS (SELECT 1 FROM grants g WHERE g.user_id = u.id AND (g.department_id = ANY($4) OR g.workspace_id = ANY($5)))";
    let columns = USER.replacen(" FROM users u", &format!(", ($3 OR {managed}) AS managed FROM users u"), 1);
    let (departments, workspaces) = ctx.access.administers();
    let rows: Vec<UserRow> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{columns} AND ($1 OR {SHARED}) ORDER BY lower(u.display_name), u.id")))
            .bind(platform)
            .bind(ctx.access.department_ids())
            .bind(ctx.access.platform_role() == Some(Role::Admin))
            .bind(departments)
            .bind(workspaces)
            .fetch_all(&mut *tx)
            .await?;
    let shown = |u: &UserRow| {
        let mut v = if platform {
            u.value()
        } else {
            json!({"id": u.id, "email": u.email, "display_name": u.display_name, "email_unverified": u.email_unverified, "invite_seen_by": u.seen_by()})
        };
        if !u.managed && u.id != ctx.user_id() {
            v["email"] = Value::Null;
        }
        v
    };
    Ok(Json(list(rows.iter().filter(|u| platform || !u.disabled).map(shown).collect())))
}
/// Somebody could have entered the address of another person at the sign-in service.
pub fn address_shown(unverified: bool) -> Result<()> {
    let message = "Nobody has shown yet that the e-mail address of this account is theirs. They have to sign in once with a code sent to it, or through a sign-in service that says it is confirmed.";
    if unverified { Err(AppError::conflict("email_unverified", message)) } else { Ok(()) }
}
async fn user_value(tx: &mut Tx, id: Uuid) -> Result<Value> {
    let row: Option<UserRow> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{USER} AND u.id = $1"))).bind(id).fetch_optional(&mut **tx).await?;
    Ok(row.ok_or_else(AppError::not_found)?.value())
}
async fn person(tx: &mut Tx, id: Uuid) -> Result<auth::User> {
    user_value(tx, id).await?;
    auth::user(tx, id).await
}

#[derive(Deserialize, JsonSchema)]
struct NewUser {
    email: String,
    display_name: String,
    /// "en" or "ms": the language of e-mails.
    locale: Option<String>,
    local_allowed: Option<bool>,
}
async fn add_user(ctx: Ctx, Body(b): Body<NewUser>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let email = auth::clean_email(&b.email)?;
    let name = require_text(&b.display_name, "The name", 120)?;
    let locale = b.locale.unwrap_or_else(|| "en".into());
    if locale != "en" && locale != "ms" {
        return Err(AppError::invalid("The language must be en or ms."));
    }
    let mut tx = ctx.tx().await?;
    let method = if mail::configured(&mut tx, &ctx.state).await?.is_some() { "email" } else { "totp" };
    let id = Uuid::new_v4();
    let done = sqlx::query(
        "INSERT INTO users (id, email, display_name, mfa_method, locale, local_allowed) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(email)
    .bind(name)
    .bind(method)
    .bind(locale)
    .bind(b.local_allowed.unwrap_or(false))
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::conflict("user_exists", "There is already an account with this e-mail address."));
    }
    tx.audit(None, "user.created", ("user", id), json!({}));
    let v = user_value(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

/// Someone else must stay able to run the platform. Holds the rows so that two changes cannot both pass.
async fn keep_platform_admin(tx: &mut Tx, without: Uuid) -> Result<()> {
    let others: Vec<Uuid> = sqlx::query_scalar(
        "SELECT g.id FROM grants g JOIN users u ON u.id = g.user_id WHERE g.scope = 'platform' AND g.role = 'admin' AND NOT u.disabled
           AND g.user_id <> $1 FOR UPDATE OF g",
    )
    .bind(without)
    .fetch_all(&mut **tx)
    .await?;
    if others.is_empty() {
        return Err(AppError::conflict("last_admin", "This is the last platform administrator. Add another one first."));
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct PatchUser {
    display_name: Option<String>,
    disabled: Option<bool>,
    local_allowed: Option<bool>,
}
async fn patch_user(ctx: Ctx, Id(id): Id, Body(b): Body<PatchUser>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let name = b.display_name.as_deref().map(|n| require_text(n, "The name", 120)).transpose()?;
    let mut tx = ctx.tx().await?;
    person(&mut tx, id).await?;
    let led = custody::led_by(&mut tx, id).await?;
    if b.disabled == Some(true) {
        if id == ctx.user_id() {
            return Err(AppError::conflict("own_account", "You cannot block your own account."));
        }
        keep_platform_admin(&mut tx, id).await?;
        auth::revoke_sessions(&mut tx, id, None).await?;
    }
    sqlx::query("UPDATE users SET display_name = coalesce($2, display_name), disabled = coalesce($3, disabled), local_allowed = coalesce($4, local_allowed) WHERE id = $1")
        .bind(id)
        .bind(&name)
        .bind(b.disabled)
        .bind(b.local_allowed)
        .execute(&mut *tx)
        .await?;
    tx.audit(
        None,
        "user.changed",
        ("user", id),
        json!({"name_changed": name.is_some(), "disabled": b.disabled, "local_allowed": b.local_allowed}),
    );
    custody::note_lost(&mut tx, &led, ctx.user_id()).await?;
    let v = user_value(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

async fn invite(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let mut tx = ctx.tx().await?;
    let user = person(&mut tx, id).await?;
    if user.disabled {
        return Err(AppError::conflict("user_disabled", "This account is blocked."));
    }
    if user.password_hash.is_some() {
        return Err(AppError::conflict("already_active", "This person already has a password. Make a reset link instead."));
    }
    let active: bool = sqlx::query_scalar("SELECT oidc_subject IS NOT NULL OR last_sign_in_at IS NOT NULL FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if active {
        // The link opens an account that someone already uses, just as a reset link does.
        someone_else(&ctx, id)?;
        custody::suspend(&mut tx, id, &[ctx.user_id()], "password_reset", json!({})).await?;
        auth::revoke_sessions(&mut tx, id, None).await?;
    }
    let token = auth::new_link(&mut tx, id, "invite", Some(ctx.user_id()), INVITE_HOURS).await?;
    let url = format!("{}/invite#{token}", ctx.state.cfg.public_url);
    let mailed = mail::configured(&mut tx, &ctx.state).await?.is_some();
    if mailed {
        let to = Recipient { user_id: Some(id), email: &user.email, locale: &user.locale };
        mail::enqueue(&mut tx, &ctx.state, to, Mail::Invite { url: &url, hours: INVITE_HOURS as i64 }).await?;
    }
    // A new link ends the ones before it, so only this one counts.
    sqlx::query("UPDATE users SET invite_seen_by = $2 WHERE id = $1")
        .bind(id)
        .bind((!mailed).then_some(ctx.user_id()))
        .execute(&mut *tx)
        .await?;
    tx.audit(None, "user.invited", ("user", id), json!({"mailed": mailed, "link_shown": !mailed, "was_active": active}));
    tx.commit().await?;
    Ok(Json(json!({"invite_url": (!mailed).then_some(url), "mailed": mailed})))
}

/// An administrator must not use a reset to get around their own second step.
fn someone_else(ctx: &Ctx, id: Uuid) -> Result<()> {
    if id == ctx.user_id() { Err(AppError::conflict("own_account", "Use My account for your own account.")) } else { Ok(()) }
}

async fn reset_password(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    someone_else(&ctx, id)?;
    let mut tx = ctx.tx().await?;
    if person(&mut tx, id).await?.disabled {
        return Err(AppError::conflict("user_disabled", "This account is blocked."));
    }
    let token = auth::new_link(&mut tx, id, "reset", Some(ctx.user_id()), RESET_HOURS).await?;
    auth::device::forget(&mut tx, id).await?;
    custody::suspend(&mut tx, id, &[ctx.user_id()], "password_reset", json!({})).await?;
    mail::notice(&mut tx, &ctx.state, id, Mail::ResetIssued).await?;
    tx.audit(None, "password.reset_issued", ("user", id), json!({}));
    tx.commit().await?;
    Ok(Json(json!({"reset_url": format!("{}/reset#{token}", ctx.state.cfg.public_url)})))
}

async fn reset_mfa(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    ctx.access.require_platform(Role::Admin)?;
    someone_else(&ctx, id)?;
    let mut tx = ctx.tx().await?;
    person(&mut tx, id).await?;
    let method = if mail::configured(&mut tx, &ctx.state).await?.is_some() { "email" } else { "totp" };
    sqlx::query("UPDATE users SET mfa_method = $2, totp_sealed = NULL, totp_pending_sealed = NULL WHERE id = $1")
        .bind(id)
        .bind(method)
        .execute(&mut *tx)
        .await?;
    auth::revoke_sessions(&mut tx, id, None).await?;
    custody::suspend(&mut tx, id, &[ctx.user_id()], "mfa_reset", json!({})).await?;
    mail::notice(&mut tx, &ctx.state, id, Mail::MfaChanged).await?;
    tx.audit(None, "mfa.reset", ("user", id), json!({"method": method}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn end_sessions(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    ctx.access.require_platform(Role::Admin)?;
    let mut tx = ctx.tx().await?;
    person(&mut tx, id).await?;
    let ended = auth::revoke_sessions(&mut tx, id, None).await?;
    tx.audit(None, "sessions.ended", ("user", id), json!({"count": ended}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

type GrantRow = (
    Uuid,
    Uuid,
    String,
    String,
    String,
    Option<Uuid>,
    String,
    String,
    OffsetDateTime,
    Option<String>,
    Option<Uuid>,
    Option<String>,
    bool,
    bool,
);
const GRANT: &str =
    "SELECT g.id, u.id, u.display_name, u.email, g.scope, coalesce(g.workspace_id, g.department_id), g.role, g.source, g.created_at, g.rule_group, s.id, s.display_name,
    u.kind = 'service', u.email_unverified FROM grants g JOIN users u ON u.id = g.user_id LEFT JOIN users s ON s.id = u.invite_seen_by";
fn grant_value(r: GrantRow) -> Value {
    json!({"id": r.0, "user": {"id": r.1, "display_name": r.2, "email": r.3, "email_unverified": r.13, "service": r.12, "invite_seen_by": r.10.map(|id| json!({"id": id, "name": r.11}))}, "scope": r.4, "scope_id": r.5, "role": r.6, "source": r.7, "rule": r.9, "created_at": text(r.8)})
}
/// Grants of some principals in all departments, by principal. The caller leaves out what is not for its reader.
pub async fn grants_of(conn: &mut PgConnection, users: &[Uuid]) -> Result<Vec<(Uuid, Value)>> {
    let rows: Vec<GrantRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{GRANT} WHERE g.user_id = ANY($1) ORDER BY g.created_at")))
        .bind(users)
        .fetch_all(&mut *db::whole_access(conn).await?)
        .await?;
    Ok(rows.into_iter().map(|r| (r.1, grant_value(r))).collect())
}

#[derive(Deserialize, JsonSchema)]
struct GrantQuery {
    scope: Scope,
    id: Option<Uuid>,
}
async fn grants(ctx: Ctx, Q(q): Q<GrantQuery>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let manages = match (q.scope, q.id) {
        (Scope::Platform, _) => {
            ctx.access.require_platform(Role::Viewer)?;
            ctx.access.manages_access(None, None)
        }
        // Access lists of items are picked from these, so workspace administrators may read them.
        (Scope::Department, Some(d)) => {
            let staff = ctx.access.platform_role().is_some();
            if !staff && ctx.access.department_role(d) < Some(Role::Operator) && !ctx.access.runs_workspace_in(d) {
                ctx.access.require_department(d, Role::Operator)?;
            }
            if staff {
                tx.manage_access().await?;
            }
            ctx.access.manages_access(Some(d), None)
        }
        (Scope::Workspace, Some(w)) => authz::workspace(&mut tx, &ctx.access, w, Role::Operator).await?.1 == Role::Admin,
        _ => return Err(AppError::invalid("id is missing.")),
    };
    let rows: Vec<GrantRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{GRANT} WHERE g.scope = $1 AND ($2::uuid IS NULL OR coalesce(g.workspace_id, g.department_id) = $2) ORDER BY lower(u.display_name), g.created_at"
    )))
    .bind(q.scope.as_str())
    .bind(if q.scope == Scope::Platform { None } else { q.id })
    .fetch_all(&mut *tx)
    .await?;
    let mut all: Vec<Value> = rows.into_iter().map(grant_value).collect();
    // The work needs the names. The addresses are for those who give access.
    for g in all.iter_mut().filter(|g| !manages && g["user"]["id"] != json!(ctx.user_id())) {
        g["user"]["email"] = Value::Null;
        g["user"]["email_unverified"] = Value::Null;
    }
    if let Some(id) = q.id.filter(|_| manages && q.scope != Scope::Platform) {
        all.extend(offers::open(&mut tx, q.scope, id).await?);
    }
    Ok(Json(list(all)))
}

/// Who may give access in a scope. Returns the department the change belongs to.
async fn may_give(tx: &mut Tx, ctx: &Ctx, b: &NewGrant, target: Uuid, person: bool) -> Result<Option<Uuid>> {
    match (b.scope, b.scope_id) {
        (Scope::Platform, _) => {
            ctx.access.require_platform(Role::Admin)?;
            someone_else(ctx, target)?;
            Ok(None)
        }
        (Scope::Department, Some(d)) => {
            if ctx.access.department_role(d) == Some(Role::Admin) {
                return Ok(Some(d));
            }
            // A platform role opens no department. It only names the first administrator of one that is still empty.
            if ctx.access.platform_role() != Some(Role::Admin) {
                return ctx.access.require_department(d, Role::Admin).map(|_| Some(d));
            }
            if custody::state_locked(tx, &ctx.state, d).await? == AdminState::Empty && person && b.role == Role::Admin {
                return Ok(Some(d));
            }
            Err(department_admin_only())
        }
        (Scope::Workspace, Some(w)) => Ok(Some(authz::workspace(tx, &ctx.access, w, Role::Admin).await?.0.department_id)),
        _ => Err(AppError::invalid("scope_id is missing.")),
    }
}
/// Who may take access away. Here a platform administrator may help: it opens nothing.
async fn may_take(tx: &mut Tx, ctx: &Ctx, scope: Scope, id: Option<Uuid>, target: Uuid) -> Result<Option<Uuid>> {
    match (scope, id) {
        (Scope::Platform, _) => {
            ctx.access.require_platform(Role::Admin)?;
            someone_else(ctx, target)?;
            Ok(None)
        }
        (Scope::Department, Some(d)) => {
            if ctx.access.platform_role() != Some(Role::Admin) {
                ctx.access.require_department(d, Role::Admin)?;
            }
            Ok(Some(d))
        }
        (Scope::Workspace, Some(w)) => Ok(Some(authz::workspace(tx, &ctx.access, w, Role::Admin).await?.0.department_id)),
        _ => Err(AppError::invalid("scope_id is missing.")),
    }
}
fn department_admin_only() -> AppError {
    AppError::denied("department_admin_only", "Only an administrator of the department can give access to it.")
}

/// A key acts with all the access of its account. Whoever made it for less must not end up with more.
async fn revoke_foreign_keys(tx: &mut Tx, account: Uuid, department: Uuid) -> Result<()> {
    let admins = custody::admins(tx, department).await?;
    let revoked: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE service_keys SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()
           AND (created_by IS NULL OR NOT created_by = ANY($2)) RETURNING id",
    )
    .bind(account)
    .bind(admins)
    .fetch_all(&mut **tx)
    .await?;
    for key in revoked {
        tx.audit(
            None,
            "api_key.revoked",
            ("service_account", account),
            json!({"revoked_key_id": key, "because": "access_given", "department_id": department}),
        );
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct NewGrant {
    email: Option<String>,
    user_id: Option<Uuid>,
    scope: Scope,
    scope_id: Option<Uuid>,
    role: Role,
}
async fn add_grant(ctx: Ctx, Body(b): Body<NewGrant>) -> Result<Json<Value>> {
    let platform = ctx.access.platform_role() == Some(Role::Admin);
    if !platform && !ctx.access.is_any_admin() {
        return Err(AppError::forbidden("Only administrators can give access."));
    }
    let mut tx = ctx.tx().await?;
    let email = if b.user_id.is_none() { auth::clean_email(b.email.as_deref().unwrap_or(""))? } else { String::new() };
    let target: Option<(Uuid, String, bool, bool, bool)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT u.id, u.kind, u.disabled, u.email_unverified, {SHARED} FROM users u WHERE u.id = $1 OR ($1 IS NULL AND lower(u.email) = $3 AND u.kind = 'person')"
    )))
    .bind(b.user_id)
    .bind(ctx.access.department_ids())
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await?;
    let known = target.as_ref().is_some_and(|t| t.4);
    // Who has an account here is not told to a department, so the answer is the same for every other address.
    if b.user_id.is_none() && !known && ctx.access.platform_role().is_none() && b.scope != Scope::Platform {
        ctx.state.limits.take(&format!("offer:{}", ctx.user_id()), 20.0, 20.0)?;
        let department = may_give(&mut tx, &ctx, &b, Uuid::nil(), true).await?.ok_or_else(|| AppError::invalid("scope_id is missing."))?;
        let v = offers::make(&mut tx, &ctx, &email, b.scope, (department, b.scope_id), b.role).await?;
        tx.commit().await?;
        return Ok(Json(v));
    }
    let (user, kind, disabled, unverified, _) =
        target.ok_or_else(|| AppError::bad("no_such_user", "No account has this e-mail address. Add the person first."))?;
    if disabled {
        return Err(AppError::conflict("user_disabled", "This account is blocked."));
    }
    address_shown(unverified)?;
    if kind == "service" && b.scope == Scope::Platform {
        return Err(AppError::invalid("A service account cannot have a platform role."));
    }
    sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR NO KEY UPDATE").bind(user).execute(&mut *tx).await?;
    let department = may_give(&mut tx, &ctx, &b, user, kind == "person").await?;
    if platform {
        tx.manage_access().await?;
    }
    let led = custody::led_by(&mut tx, user).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO grants AS g (id, user_id, scope, department_id, workspace_id, role, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7)
         ON CONFLICT (user_id, scope, coalesce(workspace_id, department_id, '00000000-0000-0000-0000-000000000000'), source)
         DO UPDATE SET role = $6, created_by = $7, created_at = CASE WHEN g.role = $6 THEN g.created_at ELSE now() END RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(user)
    .bind(b.scope.as_str())
    .bind(department)
    .bind(if b.scope == Scope::Workspace { b.scope_id } else { None })
    .bind(b.role.as_str())
    .bind(ctx.user_id())
    .fetch_one(&mut *tx)
    .await?;
    if let Some(d) = department.filter(|_| kind == "service") {
        revoke_foreign_keys(&mut tx, user, d).await?;
    }
    let first = department.is_some_and(|d| b.scope == Scope::Department && ctx.access.department_role(d) != Some(Role::Admin));
    let detail = json!({"grant_id": id, "scope": b.scope.as_str(), "scope_id": b.scope_id, "role": b.role.as_str(), "first_admin": first});
    tx.audit(department, "grant.added", ("user", user), detail.clone());
    if first {
        tx.audit(None, "grant.added", ("user", user), detail);
    }
    if platform {
        custody::note_lost(&mut tx, &led, ctx.user_id()).await?;
    }
    let row: GrantRow = sqlx::query_as(sqlx::AssertSqlSafe(format!("{GRANT} WHERE g.id = $1"))).bind(id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(grant_value(row)))
}

async fn confirm_offer(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (scope, target, role) = offers::find(&mut tx, id).await?.ok_or_else(AppError::not_found)?;
    let asked = NewGrant { email: None, user_id: None, scope, scope_id: Some(target), role };
    may_give(&mut tx, &ctx, &asked, Uuid::nil(), true).await?;
    let grant = offers::confirm(&mut tx, id, ctx.user_id()).await?;
    let row: GrantRow = sqlx::query_as(sqlx::AssertSqlSafe(format!("{GRANT} WHERE g.id = $1"))).bind(grant).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(grant_value(row)))
}

async fn remove_grant(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    if ctx.access.platform_role().is_some() {
        tx.manage_access().await?;
    }
    if let Some((scope, target, _)) = offers::find(&mut tx, id).await? {
        may_take(&mut tx, &ctx, scope, Some(target), Uuid::nil()).await?;
        offers::withdraw(&mut tx, id).await?;
        tx.commit().await?;
        return Ok(StatusCode::NO_CONTENT);
    }
    let row: Option<(Uuid, String, Option<Uuid>, String, String)> =
        sqlx::query_as("SELECT user_id, scope, coalesce(workspace_id, department_id), role, source FROM grants WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (user, scope, scope_id, role, source) = row.ok_or_else(AppError::not_found)?;
    let kind = match scope.as_str() {
        "platform" => Scope::Platform,
        "department" => Scope::Department,
        _ => Scope::Workspace,
    };
    // Someone who may not even see the scope learns nothing about the grant.
    let department = may_take(&mut tx, &ctx, kind, scope_id, user).await?;
    if source == "oidc" {
        return Err(AppError::conflict("managed_by_sso", "This access comes from single sign-on. Change the person's groups there."));
    }
    if kind == Scope::Platform && role == "admin" {
        keep_platform_admin(&mut tx, user).await?;
    }
    let led = custody::led_by(&mut tx, user).await?;
    sqlx::query("DELETE FROM grants WHERE id = $1").bind(id).execute(&mut *tx).await?;
    tx.audit(department, "grant.removed", ("user", user), json!({"grant_id": id, "scope": scope, "scope_id": scope_id, "role": role}));
    if ctx.access.platform_role() == Some(Role::Admin) {
        custody::note_lost(&mut tx, &led, ctx.user_id()).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

type GlassRow = (Uuid, Uuid, String, Uuid, String, OffsetDateTime, OffsetDateTime, Option<OffsetDateTime>, i64);
const GLASS: &str = "SELECT b.id, b.department_id, d.name, b.user_id, b.reason, b.started_at, b.expires_at, b.ended_at, count(*) OVER () FROM break_glass b JOIN departments d ON d.id = b.department_id";
/// The newest emergency access records, and how many there are. `departments` None means all.
pub async fn glass_values(conn: &mut PgConnection, departments: Option<&[Uuid]>, open_only: bool) -> Result<(Vec<Value>, i64)> {
    let rows: Vec<GlassRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{GLASS} WHERE ($1::uuid[] IS NULL OR b.department_id = ANY($1)) AND (NOT $2 OR (b.ended_at IS NULL AND b.expires_at > now())) ORDER BY b.started_at DESC LIMIT 200"
    )))
    .bind(departments)
    .bind(open_only)
    .fetch_all(&mut *conn)
    .await?;
    let people = People::load(conn, rows.iter().map(|r| Some(r.3))).await?;
    let total = rows.first().map_or(0, |r| r.8);
    let items = rows
        .into_iter()
        .map(|(id, department, name, user, reason, started, expires, ended, _)| {
            json!({"id": id, "department_id": department, "department_name": name, "user": people.get(Some(user)), "reason": reason,
                "started_at": text(started), "expires_at": text(expires), "ended_at": text_opt(ended)})
        })
        .collect();
    Ok((items, total))
}
async fn glasses(ctx: Ctx) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    if ctx.access.platform_role().is_some() {
        tx.manage_access().await?;
        return Ok(Json(newest(glass_values(&mut tx, None, false).await?)));
    }
    let own = ctx.access.departments_with(Role::Admin);
    if own.is_empty() {
        return Err(AppError::forbidden("Only administrators can see this."));
    }
    Ok(Json(newest(glass_values(&mut tx, Some(&own), false).await?)))
}
#[derive(Deserialize, JsonSchema)]
struct NewGlass {
    department_id: Uuid,
    /// At least 20 characters. Goes into both audit logs.
    reason: String,
    /// 1 to 60
    minutes: i32,
    step_up: Option<StepUp>,
}
async fn break_glass(ctx: Ctx, Body(b): Body<NewGlass>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let why = reason(&b.reason, 20)?;
    if !(1..=60).contains(&b.minutes) {
        return Err(AppError::invalid("Emergency access lasts 1 to 60 minutes."));
    }
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM departments WHERE id = $1)")
        .bind(b.department_id)
        .fetch_one(&ctx.state.db)
        .await?;
    if !known {
        return Err(AppError::not_found());
    }
    require_step_up(&ctx, b.step_up.as_ref()).await?;
    let mut tx = ctx.tx_scope(db::Scope::System).await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO break_glass (id, user_id, department_id, reason, expires_at, session_id) VALUES ($1,$2,$3,$4, now() + make_interval(mins => $5), $6)",
    )
    .bind(id)
    .bind(ctx.user_id())
    .bind(b.department_id)
    .bind(&why)
    .bind(b.minutes)
    .bind(ctx.session_id)
    .execute(&mut *tx)
    .await?;
    for chain in [None, Some(b.department_id)] {
        tx.audit(
            chain,
            "break_glass.opened",
            ("break_glass", id),
            json!({"department_id": b.department_id, "minutes": b.minutes, "reason": why}),
        );
    }
    for used in raise::emergencies(&mut tx, &[id]).await? {
        raise::raise(&mut tx, &ctx.state, &used.condition()).await?;
    }
    // What was opened with an access just before has to be on record for this one too.
    ctx.state.forget_views(ctx.user_id());
    glass_done(tx, id).await
}
async fn end_glass(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx_scope(db::Scope::System).await?;
    let row: Option<(Uuid, Uuid)> =
        sqlx::query_as("SELECT user_id, department_id FROM break_glass WHERE id = $1").bind(id).fetch_optional(&mut *tx).await?;
    let (user, department) = row.ok_or_else(AppError::not_found)?;
    let may = user == ctx.user_id()
        || ctx.access.platform_role() == Some(Role::Admin)
        || ctx.access.department_role(department) == Some(Role::Admin);
    if !may {
        return Err(AppError::not_found());
    }
    let done = sqlx::query("UPDATE break_glass SET ended_at = now() WHERE id = $1 AND ended_at IS NULL AND expires_at > now()")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() > 0 {
        for chain in [None, Some(department)] {
            tx.audit(chain, "break_glass.ended", ("break_glass", id), json!({"department_id": department}));
        }
        raise::refresh_emergencies(&mut tx).await?;
    }
    glass_done(tx, id).await
}
async fn glass_done(mut tx: Tx, id: Uuid) -> Result<Json<Value>> {
    let v = glass_values(&mut tx, None, false).await?.0.into_iter().find(|v| v["id"] == json!(id)).ok_or_else(AppError::not_found)?;
    tx.commit().await?;
    Ok(Json(v))
}
