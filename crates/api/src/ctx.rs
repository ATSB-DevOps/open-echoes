//! Who is calling. Built once per request from the session cookie or an API key.

use crate::authz::Access;
use crate::config::parse_net;
use crate::crypto::token_hash;
use crate::db::{Scope, Tx};
use crate::error::{AppError, Result};
use crate::handover::{self, Handover};
use crate::state::AppState;
use axum::extract::{ConnectInfo, FromRequestParts, OriginalUri};
use axum::http::request::Parts;
use axum::http::{HeaderMap, header};
use serde_json::json;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use time::OffsetDateTime;
use uuid::Uuid;

pub const COOKIE: &str = "echoes_session";
pub const KEY_PREFIX: &str = "ech_";

/// Set by the request layer.
#[derive(Clone)]
pub struct RequestId(pub String);
#[derive(Clone, Copy)]
pub struct ClientIp(pub IpAddr);
/// Set per route: the API key scope that opens it. Routes without one refuse API keys.
#[derive(Clone, Copy)]
pub struct KeyScope(pub Option<&'static str>);

pub struct Ctx {
    pub state: AppState,
    pub access: Access,
    pub session_id: Option<Uuid>,
    pub sso: bool,
    /// Platform rights are withheld because this person must first set up an authenticator app.
    pub totp_required: bool,
    pub key_id: Option<Uuid>,
    key_scopes: Vec<String>,
    pub request_id: String,
    pub ip: IpAddr,
    /// The device is in the hands of a witness or an interpreter. Only what that allows gets this far.
    pub handover: Option<Handover>,
}

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")
}

/// The page asked by itself, without anybody there: such a request does not count as use.
fn in_background(headers: &HeaderMap) -> bool {
    headers.get("x-echoes-background").is_some_and(|v| v == "1")
}

pub fn peer_ip(extensions: &axum::http::Extensions) -> Option<IpAddr> {
    extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip())
}

#[derive(sqlx::FromRow)]
struct KeyRow {
    id: Uuid,
    user_id: Uuid,
    scopes: Vec<String>,
    allowed_cidrs: Vec<String>,
}

impl FromRequestParts<AppState> for Ctx {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self> {
        let request_id = parts.extensions.get::<RequestId>().map(|r| r.0.clone()).unwrap_or_default();
        let ip = parts.extensions.get::<ClientIp>().map(|c| c.0).unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        if let Some(token) = bearer(&parts.headers) {
            let scope = parts.extensions.get::<KeyScope>().and_then(|k| k.0);
            let route = parts.extensions.get::<axum::extract::MatchedPath>().map(|m| m.as_str().to_owned()).unwrap_or_default();
            return Self::from_key(state, token, scope, ip, request_id, format!("{} {route}", parts.method)).await;
        }
        let token = cookie(&parts.headers, COOKIE).ok_or_else(AppError::unauthenticated)?;
        let row: Option<(Uuid, Uuid, bool, OffsetDateTime, Option<String>, bool)> = sqlx::query_as(
            "SELECT s.id, s.user_id, s.sso, s.last_seen_at, s.second_step, s.handover_at IS NOT NULL FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > now()
               AND s.last_seen_at > now() - interval '30 minutes' AND NOT u.disabled AND u.kind = 'person'",
        )
        .bind(token_hash(token))
        .fetch_optional(&state.db)
        .await?;
        let (session_id, user_id, sso, last_seen, second_step, handed) = row.ok_or_else(AppError::unauthenticated)?;
        let handover = if handed { handover::of_session(state, session_id).await? } else { None };
        // Checked here and not in the handlers, so that no route can be forgotten. Without the whole path nothing is allowed.
        if handed {
            let path = parts.extensions.get::<OriginalUri>().map_or("", |u| u.0.path());
            if !handover.as_ref().is_some_and(|h| h.allows(&parts.method, path)) {
                return Err(handover::refused());
            }
        }
        let mut conn = state.db.acquire().await?;
        if !handed && !in_background(&parts.headers) && crate::util::now() - last_seen > time::Duration::seconds(30) {
            sqlx::query("UPDATE sessions SET last_seen_at = now() WHERE id = $1").bind(session_id).execute(&mut *conn).await?;
        }
        let mut access = Access::load(&mut conn, user_id, false).await?;
        let must = crate::auth::needs_totp(&mut conn, state, &access, second_step.as_deref()).await?;
        let totp_required = must && access.suspend_platform();
        Ok(Self {
            state: state.clone(),
            access,
            session_id: Some(session_id),
            sso,
            totp_required,
            key_id: None,
            key_scopes: vec![],
            request_id,
            ip,
            handover,
        })
    }
}

