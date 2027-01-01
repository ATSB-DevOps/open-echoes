//! Giving a department its administrator back, and restoring access after a reset. The rules are in [`crate::custody`].

use super::reason;
use crate::api::{Api, doc};
use crate::auth;
use crate::authz::Role;
use crate::ctx::Ctx;
use crate::custody;
use crate::error::{AppError, Result};
use crate::util::{Body, Id, newest};
use axum::Json;
use axum::http::StatusCode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "People and access";
    api.get(
        "/access-restorations",
        restorations,
        doc(T, "Accounts whose access waits after a reset")
            .ok("{items: [AccessRestoration], next: string?, total: int}")
            .note("After an administrator resets an account, its access to each department stops until that department restores it. The newest 500; total counts all."),
    );
    api.post("/access-restorations/{id}/approve", restore, doc(T, "Restore the access of an account that was reset"));
    api.post(
        "/departments/{id}/admin-proposals",
        propose,
        doc(T, "Propose an administrator for a department that has none left").body::<Propose>().ok("AdminProposal").note(
            "A second platform administrator approves it. Without one it takes effect after 72 hours, unless someone in the department objects. If a platform administrator's own action took the last administrator away in the last 90 days, waiting is closed and \"echoes-api approve-admin-proposal\" on the server is the way left: needs says which of these applies.",
        ),
    );
    api.post("/admin-proposals/{id}/approve", approve, doc(T, "Approve a proposed administrator"));
    api.post("/admin-proposals/{id}/object", object, doc(T, "Stop a proposed administrator").body::<Object>());
}

async fn restorations(ctx: Ctx) -> Result<Json<Value>> {
    let own = ctx.access.departments_with(Role::Admin);
    let platform = ctx.access.platform_role() == Some(Role::Admin);
    if !platform && own.is_empty() {
        return Err(AppError::forbidden("Only administrators can see this."));
    }
    let only = (!platform).then_some(own.as_slice());
    let mut tx = ctx.tx().await?;
    Ok(Json(newest(custody::restorations(&mut tx, &ctx.access, only).await?)))
}
async fn restore(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    custody::restore(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, JsonSchema)]
struct Propose {
    email: String,
    /// At least 10 characters. The department and both audit logs see it.
    reason: String,
}
async fn propose(ctx: Ctx, Id(department): Id, Body(b): Body<Propose>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let why = reason(&b.reason, 10)?;
    let email = auth::clean_email(&b.email)?;
    let mut tx = ctx.tx().await?;
    let user: Option<(Uuid, bool)> =
        sqlx::query_as("SELECT id, email_unverified FROM users WHERE lower(email) = $1 AND kind = 'person' AND NOT disabled")
            .bind(email)
            .fetch_optional(&mut *tx)
            .await?;
    let (user, unverified) =
        user.ok_or_else(|| AppError::bad("no_such_user", "No account has this e-mail address. Add the person first."))?;
    super::people::address_shown(unverified)?;
    let v = custody::propose(&mut tx, &ctx, department, user, &why).await?;
    tx.commit().await?;
    Ok(Json(v))
}
async fn approve(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    custody::approve(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize, JsonSchema)]
struct Object {
    reason: String,
}
async fn object(ctx: Ctx, Id(id): Id, Body(b): Body<Object>) -> Result<StatusCode> {
    if ctx.access.service {
        return Err(AppError::forbidden("API keys cannot do this."));
    }
    let why = reason(&b.reason, 5)?;
    let mut tx = ctx.tx().await?;
    custody::object(&mut tx, &ctx, id, &why).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
