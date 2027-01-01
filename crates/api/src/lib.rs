//! The Echoes API. One process serves the public API and web build, the internal worker API, and the
//! background work around the job queue.

pub mod api;
pub mod audit;
pub mod auth;
pub mod authz;
pub mod background;
pub mod blob;
pub mod broker;
pub mod config;
pub mod content;
pub mod crypto;
pub mod ctx;
pub mod custody;
pub mod db;
pub mod error;
pub mod evidence;
pub mod forwarded;
pub mod handover;
pub mod internal;
pub mod jobs;
pub mod keys;
pub mod limits;
pub mod mail;
pub mod mail_trust;
pub mod master_key;
pub mod measures;
pub mod metrics;
pub mod netguard;
pub mod offers;
pub mod operator;
pub mod record;
pub mod records;
pub mod reports;
pub mod routes;
pub mod settings;
pub mod shape;
pub mod state;
pub mod util;
pub mod verifiers;
pub mod web;
pub mod webhooks;
pub mod zipstream;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use state::AppState;

/// The public port: API, web build and the two health checks.
pub fn build_app(state: AppState) -> Router {
    let (router, _) = routes::all();
    Router::new()
        .nest(api::PREFIX, router)
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(ready))
        .merge(verifiers::router())
        .fallback(web::fallback)
        .method_not_allowed_fallback(web::method_not_allowed)
        .layer(axum::middleware::from_fn_with_state(state.clone(), web::layer))
        .with_state(state)
}

/// Says only whether, never why.
async fn ready(State(state): State<AppState>) -> (StatusCode, &'static str) {
    let database = tokio::time::timeout(std::time::Duration::from_secs(3), sqlx::query("SELECT 1").execute(&state.db));
    let (database, storage, pii) = tokio::join!(database, metrics::storage_ready(&state), broker::masks::health(&state));
    if matches!(database, Ok(Ok(_))) && storage {
        (StatusCode::OK, if pii.is_some() { "ready, text protection available" } else { "ready, text protection unavailable" })
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "not ready")
    }
}
