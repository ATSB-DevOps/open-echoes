//! Installation settings for AI, webhooks and sign-in, and the list of hosts the server may talk to.

use super::items::present;
use super::org::department_names;
use crate::api::{Api, doc};
use crate::auth::{self, StepUp, require_step_up};
use crate::authz::Role;
use crate::broker::openai;
use crate::config::MailTransport;
use crate::crypto::place;
use crate::ctx::Ctx;
use crate::error::{AppError, Result};
use crate::settings::{AiSettings, StoredAi};
use crate::util::{Body, Q};
use crate::{broker, mail, webhooks};
use axum::Json;
use axum::http::header;
use axum::response::IntoResponse;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The OpenAPI document, set once when the routes are built.
pub static OPENAPI: OnceLock<String> = OnceLock::new();

pub fn routes(api: &mut Api) {
    const T: &str = "Settings";
    api.get("/openapi.json", openapi, doc(T, "This document").public().ok("any"));
    api.get("/settings/ai", get_ai, doc(T, "AI and webhook settings. The key itself is never shown.").ok("AiSettings"));
    api.patch("/settings/ai", patch_ai, doc(T, "Change AI and webhook settings").body::<PatchAi>().ok("AiSettings")
        .note("step_up is needed with endpoints or gemini_api_key. An empty gemini_api_key removes the stored key. webhook_hosts are \"host\" or \"host:port\" (443 when left out), always https. A host that leads to this server or its own network is refused when a webhook is sent."));
    api.post(
        "/settings/ai/test",
        test_ai,
        doc(T, "Try the AI key, without customer data").query::<TestAi>().ok("{ok: bool, latency_ms: int, message: string}"),
    );
    api.get("/settings/sign-in", get_sign_in, doc(T, "Sign-in rules").ok("SignInSettings"));
    api.patch("/settings/sign-in", patch_sign_in, doc(T, "Change the sign-in rules").body::<PatchSignIn>().ok("SignInSettings"));
    api.get("/settings/egress", egress, doc(T, "Every outside host this server may talk to").ok("Egress"));
}

async fn openapi() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-cache")], OPENAPI.get().cloned().unwrap_or_default())
}

pub async fn save(conn: &mut PgConnection, key: &str, value: &Value, sealed: Option<Vec<u8>>) -> Result<()> {
    sqlx::query("INSERT INTO settings (key, value, sealed) VALUES ($1,$2,$3) ON CONFLICT (key) DO UPDATE SET value = $2, sealed = $3, updated_at = now()")
        .bind(key)
        .bind(value)
        .bind(sealed)
        .execute(conn)
        .await?;
    Ok(())
}

