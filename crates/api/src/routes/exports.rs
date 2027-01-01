//! Exports, jobs, live events and the file check.

use super::files::{self, Show};
use super::items::{FORM_LIMIT, bounded_form, check_sha256, too_large};
use super::{Once, remember, replayed};
use crate::api::{Api, doc};
use crate::authz::{self, Access, Role, VISIBLE};
use crate::blob;
use crate::content::{self, Keyring, renditions, statements};
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Scope, Tx};
use crate::error::{AppError, Result};
use crate::jobs::{self, JobRow, NewJob};
use crate::state::AppState;
use crate::util::{Id, text};
use crate::{evidence, util::Body};
use axum::Json;
use axum::extract::{FromRequest, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Exports and jobs";
    api.post("/items/{id}/exports", create, doc(T, "Make a file from an item").key("exports:read").idempotent().body::<Create>().ok("Job")
        .note("format is docx, pdf, txt, json, srt, vtt, evidence_pack, section90a_pdf or disposal_certificate. With statement_id, pdf prints the statement. A rendition that is out of date is refused with 409 rendition_stale, also when the transcript changes while the file is being made; with allow_stale it is made and says that it is out of date. One that belongs to an earlier transcript, or to one that is not known, is always refused: 409 earlier_transcript."));
    api.get(
        "/exports/{job_id}/file",
        file,
        doc(T, "Download a finished export")
            .key("exports:read")
            .file("application/octet-stream")
            .note("An evidence pack holds the history of its item, so it needs the role operator there, as making one does."),
    );
    api.get("/jobs/{id}", get_job, doc(T, "One job").key("items:read").ok("Job"));
    api.post("/jobs/{id}/cancel", cancel, doc(T, "Stop a job").ok("Job"));
    api.post("/jobs/{id}/retry", retry, doc(T, "Try a failed job again").ok("Job"));
    api.get("/events", events, doc(T, "Server-sent events: job, item, statement and alert").file("text/event-stream")
        .note("Carries ids and status, never content. A comment line is sent every 15 seconds. Events missed while disconnected are not repeated: a request with Last-Event-ID starts with the event reset, which means: read everything again. A person can have five streams at once; the next is refused with 429 too_many_streams."));
    api.post("/verify-file", verify_file, doc(T, "Is this file one that Echoes knows?").body::<FileHash>().max_body(usize::MAX)
        .ok("{sha256: string, size: int, matches: [{type: \"item\" | \"export\" | \"report\", item_id: uuid?, report_id: uuid?, title: string, name: string, at: time}], total: int, searched: [string]}")
        .note("Send the hash as JSON, or the file itself as a multipart form. The file is only hashed, never stored. matches holds the 50 oldest; total counts all. searched names the kinds of files looked at, always only those that you may open: no match does not mean that a file is not from Echoes."));
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Create {
    #[serde(default)]
    redacted: bool,
    mask_version: Option<String>,
    kinds: Option<Vec<String>>,
    format: String,
    rendition_id: Option<Uuid>,
    statement_id: Option<Uuid>,
    /// Export a rendition although the transcript was changed after it was made. The paper says so.
    #[serde(default)]
    allow_stale: bool,
}
async fn create(ctx: Ctx, Id(id): Id, headers: HeaderMap, Body(b): Body<Create>) -> Result<Json<Value>> {
    let once = Once::new(&headers, "exports", &(id, &b))?;
    let mut tx = ctx.tx().await?;
    if let Some(job) = replayed(&mut tx, &ctx, &once).await? {
        let job = visible_job(&mut tx, &ctx, job, Role::Viewer).await?;
        return Ok(Json(jobs::value(&mut tx, &ctx.state, &job).await?));
    }
    let (item, _) = authz::item(&mut tx, &ctx.access, id, Role::Operator).await?;
    let mut format = b.format.as_str();
    if format == "disposal_certificate" {
        if item.status != "disposed" {
            return Err(AppError::conflict("not_disposed", "This item has not been disposed of."));
        }
    } else {
        item.require_live()?;
        if item.generation == 0 {
            return Err(AppError::conflict("item_processing", "This item has not been read yet."));
        }
    }
    match format {
        "docx" | "pdf" | "txt" | "json" | "srt" | "vtt" | "section90a_pdf" | "disposal_certificate" => {}
        "evidence_pack" => evidence::check_size(&item)?,
        _ => return Err(AppError::invalid("Unknown format.")),
    }
    if matches!(format, "srt" | "vtt")
        && !matches!(item.kind.as_str(), "audio" | "video")
        && item.mime != "application/x-subrip"
        && item.mime != "text/vtt"
    {
        return Err(AppError::invalid("Subtitles can only be made from recordings."));
    }
    let mut stale = false;
    if b.rendition_id.is_some() && (b.statement_id.is_some() || !["docx", "pdf", "txt", "json", "srt", "vtt"].contains(&format)) {
        return Err(AppError::invalid("This kind of file holds no translation, summary or extraction. Ask for it without one."));
    }
    if let Some(r) = b.rendition_id {
        let r = renditions::row(&mut tx, r).await?;
        if r.item_id != id || r.status != "done" || r.kind == "translated_file" {
            return Err(AppError::not_found());
        }
        if matches!(format, "srt" | "vtt") && r.kind != "translation" {
            return Err(AppError::invalid("Subtitles can be made of the transcript or of a translation."));
        }
        stale = renditions::require_current(&mut tx, &item, &r, b.allow_stale).await?;
    }
    if let Some(s) = b.statement_id {
        if statements::row(&mut tx, s, false).await?.item_id != id {
            return Err(AppError::not_found());
        }
        if format != "pdf" {
            return Err(AppError::invalid("A statement can be exported as PDF."));
        }
        format = "statement_pdf";
    }
    let mut params =
        json!({"format": format, "rendition_id": b.rendition_id, "statement_id": b.statement_id, "allow_stale": b.allow_stale});
    if b.redacted {
        if ctx.key_id.is_some() {
            return Err(AppError::forbidden("Review the list in Echoes first."));
        }
        if !matches!(format, "pdf" | "docx" | "txt" | "json" | "srt" | "vtt") || b.statement_id.is_some() || b.allow_stale {
            return Err(AppError::invalid("Only current transcripts and translations can be redacted."));
        }
        params["redacted"] = true.into();
        params["mask_version"] = json!(b.mask_version);
        params["kinds"] = json!(b.kinds);
        let found = crate::broker::masks::prepare(tx, &ctx.state, &item, b.rendition_id).await?;
        tx = ctx.tx().await?;
        if let Some(job) = replayed(&mut tx, &ctx, &once).await? {
            let job = visible_job(&mut tx, &ctx, job, Role::Viewer).await?;
            return Ok(Json(jobs::value(&mut tx, &ctx.state, &job).await?));
        }
        let (item, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Operator).await?;
        item.require_live()?;
        crate::broker::masks::copy(&found, &mut tx, &ctx.state, &item, &params, ctx.user_id(), false).await?;
    }
    let job = NewJob {
        asked: true,
        department: Some(item.department_id),
        item: Some(id),
        target: None,
        kind: "export",
        params: params.clone(),
        requested_by: Some(ctx.user_id()),
    };
    let job = jobs::enqueue(&mut tx, job).await?;
    remember(&mut tx, &ctx, &once, job).await?;
    tx.audit(
        Some(item.department_id),
        "export.requested",
        ("item", id),
        json!({"job_id": job, "format": format, "rendition_id": b.rendition_id, "statement_id": b.statement_id, "out_of_date": stale}),
    );
    let row = jobs::row(&mut tx, job).await?;
    let v = jobs::value(&mut tx, &ctx.state, &row).await?;
    tx.commit().await?;
    Ok(Json(v))
}

/// A job is visible with its item, and a report's job with its report.
async fn visible_job(tx: &mut Tx, ctx: &Ctx, id: Uuid, need: Role) -> Result<JobRow> {
    let job = jobs::row(tx, id).await?;
    match job.item_id {
        Some(item) => authz::item(tx, &ctx.access, item, need).await.map(|_| ())?,
        None => crate::reports::require_run(tx, ctx, job.target_id, need).await?,
    }
    Ok(job)
}

async fn file(ctx: Ctx, Id(id): Id, headers: HeaderMap) -> Result<Response> {
    let mut tx = ctx.tx().await?;
    let job = visible_job(&mut tx, &ctx, id, Role::Viewer).await?;
    if job.kind != "export" {
        return Err(AppError::not_found());
    }
    // A pack holds the log of its item, so having it needs the same role as making it.
    if job.params["format"] == "evidence_pack" {
        visible_job(&mut tx, &ctx, id, Role::Operator).await?;
    }
    let handle = blob::load(&mut tx, &ctx.state, job.result_blob_id.ok_or_else(AppError::not_found)?).await?;
    let item = job.item_id.unwrap_or_default();
    if ctx.state.first_view(ctx.user_id(), format!("export:{id}")) {
        let differs = jobs::value(&mut tx, &ctx.state, &job).await?["differs"].clone();
        tx.audit(
            job.department_id,
            "export.download",
            ("item", item),
            json!({"job_id": id, "sha256": handle.sha256, "format": job.params["format"], "differs": differs}),
        );
    }
    tx.commit().await?;
    files::send(&ctx.state, &headers, &handle, Show::Download)
}

async fn get_job(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let job = visible_job(&mut tx, &ctx, id, Role::Viewer).await?;
    Ok(Json(jobs::value(&mut tx, &ctx.state, &job).await?))
}
async fn cancel(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    visible_job(&mut tx, &ctx, id, Role::Operator).await?;
    jobs::cancel(&mut tx, id).await?;
    finish(tx, &ctx, id).await
}
async fn retry(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let job = visible_job(&mut tx, &ctx, id, Role::Operator).await?;
    match job.item_id {
        Some(item) => jobs::again(&mut tx, &ctx.access, item, id).await?,
        None => {
            jobs::retry(&mut tx, id).await?;
            tx.audit(job.department_id, "job.retried", ("job", id), json!({"kind": job.kind}));
        }
    }
    finish(tx, &ctx, id).await
}
async fn finish(mut tx: Tx, ctx: &Ctx, id: Uuid) -> Result<Json<Value>> {
    let row = jobs::row(&mut tx, id).await?;
    let v = jobs::value(&mut tx, &ctx.state, &row).await?;
    tx.commit().await?;
    Ok(Json(v))
}

/// Turns an internal event into what this person may know about it. None when they may not.
async fn describe(state: &AppState, access: &Access, event: &LiveEvent) -> Result<Option<(&'static str, Value)>> {
    let ids = access.department_ids();
    let platform = access.platform_role().is_some();
    let scope = if platform { Scope::WithPlatform(ids) } else { Scope::Departments(ids) };
    let mut tx = Tx::begin(state, scope, "system").await?;
    Ok(match event {
        LiveEvent::Job { id } => {
            let job = jobs::row(&mut tx, *id).await?;
            match job.item_id {
                Some(item) => {
                    authz::item(&mut tx, access, item, Role::Viewer).await?;
                }
                // As with the list of reports: who asked for it, and who administers what it is about.
                None if job.requested_by == Some(access.user_id) || access.require_scope(job.department_id, Role::Admin).is_ok() => {}
                None => return Ok(None),
            }
            Some(("job", json!({"type": "job", "job": jobs::value(&mut tx, state, &job).await?})))
        }
        LiveEvent::Item { id, by } => {
            let (row, _) = authz::item(&mut tx, access, *id, Role::Viewer).await?;
            let v = content::summary(&mut tx, state, &row).await?;
            Some((
                "item",
                json!({"type": "item", "item_id": id, "workspace_id": row.workspace_id, "status": row.status, "stage": v["stage"], "progress": v["progress"], "batch_id": v["batch_id"], "by": by}),
            ))
        }
        LiveEvent::Statement { id } => {
            let s = statements::row(&mut tx, *id, false).await?;
            authz::item(&mut tx, access, s.item_id, Role::Viewer).await?;
            Some(("statement", json!({"type": "statement", "statement_id": id, "item_id": s.item_id, "status": s.status})))
        }
        LiveEvent::Alert { id, department_id } => {
            let may = department_id.is_some_and(|d| access.department_role(d) >= Some(Role::Operator)) || platform;
            may.then(|| ("alert", json!({"type": "alert", "alert_id": id})))
        }
    })
}

/// Checked for each event: nothing may reach the screen of a witness.
async fn still_open(state: &AppState, session: Uuid) -> bool {
    let sql = "SELECT EXISTS (SELECT 1 FROM sessions WHERE id = $1 AND revoked_at IS NULL AND handover_at IS NULL)";
    sqlx::query_scalar(sql).bind(session).fetch_one(&state.db).await.unwrap_or(false)
}
/// None once the session has ended or is handed over.
async fn session_access(state: &AppState, session: Uuid) -> Option<Access> {
    let mut conn = state.db.acquire().await.ok()?;
    let user: Uuid = sqlx::query_scalar(
        "SELECT s.user_id FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id = $1 AND s.revoked_at IS NULL AND s.expires_at > now() AND s.handover_at IS NULL AND NOT u.disabled",
    )
    .bind(session)
    .fetch_optional(&mut *conn)
    .await
    .ok()??;
    Access::load(&mut conn, user, false).await.ok()
}

/// One page needs one stream, so this is enough for a few windows.
const STREAMS: usize = 5;
struct StreamPlace(AppState, Uuid);
impl StreamPlace {
    fn take(state: &AppState, user: Uuid) -> Result<Self> {
        let mut open = state.streams.lock().map_err(|_| AppError::internal(anyhow::anyhow!("streams lock")))?;
        let n = open.entry(user).or_default();
        if *n >= STREAMS {
            return Err(AppError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_streams",
                "Echoes is open in too many windows. Close one to get live updates here.",
            ));
        }
        *n += 1;
        Ok(Self(state.clone(), user))
    }
}
impl Drop for StreamPlace {
    fn drop(&mut self) {
        if let Ok(mut open) = self.0.streams.lock()
            && let Some(n) = open.get_mut(&self.1)
        {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.1);
            }
        }
    }
}
async fn events(ctx: Ctx, headers: HeaderMap) -> Result<Response> {
    let session = ctx.session_id.ok_or_else(|| AppError::forbidden("API keys cannot listen to events. Use webhooks."))?;
    ctx.state.limits.take(&format!("events:{}", ctx.user_id()), 30.0, 30.0)?;
    let place = StreamPlace::take(&ctx.state, ctx.user_id())?;
    let mut receiver = ctx.state.events.subscribe();
    let state = ctx.state.clone();
    let suspended = ctx.totp_required;
    let resumed = headers.contains_key("last-event-id");
    let reset = || Ok::<_, std::convert::Infallible>(Event::default().event("reset").id(crate::util::now_ms().to_string()).data("{}"));
    let stream = async_stream::stream! {
        // Given back when the browser goes away and the stream is dropped.
        let _place = place;
        // Events are not kept, so whoever comes back after a gap reads its lists again.
        if resumed {
            yield reset();
        }
        let mut access: Option<(Instant, Access)> = None;
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            let event = tokio::select! {
                event = receiver.recv() => match event {
                    Ok(e) => Some(e),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        yield reset();
                        continue;
                    }
                    Err(_) => break,
                },
                _ = tick.tick() => None,
            };
            // Rights are read again at least every few seconds while something happens, and every minute otherwise.
            if event.is_none() || access.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(3)) {
                let Some(mut fresh) = session_access(&state, session).await else { break };
                if suspended {
                    fresh.suspend_platform();
                }
                access = Some((Instant::now(), fresh));
            }
            let (Some(event), Some((_, access))) = (event, access.as_ref()) else { continue };
            if let Ok(Some((name, data))) = describe(&state, access, &event).await
                && let Ok(message) = Event::default().event(name).id(crate::util::now_ms().to_string()).json_data(data)
            {
                if !still_open(&state, session).await {
                    break;
                }
                yield Ok(message);
            }
        }
    };
    let mut response = Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("keep-alive")).into_response();
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store, no-transform"));
    response.headers_mut().insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(response)
}

