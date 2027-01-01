//! Handing the device to a witness and taking it back. The rules are in [`crate::handover`].

use super::signing::for_signing;
use crate::api::{Api, doc};
use crate::auth::StepUp;
use crate::ctx::Ctx;
use crate::error::{AppError, Result};
use crate::handover::{self, Proof};
use crate::util::Body;
use axum::Json;
use axum::http::StatusCode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Session";
    api.post(
        "/me/active",
        active,
        doc(T, "Say that the person is still at work").note("For typing, listening and recording, which send nothing else."),
    );
    api.post(
        "/me/handover",
        start,
        doc(T, "Hand the device to a witness or an interpreter").body::<Start>().ok("HandedOver").note(
            "Until it is taken back, this session answers only GET /me, the text to sign, the signature, POST /auth/step-up and POST /me/handover/end. Everything else is 403 handed_over. After 30 minutes without a signature the session ends.",
        ),
    );
    api.post(
        "/me/handover/end",
        end,
        doc(T, "Take the device back")
            .body::<End>()
            .note("Needs the officer's password or step_up. Signing in again in the same browser does it as well."),
    );
}

async fn active(ctx: Ctx) -> Result<StatusCode> {
    let session = ctx.session_id.ok_or_else(|| AppError::forbidden("API keys cannot do this."))?;
    sqlx::query("UPDATE sessions SET last_seen_at = now() WHERE id = $1").bind(session).execute(&ctx.state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, JsonSchema)]
struct Start {
    statement_id: Uuid,
    /// The version that was read back.
    expected_version: i32,
    /// witness or interpreter
    role: String,
}
async fn start(ctx: Ctx, Body(b): Body<Start>) -> Result<Json<Value>> {
    let session = ctx.session_id.ok_or_else(|| AppError::forbidden("API keys cannot do this."))?;
    if b.role != "witness" && b.role != "interpreter" {
        return Err(AppError::invalid("role must be witness or interpreter."));
    }
    let mut tx = ctx.tx().await?;
    let department = for_signing(&mut tx, &ctx, b.statement_id, b.expected_version, &b.role).await?;
    let h = handover::start(&mut tx, session, department, b.statement_id, b.expected_version, &b.role).await?;
    tx.commit().await?;
    Ok(Json(h.value(&ctx.state, ctx.user_id()).await?))
}

#[derive(Deserialize, JsonSchema)]
struct End {
    password: Option<String>,
    step_up: Option<StepUp>,
}
async fn end(ctx: Ctx, Body(b): Body<End>) -> Result<StatusCode> {
    let proof = match (&b.step_up, b.password) {
        (Some(s), _) => Proof::StepUp(s),
        (None, Some(p)) => Proof::Password(p),
        (None, None) => return Err(AppError::invalid("Enter the officer's password or a fresh code.")),
    };
    handover::end(&ctx, proof).await.map_err(|mut e| {
        if e.code == "locked_out" {
            e.code = "rate_limited";
        }
        e
    })?;
    Ok(StatusCode::NO_CONTENT)
}