fn ai_value(s: &AiSettings) -> Value {
    let source = s.key.as_ref().map(|_| if s.key_from_environment { "environment" } else { "settings" });
    let last4: Option<String> = s.key.as_ref().filter(|k| k.len() >= 12).map(|k| k.chars().skip(k.chars().count() - 4).collect());
    json!({"configured": s.key.is_some(), "source": source, "last4": last4, "tier": s.tier, "tier_source": if s.tier_from_environment { "environment" } else { "settings" },
        "enabled": s.enabled, "webhooks_enabled": s.webhooks_enabled, "webhook_hosts": s.webhook_hosts})
}
async fn get_ai(ctx: Ctx) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Viewer)?;
    let mut tx = ctx.tx().await?;
    let mut v = ai_value(&AiSettings::load(&mut tx, &ctx.state).await?);
    if ctx.access.platform_role() == Some(Role::Admin) {
        v["endpoints"] = json!(openai::list(&mut tx).await?);
    }
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct PatchAi {
    endpoints: Option<Vec<openai::Endpoint>>,
    /// Null or empty removes the stored key.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<String>")]
    gemini_api_key: Option<Option<String>>,
    /// "paid" or "free"
    tier: Option<String>,
    enabled: Option<bool>,
    webhooks_enabled: Option<bool>,
    webhook_hosts: Option<Vec<String>>,
    step_up: Option<StepUp>,
}
async fn patch_ai(ctx: Ctx, Body(b): Body<PatchAi>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    if b.tier.as_deref().is_some_and(|t| t != "paid" && t != "free") {
        return Err(AppError::invalid("tier must be paid or free."));
    }
    let hosts = b.webhook_hosts.as_deref().map(|h| webhooks::clean_hosts(&ctx.state.cfg, h)).transpose()?;
    let key = b.gemini_api_key.as_ref().map(|k| k.as_deref().unwrap_or("").trim());
    if key.is_some_and(|k| !k.is_empty() && (k.len() < 20 || k.len() > 400 || !k.chars().all(|c| c.is_ascii_graphic()))) {
        return Err(AppError::invalid("That does not look like a Gemini API key."));
    }
    if key.is_some() || b.endpoints.is_some() {
        require_step_up(&ctx, b.step_up.as_ref()).await?;
    }
    let mut tx = ctx.tx().await?;
    let changed = b.endpoints.is_some();
    if let Some(endpoints) = b.endpoints {
        openai::save(&mut tx, &ctx.state, endpoints).await?;
    }
    let row: Option<(Option<Value>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT value, sealed FROM settings WHERE key = 'ai' FOR UPDATE").fetch_optional(&mut *tx).await?;
    let (value, mut sealed) = row.unwrap_or_default();
    let mut stored: StoredAi = value.map(serde_json::from_value).transpose()?.unwrap_or_default();
    stored.tier = b.tier.clone().or(stored.tier);
    stored.enabled = b.enabled.or(stored.enabled);
    stored.webhooks_enabled = b.webhooks_enabled.unwrap_or(stored.webhooks_enabled);
    if let Some(hosts) = hosts {
        stored.webhook_hosts = hosts;
    }
    match key {
        Some("") => sealed = None,
        Some(k) => sealed = Some(ctx.state.master.platform.seal_str(place("settings", "sealed", "ai", None), k)?),
        None => {}
    }
    save(&mut tx, "ai", &serde_json::to_value(&stored)?, sealed).await?;
    let endpoints = openai::list(&mut tx).await?;
    let public = changed.then(|| {
        endpoints
            .iter()
            .map(|e| {
                json!({
                    "name":e.name,"url":e.url,"model":e.model,"local":e.local,"confirmed":e.confirmed,"purposes":e.purposes
                })
            })
            .collect::<Vec<_>>()
    });
    tx.audit(
        None,
        "settings.ai",
        ("settings", "ai"),
        json!({"endpoints":public,"endpoints_changed":changed,"key_changed": key.is_some(), "key_removed": key == Some(""), "tier": b.tier, "enabled": b.enabled,
        "webhooks_enabled": b.webhooks_enabled, "webhook_hosts": stored.webhook_hosts}),
    );
    let mut v = ai_value(&AiSettings::load(&mut tx, &ctx.state).await?);
    v["endpoints"] = json!(endpoints);
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct TestAi {
    endpoint: Option<String>,
}
async fn test_ai(ctx: Ctx, Q(q): Q<TestAi>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    ctx.state.limits.take("ai-test", 10.0, 5.0)?;
    let mut tx = ctx.tx().await?;
    let settings = AiSettings::load(&mut tx, &ctx.state).await?;
    if let Some(name) = q.endpoint {
        let endpoint = openai::list(&mut tx).await?.into_iter().find(|e| e.name == name).ok_or_else(AppError::not_found)?;
        drop(tx);
        let (ok, latency, message) = openai::test(&ctx.state, &endpoint, ctx.user_id()).await?;
        let mut tx = ctx.tx().await?;
        tx.audit(None, "settings.ai_tested", ("settings", "ai"), json!({"endpoint":name,"ok":ok}));
        tx.commit().await?;
        return Ok(Json(json!({"ok":ok,"latency_ms":latency,"message":message})));
    }
    drop(tx);
    let key = settings.key.ok_or_else(|| AppError::conflict("no_key", "No AI key is set."))?;
    let (ok, latency, message) = broker::test_key(&ctx.state, key, ctx.user_id()).await?;
    let mut tx = ctx.tx().await?;
    tx.audit(None, "settings.ai_tested", ("settings", "ai"), json!({"ok": ok}));
    tx.commit().await?;
    Ok(Json(json!({"ok": ok, "latency_ms": latency, "message": message})))
}

async fn sign_in_value(conn: &mut PgConnection, ctx: &Ctx) -> Result<Value> {
    let rules = auth::rules(conn, &ctx.state).await?;
    let (admins, with_totp): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE u.mfa_method = 'totp' AND u.totp_sealed IS NOT NULL) FROM users u
         WHERE NOT u.disabled AND EXISTS (SELECT 1 FROM grants g WHERE g.user_id = u.id AND g.scope = 'platform' AND g.role = 'admin')",
    )
    .fetch_one(conn)
    .await?;
    Ok(
        json!({"local_login": if rules.local_all { "all" } else { "marked_only" }, "require_totp_for_platform_admins": rules.totp_for_platform_admins,
        "platform_admins": admins, "platform_admins_with_totp": with_totp}),
    )
}
async fn get_sign_in(ctx: Ctx) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Viewer)?;
    let mut tx = ctx.tx().await?;
    Ok(Json(sign_in_value(&mut tx, &ctx).await?))
}
#[derive(Deserialize, JsonSchema)]
struct PatchSignIn {
    /// "all" or "marked_only"
    local_login: Option<String>,
    require_totp_for_platform_admins: Option<bool>,
}
async fn patch_sign_in(ctx: Ctx, Body(b): Body<PatchSignIn>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    if b.local_login.as_deref().is_some_and(|v| v != "all" && v != "marked_only") {
        return Err(AppError::invalid("local_login must be all or marked_only."));
    }
    let mut tx = ctx.tx().await?;
    let me = auth::user(&mut tx, ctx.user_id()).await?;
    // A rule must not lock out the person who sets it.
    if b.local_login.as_deref() == Some("marked_only") && !ctx.sso && !me.local_allowed {
        return Err(AppError::conflict("would_lock_out", "Mark your own account for local sign-in first, or you could not sign in again."));
    }
    if b.require_totp_for_platform_admins == Some(true) && me.totp_sealed.is_none() {
        return Err(AppError::conflict("would_lock_out", "Set up an authenticator app for your own account first."));
    }
    let value: Option<Option<Value>> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'sign_in' FOR UPDATE").fetch_optional(&mut *tx).await?;
    let mut value = value.flatten().unwrap_or_else(|| json!({}));
    if let Some(v) = &b.local_login {
        value["local_login"] = json!(v);
    }
    if let Some(v) = b.require_totp_for_platform_admins {
        value["require_totp_for_platform_admins"] = json!(v);
    }
    save(&mut tx, "sign_in", &value, None).await?;
    tx.audit(None, "settings.sign_in", ("settings", "sign_in"), value);
    let v = sign_in_value(&mut tx, &ctx).await?;
    tx.commit().await?;
    Ok(Json(v))
}

