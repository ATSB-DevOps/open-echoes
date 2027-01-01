//! Service accounts and their API keys, for other systems.

use super::items::present;
use super::people::grants_of;
use crate::api::{Api, doc};
use crate::auth::{StepUp, require_step_up};
use crate::authz::Role;
use crate::config::parse_net;
use crate::crypto::{new_token, token_hash};
use crate::ctx::{Ctx, KEY_PREFIX};
use crate::db::{self, Tx};
use crate::error::{AppError, Result};
use crate::mail::{self, Mail};
use crate::util::{Body, Id, Ids, list, require_text, text, text_opt};
use axum::Json;
use axum::http::StatusCode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

pub const SCOPES: [&str; 7] =
    ["items:read", "items:write", "transcripts:read", "renditions:write", "exports:read", "reports:read", "audit:read"];

pub fn routes(api: &mut Api) {
    const T: &str = "Service accounts";
    api.get(
        "/service-accounts",
        all,
        doc(T, "Accounts of other systems, with their keys and access").ok("{items: [ServiceAccount], next: string?}").note(
            "Administrators of a department see the accounts that reach one of their departments, and those that have no access yet. They see the access to their own departments, and the keys only of accounts that reach nothing else.",
        ),
    );
    api.post(
        "/service-accounts",
        create,
        doc(T, "Add an account for another system")
            .body::<NewAccount>()
            .ok("ServiceAccount")
            .note("It can do nothing until it is given access with POST /grants and a key."),
    );
    api.patch("/service-accounts/{id}", patch, doc(T, "Block or unblock an account").body::<PatchAccount>().ok("ServiceAccount"));
    api.post(
        "/service-accounts/{id}/keys",
        add_key,
        doc(T, "Make a key, shown once").body::<NewKey>().ok("{id: uuid, key: string, expires_at: time}").note(
            "For an account with access to departments: only an administrator of all of them. Give the access first; giving it cancels keys made by anybody else.",
        ),
    );
    api.delete("/service-accounts/{id}/keys/{key_id}", revoke, doc(T, "Cancel a key"));
}

async fn values(tx: &mut Tx, only: Option<Uuid>) -> Result<Vec<Value>> {
    let accounts: Vec<(Uuid, String, String, bool, OffsetDateTime)> = sqlx::query_as(
        "SELECT id, display_name, description, disabled, created_at FROM users WHERE kind = 'service' AND ($1::uuid IS NULL OR id = $1) ORDER BY lower(display_name)",
    )
    .bind(only)
    .fetch_all(&mut **tx)
    .await?;
    let ids: Vec<Uuid> = accounts.iter().map(|a| a.0).collect();
    type KeyRow = (
        Uuid,
        Uuid,
        String,
        String,
        Vec<String>,
        Vec<String>,
        OffsetDateTime,
        OffsetDateTime,
        Option<OffsetDateTime>,
        Option<OffsetDateTime>,
    );
    let keys: Vec<KeyRow> = sqlx::query_as(
        "SELECT user_id, id, name, prefix, scopes, allowed_cidrs, created_at, expires_at, last_used_at, revoked_at FROM service_keys
         WHERE user_id = ANY($1) ORDER BY created_at DESC",
    )
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;
    let grants = grants_of(tx, &ids).await?;
    Ok(accounts
        .into_iter()
        .map(|(id, name, description, disabled, at)| {
            let keys: Vec<Value> = keys
                .iter()
                .filter(|k| k.0 == id)
                .map(|k| {
                    json!({"id": k.1, "name": k.2, "prefix": k.3, "scopes": k.4, "allowed_cidrs": k.5, "created_at": text(k.6), "expires_at": text(k.7),
                        "last_used_at": text_opt(k.8), "revoked_at": text_opt(k.9)})
                })
                .collect();
            let grants: Vec<&Value> = grants.iter().filter(|g| g.0 == id).map(|g| &g.1).collect();
            json!({"id": id, "name": name, "description": description, "disabled": disabled, "created_at": text(at), "keys": keys, "grants": grants})
        })
        .collect())
}
async fn value(tx: &mut Tx, id: Uuid) -> Result<Json<Value>> {
    values(tx, Some(id)).await?.pop().map(Json).ok_or_else(AppError::not_found)
}

