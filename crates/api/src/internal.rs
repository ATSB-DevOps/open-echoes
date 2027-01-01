//! The worker's side: claim jobs, fetch and store their files, ask for model calls, report results.
//! Served on its own port, which must never be reachable from outside. See CONTRACT sections 7 and 7.1.

use crate::blob::{self, Owner};
use crate::broker::places::{self, Place};
use crate::broker::{self, Caller, TranscribeMeta};
use crate::crypto::same_secret;
use crate::ctx::{bearer, peer_ip};
use crate::error::{AppError, ErrorInfo, Result};
use crate::jobs::{self, JobRow, worker_tx};
use crate::routes::files::{self, Show};
use crate::state::AppState;
use crate::util::Body;
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

const MB: usize = 1024 * 1024;

pub fn router(state: AppState) -> Router {
    let blobs = state.cfg.max_upload_bytes.saturating_add(16 * MB as u64) as usize;
    Router::new()
        .route("/internal/jobs/claim", post(claim))
        .route("/internal/job/heartbeat", post(heartbeat))
        .route("/internal/job/blobs/{id}", get(read_blob))
        .route("/internal/job/blobs", post(store_blob).layer(DefaultBodyLimit::max(blobs)))
        .route("/internal/job/transcribe", post(transcribe).layer(DefaultBodyLimit::max(40 * MB)))
        .route("/internal/job/generate", post(generate).layer(DefaultBodyLimit::max(20 * MB)))
        .route("/internal/job/result", post(result).layer(DefaultBodyLimit::max(64 * MB)))
        .route("/internal/job/fail", post(fail))
        .route("/metrics", get(metrics))
        .route("/healthz", get(|| async { "ok" }))
        .layer(axum::middleware::from_fn(private_only))
        .layer(axum::middleware::from_fn(finish_errors))
        .with_state(state)
}

/// The port belongs on the private network. If it is ever published by mistake, visitors from outside still get nothing.
async fn private_only(request: Request, next: Next) -> Response {
    if peer_ip(request.extensions()).is_some_and(crate::netguard::is_public) {
        return AppError::not_found().into_response();
    }
    next.run(request).await
}

/// Writes the body of an error, and its cause to the log.
async fn finish_errors(request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let mut response = next.run(request).await;
    if let Some(info) = response.extensions_mut().remove::<ErrorInfo>() {
        if let Some(cause) = &info.cause {
            tracing::error!(path, code = info.code, cause, "internal request failed");
        }
        response.headers_mut().remove(header::CONTENT_LENGTH);
        *response.body_mut() = info.body().to_string().into();
    }
    response
}

fn token(headers: &HeaderMap) -> Result<&str> {
    bearer(headers).ok_or_else(AppError::unauthenticated)
}