async fn egress(ctx: Ctx) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Viewer)?;
    let mut tx = ctx.tx().await?;
    let ai = AiSettings::load(&mut tx, &ctx.state).await?;
    let departments = department_names(&mut tx).await?;
    let mut using_ai: Vec<&str> = departments.values().filter(|(_, s)| s.ai_enabled).map(|(n, _)| n.as_str()).collect();
    using_ai.sort();
    let mut items = vec![
        json!({"kind": "ai", "host": ctx.state.cfg.provider_host(), "enabled": ai.enabled && ai.key.is_some(), "departments": using_ai}),
    ];
    for e in openai::list(&mut tx).await? {
        items.push(json!({"kind":"ai","host":e.url,"enabled":ai.enabled&&!e.purposes.is_empty(),"departments":using_ai}));
    }
    let host = match mail::configured(&mut tx, &ctx.state).await?.map(|m| m.transport) {
        Some(MailTransport::Postmark { base, .. }) => reqwest::Url::parse(&base).ok().and_then(|u| u.host_str().map(str::to_owned)),
        Some(MailTransport::Smtp { host, .. }) => Some(host),
        None => None,
    };
    if let Some(host) = host {
        items.push(json!({"kind": "mail", "host": host, "enabled": true, "departments": []}));
    }
    for host in &ai.webhook_hosts {
        items.push(json!({"kind": "webhook", "host": host, "enabled": ai.webhooks_enabled, "departments": []}));
    }
    let mut imports: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (name, s) in departments.values() {
        for host in &s.url_import_hosts {
            imports.entry(host).or_default().push(name);
        }
    }
    items.extend(imports.into_iter().map(|(host, mut names)| {
        names.sort();
        json!({"kind": "web_import", "host": host, "enabled": true, "departments": names})
    }));
    if let Some(oidc) = &ctx.state.cfg.oidc
        && let Some(host) =
            reqwest::Url::parse(oidc.backchannel.as_deref().unwrap_or(&oidc.issuer)).ok().and_then(|u| u.host_str().map(str::to_owned))
    {
        items.push(json!({"kind": "sign_in", "host": host, "enabled": true, "departments": []}));
    }
    Ok(Json(json!({"items": items})))
}
