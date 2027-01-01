//! The request layer around every route: ids, CSRF, headers, timing and error bodies. Also serves the web build.

use crate::ctx::{ClientIp, RequestId, bearer, peer_ip};
use crate::error::{AppError, ErrorInfo};
use crate::forwarded::client_ip;
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::time::Instant;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use uuid::Uuid;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' blob:; \
media-src 'self' blob:; connect-src 'self'; worker-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'self'; \
frame-ancestors 'none'";

/// Sent by the identity provider, which has neither a cookie nor our header. The signed token is all that counts there.
const LOGOUT: &str = "/api/v1/auth/oidc/backchannel-logout";

/// A browser cannot send X-Echoes across origins without a preflight, which we never answer.
fn check_csrf(state: &AppState, req: &Request) -> Result<(), AppError> {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS)
        || bearer(req.headers()).is_some()
        || req.uri().path() == LOGOUT
    {
        return Ok(());
    }
    let refused = || AppError::denied("csrf", "This request did not come from the Echoes web app.");
    if req.headers().get("x-echoes").is_none_or(|v| v != "1") {
        return Err(refused());
    }
    if let Some(origin) = req.headers().get(header::ORIGIN) {
        let origin = origin.to_str().map_err(|_| refused())?;
        let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok());
        let same_host = origin.split_once("://").is_some_and(|(_, o)| Some(o) == host);
        if origin != state.cfg.public_url && !same_host {
            return Err(refused());
        }
    }
    Ok(())
}

pub async fn layer(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let started = Instant::now();
    let id = Uuid::new_v4().to_string();
    let ip = client_ip(&state, peer_ip(req.extensions()), req.headers());
    req.extensions_mut().insert(RequestId(id.clone()));
    req.extensions_mut().insert(ClientIp(ip));
    // A client can make up any method; each one would become a line of the metrics for good.
    let method = match req.method().as_str() {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "OPTIONS" => "OPTIONS",
        _ => "other",
    };
    let is_api = req.uri().path().starts_with("/api/");
    let route = req.extensions().get::<MatchedPath>().map(|m| m.as_str().to_owned());
    let route = route.unwrap_or_else(|| if is_api { "unknown".into() } else { "static".into() });

    let mut response = match check_csrf(&state, &req) {
        Err(e) if is_api => e.into_response(),
        _ => next.run(req).await,
    };
    let status = response.status();
    if let Some(info) = response.extensions_mut().remove::<ErrorInfo>() {
        if let Some(cause) = &info.cause {
            // Database and file errors name tables, columns and paths, never sealed values.
            tracing::error!(request_id = %id, %method, route, code = info.code, cause, "request failed");
            let ids = json!({"request_id": id, "route": route});
            state.system_event("error", "api", "request_failed", ids, format!("A request failed with {}.", info.code));
        }
        let mut body = info.body();
        body["error"]["request_id"] = json!(id);
        response.headers_mut().remove(header::CONTENT_LENGTH);
        *response.body_mut() = Body::from(body.to_string());
    }
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&id) {
        headers.insert("x-request-id", value);
    }
    // The page of the checkers has a stricter one of its own.
    headers.entry("content-security-policy").or_insert(HeaderValue::from_static(CSP));
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("permissions-policy", "microphone=(self), camera=(), geolocation=()"),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
        ("x-robots-tag", "noindex, nofollow, noarchive"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if is_api {
        headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("private, no-store"));
    }
    let took = started.elapsed();
    state.metrics.request(method, &route, status.as_u16(), took);
    if is_api {
        tracing::info!(request_id = %id, %method, route, status = status.as_u16(), ms = took.as_millis() as u64, "request");
    }
    response
}

/// Unknown API paths answer JSON; everything else is the web app.
pub async fn fallback(State(state): State<AppState>, req: Request) -> Response {
    let path = req.uri().path().to_owned();
    if path == "/api" || path.starts_with("/api/") {
        return AppError::not_found().into_response();
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return method_not_allowed().await.into_response();
    }
    if path == "/robots.txt" {
        return "User-agent: *\nDisallow: /\n".into_response();
    }
    let Some(root) = &state.cfg.web_dir else {
        return AppError::not_found().into_response();
    };
    let clean = path.trim_start_matches('/');
    let safe = !clean.is_empty() && clean.split('/').all(|s| !s.is_empty() && !s.starts_with('.') && !s.contains(['\\', '%', '\0']));
    let found = safe.then(|| root.join(clean)).filter(|p| p.is_file());
    let is_asset = clean.starts_with("assets/");
    if is_asset && found.is_none() {
        return AppError::not_found().into_response();
    }
    let file = found.unwrap_or_else(|| root.join("index.html"));
    let mut response = match ServeFile::new(file).oneshot(req).await {
        Ok(r) => r.into_response(),
        Err(never) => match never {},
    };
    let cache = if is_asset { "public, max-age=31536000, immutable" } else { "no-cache" };
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}

pub async fn method_not_allowed() -> AppError {
    AppError::new(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "Method not allowed.")
}