#[derive(Deserialize, JsonSchema)]
struct FileHash {
    sha256: String,
    #[serde(default)]
    size: u64,
}
async fn verify_file(State(state): State<AppState>, ctx: Ctx, request: Request) -> Result<Json<Value>> {
    ctx.state.limits.take(&format!("verify:{}", ctx.user_id()), 20.0, 20.0)?;
    let is_form = request.headers().get(header::CONTENT_TYPE).is_some_and(|v| v.as_bytes().starts_with(b"multipart/"));
    let (sha256, size) = if is_form {
        let allowed = Arc::new(AtomicU64::new(FORM_LIMIT));
        let mut form = bounded_form(request, allowed.clone()).await?;
        let broken = |_| AppError::bad("upload_interrupted", "The upload was interrupted.");
        let mut part = form.next_field().await.map_err(broken)?.ok_or_else(|| AppError::invalid("The file is missing."))?;
        // From here on nothing is kept, so the length does not matter.
        allowed.store(u64::MAX, Ordering::Relaxed);
        let (mut sha, mut size) = (Sha256::new(), 0u64);
        while let Some(chunk) = part.chunk().await.map_err(broken)? {
            sha.update(&chunk);
            size += chunk.len() as u64;
        }
        (crate::crypto::hex(&sha.finalize()), size)
    } else {
        let (parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, 16 * 1024).await.map_err(|_| too_large())?;
        let Body(b) = Body::<FileHash>::from_request(Request::from_parts(parts, body.into()), &state).await?;
        (check_sha256(Some(b.sha256))?.ok_or_else(|| AppError::invalid("sha256 is missing."))?, b.size)
    };
    let mut tx = ctx.tx().await?;
    let v = authz::visible(&mut tx, &ctx.access).await?;
    let sql = format!(
        "SELECT b.id, b.kind, b.created_at, i.id AS item, count(*) OVER () FROM blobs b JOIN items i ON i.id = b.item_id
         WHERE {VISIBLE} AND b.sha256 = $4 AND b.kind IN ('original', 'export', 'translated_file') AND b.deleted_at IS NULL ORDER BY b.created_at LIMIT 50"
    );
    let rows: Vec<(Uuid, String, time::OffsetDateTime, Uuid, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(&v.workspaces)
        .bind(&v.admin)
        .bind(v.user_id)
        .bind(&sha256)
        .fetch_all(&mut *tx)
        .await?;
    let mut ring = Keyring::new(&ctx.state);
    let total = rows.first().map_or(0, |r| r.4);
    let mut found = vec![];
    for (id, kind, at, item, _) in rows {
        let row = jobs::contexts::item_row(&mut tx, Some(item)).await?;
        let key = ring.item(&mut tx, &row).await?;
        let handle = blob::load(&mut tx, &ctx.state, id).await?;
        let v = json!({"type": if kind == "original" { "item" } else { "export" }, "item_id": item, "report_id": null,
            "title": content::title(key.as_ref(), &row)?, "name": handle.name, "at": text(at)});
        found.push((at, v));
    }
    let reports = crate::reports::with_file(&mut tx, &ctx, &sha256).await?;
    let total = total + reports.len() as i64;
    found.extend(reports);
    found.sort_by_key(|(at, _)| *at);
    let matches: Vec<Value> = found.into_iter().take(50).map(|(_, v)| v).collect();
    tx.audit(None, "file.checked", ("user", ctx.user_id()), json!({"sha256": sha256, "matches": total}));
    tx.commit().await?;
    let searched = ["originals", "exports", "translated_files", "reports"];
    Ok(Json(json!({"sha256": sha256, "size": size, "matches": matches, "total": total, "searched": searched})))
}