#[derive(Deserialize)]
struct Claim {
    worker_id: String,
    kinds: Vec<String>,
    /// It takes nothing more and will not be heard from again.
    #[serde(default)]
    stopping: bool,
    #[serde(default)]
    capabilities: Capabilities,
}
#[derive(Deserialize, Default)]
struct Capabilities {
    /// Whether the kernel can shut file tools into their own folder.
    landlock: Option<bool>,
}
async fn claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    extensions: axum::http::Extensions,
    Body(b): Body<Claim>,
) -> Result<Response> {
    if !same_secret(&state.cfg.worker_secret, token(&headers)?) {
        let from = peer_ip(&extensions).map(|ip| ip.to_string()).unwrap_or_default();
        state.system_event("warn", "worker", "bad_secret", json!({"from": from}), "A worker used the wrong secret.");
        return Err(AppError::unauthenticated());
    }
    let worker: String = b.worker_id.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.:".contains(*c)).take(80).collect();
    if worker.is_empty() {
        return Err(AppError::invalid("worker_id is missing."));
    }
    if b.stopping {
        jobs::goodbye(&state, &worker).await?;
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let kinds: Vec<String> = b.kinds.into_iter().filter(|k| jobs::KINDS.contains(&k.as_str())).collect();
    Ok(match jobs::claim(&state, &worker, &kinds, b.capabilities.landlock).await? {
        Some(job) => Json(job).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

#[derive(Deserialize)]
struct Beat {
    #[serde(default)]
    progress: f64,
    #[serde(default)]
    stage: String,
}
async fn heartbeat(State(state): State<AppState>, headers: HeaderMap, Body(b): Body<Beat>) -> Result<Json<Value>> {
    Ok(Json(json!({"cancelled": jobs::heartbeat(&state, token(&headers)?, b.progress, &b.stage).await?})))
}

async fn current(state: &AppState, headers: &HeaderMap) -> Result<JobRow> {
    let mut tx = worker_tx(state).await?;
    jobs::by_token(&mut tx, token(headers)?, false).await
}
fn caller(job: &JobRow, token: &str) -> Result<Caller> {
    match (job.department_id, job.item_id) {
        (Some(department), Some(item)) => {
            Ok(Caller { token_hash: crate::crypto::token_hash(token), department, item, job: job.id, requested_by: job.requested_by })
        }
        _ => Err(AppError::forbidden("This job may not use AI.")),
    }
}

/// Waits until the job may call Google. The body of the request is read only after this, so that waiting calls take no memory.
async fn place(state: &AppState, headers: &HeaderMap) -> Result<(Caller, Place, JobRow)> {
    let job = current(state, headers).await?;
    let caller = caller(&job, token(headers)?)?;
    let place = match if let Some(url) = job.endpoint.as_ref().and_then(|e| e["url"].as_str()) {
        state.endpoint_places(url).take().await
    } else {
        state.places.take().await
    } {
        Ok(place) => place,
        Err(seconds) => {
            jobs::wait_for_provider(state, job.id, seconds).await?;
            let mut err = places::busy(seconds);
            if job.endpoint.is_some() {
                err.message = "The AI server is busy. Echoes will try again.".into()
            }
            return Err(err);
        }
    };
    // It may have been cancelled meanwhile.
    current(state, headers).await?;
    Ok((caller, place, job))
}
/// Reads what the worker sends for a call. One that stops in the middle must not keep the place.
async fn within<T>(read: impl Future<Output = Result<T>>) -> Result<T> {
    let late = |_| AppError::bad("upload_interrupted", "The upload was interrupted.");
    tokio::time::timeout(std::time::Duration::from_secs(60), read).await.map_err(late)?
}

async fn read_blob(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Result<Response> {
    let mut tx = worker_tx(&state).await?;
    let job = jobs::by_token(&mut tx, token(&headers)?, false).await?;
    // The original of the job's item, or a file the job made itself.
    let own: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM blobs b WHERE b.id = $1 AND b.deleted_at IS NULL
           AND (b.job_id = $2 OR (b.item_id = $3 AND b.kind = 'original')))",
    )
    .bind(id)
    .bind(job.id)
    .bind(job.item_id)
    .fetch_one(&mut *tx)
    .await?;
    if !own {
        return Err(AppError::not_found());
    }
    let handle = blob::load(&mut tx, &state, id).await?;
    drop(tx);
    files::send(&state, &headers, &handle, Show::Download)
}

#[derive(Deserialize)]
struct NewBlob {
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mime: String,
}
const PLAYABLE: [&str; 8] = ["audio/mp4", "audio/mpeg", "audio/ogg", "audio/wav", "audio/webm", "audio/flac", "video/mp4", "video/webm"];

async fn store_blob(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<NewBlob>, request: Request) -> Result<Json<Value>> {
    let job = current(&state, &headers).await?;
    let fits = match q.kind.as_str() {
        "picture" => job.kind == "describe_pictures" && matches!(q.mime.as_str(), "image/png" | "image/jpeg"),
        "playback" => job.is_ingest(),
        "translated_file" => job.kind == "translate_file",
        "export" => matches!(job.kind.as_str(), "export" | "report"),
        _ => false,
    };
    if !fits {
        return Err(AppError::invalid("This job does not make files of that kind."));
    }
    let mime = if q.mime.is_empty() { "application/octet-stream".into() } else { q.mime };
    if mime.len() > 120 || !mime.chars().all(|c| c.is_ascii_alphanumeric() || "/.+-;= ".contains(c)) {
        return Err(AppError::invalid("The type is not valid."));
    }
    // A browser gets this file to play, so it must never be taken for a page.
    if q.kind == "playback" && !PLAYABLE.contains(&mime.as_str()) {
        return Err(AppError::invalid("That is not a type of sound or video."));
    }
    let mut writer = state.blobs.writer().await?;
    let mut body = request.into_body().into_data_stream();
    let limit = state.cfg.max_upload_bytes.saturating_add(16 * MB as u64);
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|_| AppError::bad("upload_interrupted", "The upload was interrupted."))?;
        if writer.size() + chunk.len() as u64 > limit {
            return Err(AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The file is too large."));
        }
        writer.write(&chunk).await?;
    }
    let blob = writer.finish().await?;
    let mut tx = worker_tx(&state).await?;
    // Locked, so that a job that was cancelled meanwhile does not get a file nobody would remove.
    let job = jobs::by_token(&mut tx, token(&headers)?, true).await?;
    let keyed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM items WHERE id = $1 AND wrapped_key IS NOT NULL)")
        .bind(job.item_id)
        .fetch_one(&mut *tx)
        .await?;
    // The certificate of a disposed item outlives the item's key.
    let owner = Owner { department: job.department_id, item: job.item_id.filter(|_| keyed), job: Some(job.id) };
    let name: String = q.name.chars().filter(|c| !c.is_control() && !"/\\".contains(*c)).take(120).collect();
    blob::insert(&mut tx, &state, owner, &blob, &q.kind, &name, &mime).await?;
    tx.commit().await?;
    let answer = json!({"id": blob.id, "sha256": blob.sha256, "size": blob.size});
    Ok(Json(answer))
}

async fn transcribe(State(state): State<AppState>, headers: HeaderMap, form: Multipart) -> Result<Json<Value>> {
    let (caller, place, job) = place(&state, &headers).await?;
    if job.kind == "describe_pictures" {
        return Err(AppError::invalid("This job cannot transcribe."));
    }
    let (meta, audio) = within(read_sound(form)).await?;
    Ok(Json(broker::transcribe(&state, &caller, place, meta, &audio).await?))
}
async fn read_sound(mut form: Multipart) -> Result<(TranscribeMeta, axum::body::Bytes)> {
    let broken = |_| AppError::invalid("The form is not valid.");
    let (mut meta, mut audio) = (None, None);
    while let Some(field) = form.next_field().await.map_err(broken)? {
        match field.name() {
            Some("meta") => {
                meta = Some(
                    serde_json::from_str::<TranscribeMeta>(&field.text().await.map_err(broken)?)
                        .map_err(|_| AppError::invalid("meta is not valid."))?,
                )
            }
            Some("audio") => audio = Some(field.bytes().await.map_err(broken)?),
            _ => {}
        }
    }
    let (Some(meta), Some(audio)) = (meta, audio) else {
        return Err(AppError::invalid("meta or audio is missing."));
    };
    if !audio.starts_with(b"fLaC") {
        return Err(AppError::invalid("The audio must be FLAC."));
    }
    Ok((meta, audio))
}

#[derive(Deserialize)]
struct Generate {
    purpose: String,
    input: Value,
}
async fn generate(State(state): State<AppState>, headers: HeaderMap, request: Request) -> Result<Json<Value>> {
    let (caller, place, job) = place(&state, &headers).await?;
    let Body(b) = within(Body::<Generate>::from_request(request, &state)).await?;
    if b.purpose != "describe_picture" {
        if job.kind == "describe_pictures" {
            return Err(AppError::invalid("Only a picture description can be requested."));
        }
        return Ok(Json(broker::generate(&state, &caller, place, &b.purpose, b.input).await?));
    }
    if job.kind != "describe_pictures" {
        return Err(AppError::invalid("This job does not describe pictures."));
    }
    let hash = crate::crypto::sha256_hex(crate::crypto::canonical(&b.input).as_bytes());
    let address = format!("{}:{hash}", job.id);
    let mut tx = worker_tx(&state).await?;
    let key = crate::content::ItemKey::by_id(&mut tx, &state, caller.department, caller.item).await?;
    let cached: Option<Vec<u8>> = sqlx::query_scalar("SELECT answer_sealed FROM picture_answers WHERE job_id=$1 AND input_hash=$2")
        .bind(job.id)
        .bind(&hash)
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(bytes) = cached {
        return Ok(Json(key.open_json("picture_answers", "answer", address, &bytes)?));
    }
    drop(tx);
    let answer = broker::generate(&state, &caller, place, &b.purpose, b.input).await?;
    let mut tx = worker_tx(&state).await?;
    jobs::by_token(&mut tx, token(&headers)?, true).await?;
    sqlx::query("INSERT INTO picture_answers(department_id,job_id,input_hash,answer_sealed) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(caller.department)
        .bind(job.id)
        .bind(hash)
        .bind(key.seal_json("picture_answers", "answer", address, &answer)?)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(answer))
}

async fn result(State(state): State<AppState>, headers: HeaderMap, Body(b): Body<Value>) -> Result<StatusCode> {
    jobs::results::accept(&state, token(&headers)?, b).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Failed {
    code: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    retryable: bool,
}
async fn fail(State(state): State<AppState>, headers: HeaderMap, Body(b): Body<Failed>) -> Result<StatusCode> {
    let mut tx = worker_tx(&state).await?;
    if jobs::is_cancelled(&mut tx, token(&headers)?).await? {
        // The worker says that it has stopped. The job was already ended by the person who cancelled it.
        return Ok(StatusCode::NO_CONTENT);
    }
    let job = jobs::by_token(&mut tx, token(&headers)?, true).await?;
    // The worker has had the content open, so its own words are not kept.
    let listed = jobs::failures::listed(&b.code, &b.message);
    let (code, message) = listed.unwrap_or(("internal_error", "Something went wrong while processing this job."));
    jobs::fail(&mut tx, &job, code, message, b.retryable).await?;
    tx.commit().await?;
    state.system_event(
        "warn",
        "worker",
        "job_failed",
        json!({"job_id": job.id, "kind": job.kind, "unlisted": listed.is_none()}),
        format!("A job failed ({code})."),
    );
    Ok(StatusCode::NO_CONTENT)
}

async fn metrics(State(state): State<AppState>, headers: HeaderMap) -> Result<Response> {
    let expected = state.cfg.metrics_token.as_deref().ok_or_else(AppError::not_found)?;
    if !same_secret(expected, token(&headers)?) {
        return Err(AppError::unauthenticated());
    }
    Ok(([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], crate::metrics::page(&state).await?).into_response())
}