async fn all(ctx: Ctx) -> Result<Json<Value>> {
    let own: Vec<String> = ctx.access.departments_with(Role::Admin).iter().map(Uuid::to_string).collect();
    let platform = ctx.access.platform_role().is_some();
    if !platform && own.is_empty() {
        return Err(AppError::forbidden("Only administrators can see this."));
    }
    let mut tx = ctx.tx().await?;
    let mut accounts = values(&mut tx, None).await?;
    if !platform {
        let mine: Vec<String> = sqlx::query_scalar(
            "SELECT id::text FROM grants g WHERE department_id::text = ANY($1) AND EXISTS (SELECT 1 FROM users u WHERE u.id = g.user_id AND u.kind = 'service')",
        )
        .bind(&own)
        .fetch_all(&mut *tx)
        .await?;
        // An account that only other departments use is their business.
        accounts.retain(|a| {
            a["grants"].as_array().is_none_or(|g| g.is_empty() || g.iter().any(|g| mine.iter().any(|m| g["id"] == m.as_str())))
        });
        for a in &mut accounts {
            let Some(grants) = a["grants"].as_array_mut() else { continue };
            let before = grants.len();
            grants.retain(|g| mine.iter().any(|m| g["id"] == m.as_str()));
            if grants.is_empty() || grants.len() < before {
                a["keys"] = json!([]);
            }
        }
    }
    Ok(Json(list(accounts)))
}

/// Departments that the account can reach.
async fn reaches(tx: &mut Tx, account: Uuid) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT department_id FROM grants WHERE user_id = $1 AND department_id IS NOT NULL")
        .bind(account)
        .fetch_all(&mut *db::whole_access(tx).await?)
        .await?)
}

#[derive(Deserialize, JsonSchema)]
struct NewAccount {
    name: String,
    #[serde(default)]
    description: String,
}
async fn create(ctx: Ctx, Body(b): Body<NewAccount>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let name = require_text(&b.name, "The name", 120)?;
    let description: String = b.description.trim().chars().take(500).collect();
    let id = Uuid::new_v4();
    let mut tx = ctx.tx().await?;
    // Not an address: nobody can sign in or receive mail with it.
    sqlx::query("INSERT INTO users (id, kind, email, display_name, description) VALUES ($1,'service',$2,$3,$4)")
        .bind(id)
        .bind(format!("service:{id}"))
        .bind(name)
        .bind(description)
        .execute(&mut *tx)
        .await?;
    tx.audit(None, "service_account.created", ("service_account", id), json!({}));
    let v = value(&mut tx, id).await?;
    tx.commit().await?;
    Ok(v)
}

#[derive(Deserialize, JsonSchema)]
struct PatchAccount {
    disabled: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<String>")]
    description: Option<Option<String>>,
}
async fn patch(ctx: Ctx, Id(id): Id, Body(b): Body<PatchAccount>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let mut tx = ctx.tx().await?;
    let description: Option<String> = b.description.map(|d| d.unwrap_or_default().trim().chars().take(500).collect());
    sqlx::query(
        "UPDATE users SET disabled = coalesce($2, disabled), description = coalesce($3, description) WHERE id = $1 AND kind = 'service'",
    )
    .bind(id)
    .bind(b.disabled)
    .bind(description)
    .execute(&mut *tx)
    .await?;
    let v = value(&mut tx, id).await?;
    tx.audit(None, "service_account.changed", ("service_account", id), json!({"disabled": b.disabled}));
    tx.commit().await?;
    Ok(v)
}

