//! HTTP handlers, grouped by subject. Each group registers its own routes.

pub mod batches;
pub mod custody;
pub mod docs;
pub mod exports;
pub mod files;
pub mod glossary;
pub mod handover;
pub mod hooks;
pub mod items;
pub mod lifecycle;
pub mod mail_settings;
pub mod org;
pub mod oversight;
pub mod people;
pub mod pictures;
pub mod platform;
pub mod renditions;
pub mod rules;
pub mod send_back;
pub mod service;
pub mod session;
pub mod signing;
pub mod speaker_check;
pub mod sso;
pub mod statements;
pub mod transcript;
pub mod uploads;

use crate::api::Api;
use crate::crypto::sha256_hex;
use crate::ctx::Ctx;
use crate::error::{AppError, Result};
use axum::Router;
use axum::http::HeaderMap;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

/// Every public route with its OpenAPI document.
pub fn all() -> (Router<crate::state::AppState>, Value) {
    let mut api = Api::default();
    session::routes(&mut api);
    sso::routes(&mut api);
    handover::routes(&mut api);
    people::routes(&mut api);
    rules::routes(&mut api);
    custody::routes(&mut api);
    org::routes(&mut api);
    platform::routes(&mut api);
    mail_settings::routes(&mut api);
    items::routes(&mut api);
    lifecycle::routes(&mut api);
    uploads::routes(&mut api);
    batches::routes(&mut api);
    transcript::routes(&mut api);
    pictures::routes(&mut api);
    crate::broker::masks::routes(&mut api);
    renditions::routes(&mut api);
    statements::routes(&mut api);
    send_back::routes(&mut api);
    speaker_check::routes(&mut api);
    signing::routes(&mut api);
    exports::routes(&mut api);
    glossary::routes(&mut api);
    oversight::routes(&mut api);
    service::routes(&mut api);
    hooks::routes(&mut api);
    docs::routes(&mut api);
    crate::reports::routes(&mut api);
    crate::measures::routes(&mut api);
    let (router, document) = api.finish();
    platform::OPENAPI.get_or_init(|| document.to_string());
    (router, document)
}

/// An Idempotency-Key and what was asked with it.
pub struct Once {
    key: String,
    route: &'static str,
    hash: String,
}
impl Once {
    pub fn new(headers: &HeaderMap, route: &'static str, request: &impl serde::Serialize) -> Result<Option<Self>> {
        let Some(key) = headers.get("idempotency-key") else {
            return Ok(None);
        };
        let key = key
            .to_str()
            .ok()
            .filter(|k| !k.is_empty() && k.len() <= 200)
            .ok_or_else(|| AppError::invalid("The Idempotency-Key is not valid."))?;
        Ok(Some(Self { key: key.to_owned(), route, hash: sha256_hex(&serde_json::to_vec(request)?) }))
    }
}
/// The object made by an earlier request with the same key.
pub async fn replayed(conn: &mut PgConnection, ctx: &Ctx, once: &Option<Once>) -> Result<Option<Uuid>> {
    let Some(once) = once else { return Ok(None) };
    let row: Option<(String, Uuid)> = sqlx::query_as(
        "SELECT request_hash, object_id FROM idempotency_keys WHERE user_id = $1 AND route = $2 AND key = $3 AND created_at > now() - interval '24 hours'",
    )
    .bind(ctx.user_id())
    .bind(once.route)
    .bind(&once.key)
    .fetch_optional(conn)
    .await?;
    match row {
        Some((hash, id)) if hash == once.hash => Ok(Some(id)),
        Some(_) => Err(AppError::conflict("idempotency_conflict", "This Idempotency-Key was used for a different request.")),
        None => Ok(None),
    }
}
/// Remembers the object. A second request that ran at the same moment fails here and changes nothing.
pub async fn remember(conn: &mut PgConnection, ctx: &Ctx, once: &Option<Once>, object: Uuid) -> Result<()> {
    let Some(once) = once else { return Ok(()) };
    let done = sqlx::query(
        "INSERT INTO idempotency_keys AS i (user_id, route, key, request_hash, object_id) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (user_id, route, key) DO UPDATE SET request_hash = $4, object_id = $5, created_at = now()
         WHERE i.created_at <= now() - interval '24 hours'",
    )
    .bind(ctx.user_id())
    .bind(once.route)
    .bind(&once.key)
    .bind(&once.hash)
    .bind(object)
    .execute(conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::conflict("idempotency_conflict", "The same request is already being handled. Try again in a moment."));
    }
    Ok(())
}

/// A free-text reason that goes into the audit log.
pub fn reason(text: &str, min: usize) -> Result<String> {
    let text = text.trim();
    let n = text.chars().count();
    if n < min || n > 1000 {
        return Err(AppError::invalid(format!("Give a reason of {min} to 1000 characters.")));
    }
    Ok(text.to_owned())
}