impl Ctx {
    async fn from_key(
        state: &AppState,
        token: &str,
        scope: Option<&'static str>,
        ip: IpAddr,
        request_id: String,
        route: String,
    ) -> Result<Self> {
        if !token.starts_with(KEY_PREFIX) {
            return Err(AppError::unauthenticated());
        }
        let row: Option<KeyRow> = sqlx::query_as(
            "SELECT k.id, k.user_id, k.scopes, k.allowed_cidrs FROM service_keys k JOIN users u ON u.id = k.user_id
             WHERE k.key_hash = $1 AND k.revoked_at IS NULL AND k.expires_at > now() AND NOT u.disabled AND u.kind = 'service'",
        )
        .bind(token_hash(token))
        .fetch_optional(&state.db)
        .await?;
        let Some(key) = row else {
            state.limits.take_for("badkey", ip, 20.0, 20.0)?;
            return Err(AppError::unauthenticated());
        };
        if !key.allowed_cidrs.is_empty() && !key.allowed_cidrs.iter().filter_map(|c| parse_net(c).ok()).any(|n| n.contains(&ip)) {
            return Err(AppError::denied("key_address", "This key cannot be used from this address."));
        }
        state.limits.take(&format!("key:{}", key.id), 300.0, 60.0)?;
        let allowed = scope.is_some_and(|s| key.scopes.iter().any(|k| k == s));
        let mut conn = state.db.acquire().await?;
        let access = Access::load(&mut conn, key.user_id, true).await?;
        sqlx::query("UPDATE service_keys SET last_used_at = now() WHERE id = $1").bind(key.id).execute(&mut *conn).await?;
        drop(conn);
        let ctx = Self {
            state: state.clone(),
            access,
            session_id: None,
            sso: false,
            totp_required: false,
            key_id: Some(key.id),
            key_scopes: key.scopes,
            request_id,
            ip,
            handover: None,
        };
        let mut tx = ctx.tx().await?;
        let action = if allowed { "api.call" } else { "api.refused" };
        tx.audit(None, action, ("service_account", key.user_id), json!({"route": route}));
        tx.commit().await?;
        if !allowed {
            return Err(AppError::denied("key_scope", "This key does not have the scope for this request."));
        }
        Ok(ctx)
    }

    pub fn user_id(&self) -> Uuid {
        self.access.user_id
    }
    /// True for people; a key needs this scope on top of the one that opened the route.
    pub fn key_has(&self, scope: &str) -> bool {
        self.key_id.is_none() || self.key_scopes.iter().any(|s| s == scope)
    }
    pub fn actor(&self) -> String {
        format!("{}:{}", if self.access.service { "service" } else { "user" }, self.access.user_id)
    }
    /// A transaction limited to the caller's departments, plus platform rows for platform roles.
    pub async fn tx(&self) -> Result<Tx> {
        let ids = self.access.department_ids();
        let scope = if self.access.platform_role().is_some() { Scope::WithPlatform(ids) } else { Scope::Departments(ids) };
        self.tx_scope(scope).await
    }
    pub async fn tx_scope(&self, scope: Scope) -> Result<Tx> {
        Ok(Tx::begin(&self.state, scope, self.actor()).await?.with_request(&self.request_id, self.key_id, self.access.break_glass_only()))
    }
}