#[derive(Deserialize, JsonSchema)]
struct NewKey {
    name: String,
    /// 1 to 365
    expires_days: i32,
    scopes: Vec<String>,
    /// Addresses or networks the key may be used from. Empty means any.
    #[serde(default)]
    allowed_cidrs: Vec<String>,
    step_up: Option<StepUp>,
}
/// A key does all that its account may do, so only someone who gives that access may make one.
async fn may_make_key(tx: &mut Tx, ctx: &Ctx, account: Uuid) -> Result<()> {
    let departments = reaches(tx, account).await?;
    if departments.is_empty() {
        return ctx.access.require_platform(Role::Admin);
    }
    if departments.iter().all(|d| ctx.access.department_role(*d) == Some(Role::Admin)) {
        return Ok(());
    }
    Err(AppError::denied(
        "department_admin_only",
        "Only an administrator of every department that this account can reach can make a key for it.",
    ))
}
async fn add_key(ctx: Ctx, Id(id): Id, Body(b): Body<NewKey>) -> Result<Json<Value>> {
    if ctx.access.platform_role() != Some(Role::Admin) && ctx.access.departments_with(Role::Admin).is_empty() {
        return Err(AppError::forbidden("Only administrators can make keys."));
    }
    let name = require_text(&b.name, "The name", 120)?;
    if !(1..=365).contains(&b.expires_days) {
        return Err(AppError::invalid("A key lasts 1 to 365 days."));
    }
    let mut scopes = b.scopes;
    scopes.sort();
    scopes.dedup();
    if scopes.is_empty() || !scopes.iter().all(|s| SCOPES.contains(&s.as_str())) {
        return Err(AppError::invalid("Choose at least one known scope."));
    }
    let nets = b.allowed_cidrs.iter().filter(|c| !c.trim().is_empty()).map(|c| parse_net(c.trim()).map(|n| n.to_string()));
    let nets: Vec<String> =
        nets.collect::<anyhow::Result<_>>().map_err(|_| AppError::invalid("Addresses must look like 10.1.2.3 or 10.1.0.0/16."))?;
    let disabled: Option<bool> =
        sqlx::query_scalar("SELECT disabled FROM users WHERE id = $1 AND kind = 'service'").bind(id).fetch_optional(&ctx.state.db).await?;
    if disabled.ok_or_else(AppError::not_found)? {
        return Err(AppError::conflict("user_disabled", "This account is blocked."));
    }
    may_make_key(&mut ctx.tx().await?, &ctx, id).await?;
    require_step_up(&ctx, b.step_up.as_ref()).await?;
    let prefix: String = new_token().0.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
    let prefix = format!("{KEY_PREFIX}{prefix}");
    let key = format!("{prefix}{}", new_token().0);
    let mut tx = ctx.tx().await?;
    // Held against access being given at the same moment, which locks the same row.
    sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR NO KEY UPDATE").bind(id).execute(&mut *tx).await?;
    may_make_key(&mut tx, &ctx, id).await?;
    let key_id = Uuid::new_v4();
    let expires: OffsetDateTime = sqlx::query_scalar(
        "INSERT INTO service_keys (id, user_id, name, prefix, key_hash, scopes, allowed_cidrs, expires_at, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7, now() + make_interval(days => $8), $9) RETURNING expires_at",
    )
    .bind(key_id)
    .bind(id)
    .bind(name)
    .bind(&prefix)
    .bind(token_hash(&key))
    .bind(&scopes)
    .bind(&nets)
    .bind(b.expires_days)
    .bind(ctx.user_id())
    .fetch_one(&mut *tx)
    .await?;
    mail::notice(&mut tx, &ctx.state, ctx.user_id(), Mail::KeyCreated).await?;
    let detail = json!({"new_key_id": key_id, "scopes": scopes, "allowed_cidrs": nets, "expires_days": b.expires_days});
    for chain in reaches(&mut tx, id).await?.into_iter().map(Some).chain([None]) {
        tx.audit(chain, "api_key.created", ("service_account", id), detail.clone());
    }
    tx.commit().await?;
    Ok(Json(json!({"id": key_id, "key": key, "expires_at": text(expires)})))
}

async fn revoke(ctx: Ctx, Ids(id, key): Ids) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    // Taking away is open to an administrator of any department that the key reaches.
    let own = ctx.access.departments_with(Role::Admin);
    if ctx.access.platform_role() != Some(Role::Admin) && !reaches(&mut tx, id).await?.iter().any(|d| own.contains(d)) {
        return Err(AppError::forbidden("Only administrators can cancel keys."));
    }
    let done = sqlx::query("UPDATE service_keys SET revoked_at = coalesce(revoked_at, now()) WHERE id = $1 AND user_id = $2")
        .bind(key)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::not_found());
    }
    tx.audit(None, "api_key.revoked", ("service_account", id), json!({"revoked_key_id": key}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
