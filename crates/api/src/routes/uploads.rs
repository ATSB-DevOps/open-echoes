//! Large uploads in parts, so that a proxy's body limit and a lost connection do not matter.
//!
//! Each part is encrypted as it arrives. After `complete` the parts are joined in the background: the
//! item exists at once with stage "checking", and becomes failed if the whole file is not what the
//! browser hashed.

use super::items::{
    ItemOptions, NewItem, check_hints, check_options, check_sha256, check_source, hash_mismatch, insert, open_workspace, too_large,
};
use super::{Once, remember, replayed};
use super::{batches, files};
use crate::api::{Api, doc};
use crate::authz::{Classification, WorkspaceRow};
use crate::blob::{self, Owner};
use crate::content;
use crate::content::capture::{self, Capture, Sent};
use crate::crypto::place;
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::metrics::require_space;
use crate::state::AppState;
use crate::util::{Body, Id, now, require_text, text};
use crate::{jobs, keys, records};
use axum::Json;
use axum::extract::{Path, Request};
use axum::http::{HeaderMap, StatusCode};
use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use time::OffsetDateTime;
use uuid::Uuid;

pub const PART_SIZE: i64 = 16 * 1024 * 1024;
/// Unfinished uploads per person, those of a batch not counted, and per department in files of the largest size.
const MAX_OPEN: i64 = 5;
const DEPARTMENT_FILES: u64 = 10;
/// How long a finished upload still says which item it became.
const ANSWERED_DAYS: i32 = 7;

pub fn routes(api: &mut Api) {
    const T: &str = "Uploads";
    api.post(
        "/uploads",
        create,
        doc(T, "Start an upload in parts").key("items:write").idempotent().body::<Start>().ok("Upload | UploadDone")
            .note("capture is optional and only for audio and video: what the recording device reports about interruptions. Echoes cannot check it. Something missing, or a recording that ended by itself, becomes the serious warning recording_interrupted. The log keeps codes and counts of the report from here on, also when the upload is given up, and the same file sent again with another report or none gets the serious warning earlier_interruption_reported."),
    );
    api.get(
        "/uploads/{id}",
        get,
        doc(T, "Which parts have arrived, or the item that it became")
            .key("items:write")
            .ok("Upload | UploadDone")
            .note("For 7 days after it was completed it answers with the item, so that a lost answer never makes a second one."),
    );
    api.put("/uploads/{id}/parts/{n}", put_part, doc(T, "Send one part as the raw body").key("items:write").max_body(PART_SIZE as usize + 1024).raw_body()
        .header("X-Part-Sha256", "SHA-256 of this part in hexadecimal").ok("Upload | UploadDone")
        .note("Parts are counted from 0. All but the last have exactly part_size bytes. Sending the same part again is fine; a different one is refused. The last part of a file of a batch completes the upload."));
    api.post(
        "/uploads/{id}/complete",
        complete,
        doc(T, "All parts are sent: make the item").key("items:write").status_ok(202, "UploadDone"),
    );
    api.delete("/uploads/{id}", cancel, doc(T, "Give up an upload").key("items:write"));
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Start {
    workspace_id: Uuid,
    filename: String,
    size: i64,
    title: Option<String>,
    classification: Classification,
    #[serde(default)]
    language_hints: Vec<String>,
    source: Option<String>,
    client_sha256: Option<String>,
    #[serde(default)]
    options: ItemOptions,
    /// What the recording device says about the recording. Left out for a file that was not recorded by the sender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture: Option<Capture>,
}

#[derive(FromRow)]
pub struct UploadRow {
    id: Uuid,
    department_id: Uuid,
    workspace_id: Uuid,
    user_id: Uuid,
    size: i64,
    part_size: i64,
    detail_sealed: Vec<u8>,
    kind: String,
    mime: String,
    classification: String,
    source: String,
    language_hints: Vec<String>,
    options: Value,
    client_sha256: Option<String>,
    /// What the log says about the report of the recording device.
    capture_log: Option<Value>,
    status: String,
    item_id: Option<Uuid>,
    expires_at: OffsetDateTime,
    join_attempts: i32,
    batch_file_id: Option<Uuid>,
}
impl UploadRow {
    fn parts(&self) -> i64 {
        (self.size + self.part_size - 1) / self.part_size
    }
    fn part_len(&self, n: i64) -> i64 {
        self.part_size.min(self.size - n * self.part_size)
    }
}

/// Only the person who started an upload can see that it exists.
async fn own(tx: &mut Tx, ctx: &Ctx, id: Uuid, lock: bool) -> Result<UploadRow> {
    let sql =
        format!("SELECT * FROM uploads WHERE id = $1 AND user_id = $2 AND expires_at > now(){}", if lock { " FOR UPDATE" } else { "" });
    let row: Option<UploadRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id).bind(ctx.user_id()).fetch_optional(&mut **tx).await?;
    row.ok_or_else(AppError::not_found)
}
/// The same, held until the end of the transaction, with its file of a batch before it.
async fn own_held(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<UploadRow> {
    if let Some(file) = own(tx, ctx, id, false).await?.batch_file_id {
        batches::hold_file(tx, file).await?;
    }
    own(tx, ctx, id, true).await
}
pub async fn state_of(tx: &mut Tx, ctx: &Ctx, u: &UploadRow) -> Result<Json<Value>> {
    if let Some(item) = u.item_id {
        return done(tx, ctx, u.id, item).await;
    }
    let received: Vec<i32> =
        sqlx::query_scalar("SELECT n FROM upload_parts WHERE upload_id = $1 ORDER BY n").bind(u.id).fetch_all(&mut **tx).await?;
    Ok(Json(
        json!({"state": "receiving", "id": u.id, "received": received, "size": u.size, "part_size": u.part_size, "expires_at": text(u.expires_at)}),
    ))
}

pub async fn state_by_id(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<Json<Value>> {
    let u = own(tx, ctx, id, false).await?;
    state_of(tx, ctx, &u).await
}

/// The item is left out when its uploader may not open it any more.
pub async fn done(tx: &mut Tx, ctx: &Ctx, upload: Uuid, item: Uuid) -> Result<Json<Value>> {
    let mut v = json!({"state": "complete", "id": upload, "item_id": item});
    if let Ok((row, _)) = crate::authz::item(tx, &ctx.access, item, crate::authz::Role::Viewer).await {
        v["item"] = content::summary(tx, &ctx.state, &row).await?;
    }
    Ok(Json(v))
}

async fn create(ctx: Ctx, headers: HeaderMap, Body(b): Body<Start>) -> Result<Json<Value>> {
    let once = Once::new(&headers, "uploads", &b)?;
    if b.size <= 0 {
        return Err(AppError::invalid("The file is empty."));
    }
    if b.size as u64 > ctx.state.cfg.max_upload_bytes {
        return Err(too_large());
    }
    let filename = files::clean_filename(&b.filename)?;
    let source = check_source(b.source)?;
    let (kind, mime) = files::classify(&filename, source == "recording")?;
    let hints = check_hints(&b.language_hints)?;
    check_options(&b.options)?;
    let client_sha256 = check_sha256(b.client_sha256)?;
    let capture = Capture::accept(b.capture, kind)?;
    let title =
        require_text(b.title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(&files::default_title(&filename)), "The title", 300)?;
    let mut tx = ctx.tx().await?;
    if let Some(id) = replayed(&mut tx, &ctx, &once).await? {
        let u = own(&mut tx, &ctx, id, false).await?;
        return state_of(&mut tx, &ctx, &u).await;
    }
    let w = open_workspace(&mut tx, &ctx.access, b.workspace_id).await?;
    let new = Begin {
        filename,
        title,
        size: b.size,
        kind: kind.into(),
        mime: mime.into(),
        classification: b.classification,
        source,
        language_hints: hints,
        options: serde_json::to_value(&b.options)?,
        client_sha256,
        capture,
        batch: None,
    };
    let u = begin(&mut tx, &ctx, &w, new).await?;
    remember(&mut tx, &ctx, &once, u.id).await?;
    let v = state_of(&mut tx, &ctx, &u).await?;
    tx.commit().await?;
    Ok(v)
}

/// A file that is about to be sent, checked.
pub struct Begin {
    pub filename: String,
    pub title: String,
    pub size: i64,
    pub kind: String,
    pub mime: String,
    pub classification: Classification,
    pub source: String,
    pub language_hints: Vec<String>,
    pub options: Value,
    pub client_sha256: Option<String>,
    pub capture: Option<Capture>,
    /// The batch and the file in it.
    pub batch: Option<(Uuid, Uuid)>,
}
/// Makes room for a file and an upload for it.
pub async fn begin(tx: &mut Tx, ctx: &Ctx, w: &WorkspaceRow, b: Begin) -> Result<UploadRow> {
    // The parts stay until the whole file has been put together, so it needs its size twice.
    require_space(&ctx.state, b.size as u64 * 2)?;
    // Two uploads that start together must not both take the last place.
    sqlx::query("SELECT pg_advisory_xact_lock(20, hashtext($1))").bind(w.department_id.to_string()).execute(&mut **tx).await?;
    let (open, waiting): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE user_id = $1 AND batch_file_id IS NULL), coalesce(sum(size) FILTER (WHERE department_id = $2), 0)::bigint FROM uploads WHERE status = 'open' AND expires_at > now()",
    )
    .bind(ctx.user_id())
    .bind(w.department_id)
    .fetch_one(&mut **tx)
    .await?;
    // A file of a batch has one upload at most. Were it counted, an interrupted batch would keep its sender from sending the rest.
    if b.batch.is_none() && open >= MAX_OPEN {
        return Err(AppError::conflict("too_many_uploads", format!("You have {MAX_OPEN} unfinished uploads. Finish or cancel one first.")));
    }
    if (waiting + b.size) as u64 > ctx.state.cfg.max_upload_bytes.saturating_mul(DEPARTMENT_FILES) {
        return Err(AppError::conflict(
            "too_many_uploads",
            "The unfinished uploads of your department take up all the space they may have. Carry on with the interrupted ones, or wait: they are removed after 48 hours.",
        ));
    }
    let id = Uuid::new_v4();
    let key = keys::department(tx, &ctx.state, w.department_id).await?;
    let detail = json!({"filename": b.filename, "title": b.title, "capture": b.capture});
    let detail = key.seal_json(place("uploads", "detail", &id.to_string(), None), &detail)?;
    let u: UploadRow = sqlx::query_as(
        "INSERT INTO uploads (id, department_id, workspace_id, user_id, key_id, size, part_size, detail_sealed, kind, mime, classification, source,
           language_hints, options, client_sha256, capture_log, batch_file_id, expires_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17, now() + interval '48 hours') RETURNING *",
    )
    .bind(id)
    .bind(w.department_id)
    .bind(w.id)
    .bind(ctx.user_id())
    .bind(ctx.key_id)
    .bind(b.size)
    .bind(PART_SIZE)
    .bind(detail)
    .bind(b.kind)
    .bind(b.mime)
    .bind(b.classification.as_str())
    .bind(b.source)
    .bind(b.language_hints)
    .bind(b.options)
    .bind(b.client_sha256)
    .bind(b.capture.as_ref().map(Capture::for_log).transpose()?)
    .bind(b.batch.map(|b| b.1))
    .fetch_one(&mut **tx)
    .await?;
    let sent = Sent { department: w.department_id, upload: Some(id), whole_sha256: u.client_sha256.as_deref(), first_sha256: None };
    capture::remember(tx, &ctx.state, &sent, b.capture.as_ref()).await?;
    let mut entry = with_report(json!({"size": b.size, "workspace_id": w.id}), &u.capture_log);
    if let Some((batch, _)) = b.batch {
        entry["batch_id"] = json!(batch);
    }
    tx.audit(Some(w.department_id), "upload.started", ("upload", id), entry);
    Ok(u)
}

/// An upload that is given up takes its file with it. What the recording device reported stays in the log.
fn with_report(mut entry: Value, capture: &Option<Value>) -> Value {
    if let Some(c) = capture {
        entry["capture"] = c.clone();
    }
    entry
}

async fn get(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let u = own(&mut tx, &ctx, id, false).await?;
    state_of(&mut tx, &ctx, &u).await
}

fn part_conflict() -> AppError {
    AppError::conflict("part_conflict", "A different part with this number has already arrived.")
}

async fn part_sha(conn: &mut PgConnection, upload: Uuid, n: i64) -> Result<Option<String>> {
    Ok(sqlx::query_scalar("SELECT sha256 FROM upload_parts WHERE upload_id = $1 AND n = $2")
        .bind(upload)
        .bind(n as i32)
        .fetch_optional(conn)
        .await?)
}

async fn put_part(ctx: Ctx, Path((id, n)): Path<(Uuid, i64)>, headers: HeaderMap, request: Request) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let u = own(&mut tx, &ctx, id, false).await?;
    let w = open_workspace(&mut tx, &ctx.access, u.workspace_id).await?;
    if u.batch_file_id.is_some() && u.item_id.is_some() {
        // The answer to the last part was lost.
        return state_of(&mut tx, &ctx, &u).await;
    }
    if u.status != "open" {
        return Err(AppError::conflict("upload_complete", "This upload is already complete."));
    }
    // Everything that can be known without the part is checked before any of it is read.
    let wrong_size = || AppError::bad("part_size", "This part has the wrong number or size.");
    let length = headers.get("content-length").and_then(|v| v.to_str().ok()?.parse::<i64>().ok());
    if n < 0 || n >= u.parts() || length.is_some_and(|l| l != u.part_len(n)) {
        return Err(wrong_size());
    }
    let sha = headers.get("x-part-sha256").and_then(|v| v.to_str().ok()).map(str::to_lowercase);
    let sha = sha.ok_or_else(|| AppError::invalid("The header X-Part-Sha256 is missing."))?;
    if part_sha(&mut tx, id, n).await?.is_some_and(|s| s != sha) {
        return Err(part_conflict());
    }
    drop(tx);
    require_space(&ctx.state, u.part_len(n) as u64)?;
    let mut writer = ctx.state.blobs.writer().await?;
    let mut body = request.into_body().into_data_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|_| AppError::bad("upload_interrupted", "The upload was interrupted."))?;
        if writer.size() + chunk.len() as u64 > u.part_len(n) as u64 {
            return Err(wrong_size());
        }
        writer.write(&chunk).await?;
    }
    let blob = writer.finish().await?;
    if blob.size as i64 != u.part_len(n) {
        return Err(wrong_size());
    }
    if blob.sha256 != sha {
        return Err(hash_mismatch());
    }
    let mut tx = ctx.tx().await?;
    let u = own_held(&mut tx, &ctx, id).await?;
    if u.batch_file_id.is_some() && u.item_id.is_some() {
        return state_of(&mut tx, &ctx, &u).await;
    }
    if u.status != "open" {
        return Err(AppError::conflict("upload_complete", "This upload is already complete."));
    }
    // The same part may have arrived twice at once; the row lock lets one of them win.
    match part_sha(&mut tx, id, n).await? {
        Some(s) if s == sha => return state_of(&mut tx, &ctx, &u).await,
        Some(_) => return Err(part_conflict()),
        None => {}
    }
    let owner = Owner { department: Some(u.department_id), item: None, job: None };
    blob::insert(&mut tx, &ctx.state, owner, &blob, "upload_part", "", "application/octet-stream").await?;
    sqlx::query("INSERT INTO upload_parts (upload_id, n, department_id, blob_id, sha256) VALUES ($1,$2,$3,$4,$5)")
        .bind(id)
        .bind(n as i32)
        .bind(u.department_id)
        .bind(blob.id)
        .bind(&sha)
        .execute(&mut *tx)
        .await?;
    if n == 0 && u.capture_log.is_some() {
        let whole = (u.parts() == 1).then_some(&sha);
        sqlx::query("UPDATE capture_reports SET first_part_sha256 = $2, whole_sha256 = coalesce(whole_sha256, $3) WHERE upload_id = $1")
            .bind(id)
            .bind(&sha)
            .bind(whole)
            .execute(&mut *tx)
            .await?;
    }
    // A file of a batch needs no request of its own to say that this was all.
    if u.batch_file_id.is_some() && missing(&mut tx, &u).await? == 0 {
        let v = make_item(&mut tx, &ctx, &u, &w).await?;
        tx.commit().await?;
        ctx.state.join_wake.notify_one();
        return Ok(v);
    }
    let v = state_of(&mut tx, &ctx, &u).await?;
    tx.commit().await?;
    Ok(v)
}
async fn missing(conn: &mut PgConnection, u: &UploadRow) -> Result<i64> {
    let arrived: i64 = sqlx::query_scalar("SELECT count(*) FROM upload_parts WHERE upload_id = $1").bind(u.id).fetch_one(conn).await?;
    Ok(u.parts() - arrived)
}

async fn complete(ctx: Ctx, Id(id): Id) -> Result<(StatusCode, Json<Value>)> {
    let mut tx = ctx.tx().await?;
    let u = own_held(&mut tx, &ctx, id).await?;
    if let Some(item) = u.item_id {
        // The answer to an earlier try was lost.
        return Ok((StatusCode::ACCEPTED, done(&mut tx, &ctx, id, item).await?));
    }
    let w = open_workspace(&mut tx, &ctx.access, u.workspace_id).await?;
    let left = missing(&mut tx, &u).await?;
    if left > 0 {
        return Err(AppError::conflict("upload_incomplete", format!("{left} of {} parts have not arrived yet.", u.parts())));
    }
    let v = make_item(&mut tx, &ctx, &u, &w).await?;
    tx.commit().await?;
    ctx.state.join_wake.notify_one();
    Ok((StatusCode::ACCEPTED, v))
}
/// All parts are here: the item exists from now on, and its file is put together afterwards.
async fn make_item(tx: &mut Tx, ctx: &Ctx, u: &UploadRow, w: &WorkspaceRow) -> Result<Json<Value>> {
    let id = u.id;
    let key = keys::department(tx, &ctx.state, u.department_id).await?;
    let mut detail: Value = key.open_json(place("uploads", "detail", &id.to_string(), None), &u.detail_sealed)?;
    let filename = detail["filename"].as_str().unwrap_or("").to_owned();
    let new = NewItem {
        kind: files::classify(&filename, u.source == "recording")?.0,
        mime: u.mime.clone(),
        title: detail["title"].as_str().unwrap_or("").to_owned(),
        filename,
        url: None,
        classification: u.classification.parse()?,
        language_hints: u.language_hints.clone(),
        options: serde_json::from_value(u.options.clone())?,
        source: u.source.clone(),
        capture: serde_json::from_value(detail["capture"].take())?,
    };
    let (row, report) = insert(tx, u.user_id, &ctx.state, w, &new, Uuid::new_v4(), u.size as u64, "").await?;
    let mut entry = json!({"upload_id": id, "size": u.size, "kind": u.kind, "source": u.source, "classification": u.classification, "workspace_id": w.id});
    if let Some(c) = report {
        entry["capture"] = c;
    }
    if let Some(file) = u.batch_file_id {
        entry["batch_id"] = json!(batches::arrived(tx, &ctx.state, file, &row).await?);
    }
    sqlx::query("UPDATE uploads SET status = 'joining', item_id = $2, expires_at = now() + make_interval(days => $3) WHERE id = $1")
        .bind(id)
        .bind(row.id)
        .bind(ANSWERED_DAYS)
        .execute(&mut **tx)
        .await?;
    tx.audit(Some(u.department_id), "item.created", ("item", row.id), entry);
    done(tx, ctx, id, row.id).await
}

async fn cancel(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    let u = own_held(&mut tx, &ctx, id).await?;
    if u.status != "open" {
        return Err(AppError::conflict("upload_complete", "This upload is already complete."));
    }
    discard(&mut tx, id).await?;
    tx.audit(Some(u.department_id), "upload.cancelled", ("upload", id), with_report(json!({}), &u.capture_log));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Destroys the parts and forgets the upload.
pub async fn discard(tx: &mut Tx, id: Uuid) -> Result<()> {
    let parts: Vec<Uuid> =
        sqlx::query_scalar("SELECT blob_id FROM upload_parts WHERE upload_id = $1").bind(id).fetch_all(&mut **tx).await?;
    sqlx::query("DELETE FROM uploads WHERE id = $1").bind(id).execute(&mut **tx).await?;
    for part in parts {
        blob::destroy(tx, part).await?;
    }
    Ok(())
}

/// Forgets the uploads that became this item.
pub async fn forget(tx: &mut Tx, item: Uuid) -> Result<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM uploads WHERE item_id = $1 FOR UPDATE").bind(item).fetch_all(&mut **tx).await?;
    for id in ids {
        discard(tx, id).await?;
    }
    Ok(())
}

/// Whether something failed only because the disk is full.
fn out_of_space(e: &AppError) -> bool {
    let full = |s: &anyhow::Error| {
        s.chain().filter_map(|c| c.downcast_ref::<std::io::Error>()).any(|io| io.kind() == std::io::ErrorKind::StorageFull)
    };
    e.code == "storage_full" || e.source.as_ref().is_some_and(full)
}

/// Attempts at joining an upload before its item is given up. The last ones are an hour apart.
const JOIN_ATTEMPTS: i32 = 10;

/// Joins what is complete. Runs in one task, and picks up after a restart where it left off. An upload that cannot be
/// joined waits longer each time and does not hold up the others.
pub async fn join_pending(state: &AppState) -> Result<usize> {
    let mut joined = 0;
    loop {
        let mut tx = Tx::system(state).await?;
        let u: Option<UploadRow> = sqlx::query_as(
            "SELECT * FROM uploads WHERE status = 'joining' AND join_after <= now() ORDER BY join_after, created_at LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        drop(tx);
        let Some(u) = u else { return Ok(joined) };
        let result = join(state, &u).await;
        if let Err(e) = &result
            && out_of_space(e)
        {
            // Nothing is wrong with the parts, so this does not count as an attempt, however long it lasts.
            let message = "There is not enough space to put an upload together. Its parts are kept and it goes on when there is.";
            state.system_event("warn", "uploads", "join_waits", json!({"upload_id": u.id, "item_id": u.item_id}), message);
            let mut tx = Tx::system(state).await?;
            sqlx::query("UPDATE uploads SET join_after = now() + interval '5 minutes' WHERE id = $1").bind(u.id).execute(&mut *tx).await?;
            tx.commit().await?;
            continue;
        }
        if let Err(e) = result {
            tracing::error!(upload = %u.id, code = e.code, cause = ?e.source, "an upload could not be joined");
            state.system_event(
                "error",
                "uploads",
                "join_failed",
                json!({"upload_id": u.id, "item_id": u.item_id}),
                "An upload could not be put together. It will be tried again.",
            );
            let mut tx = Tx::system(state).await?;
            sqlx::query("UPDATE uploads SET join_attempts = join_attempts + 1, join_after = now() + least(interval '10 seconds' * power(3, join_attempts), interval '1 hour') WHERE id = $1")
                .bind(u.id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            continue;
        }
        joined += 1;
    }
}
async fn join(state: &AppState, u: &UploadRow) -> Result<()> {
    let given_up = u.join_attempts >= JOIN_ATTEMPTS;
    let mut tx = Tx::system(state).await?;
    let item = jobs::contexts::item_row(&mut tx, u.item_id).await?;
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT blob_id FROM upload_parts WHERE upload_id = $1 ORDER BY n").bind(u.id).fetch_all(&mut *tx).await?;
    let first = part_sha(&mut tx, u.id, 0).await?;
    let mut parts = vec![];
    for id in ids.iter().copied() {
        // What cannot be opened any more is still removed below.
        if !given_up {
            parts.push(blob::load(&mut tx, state, id).await?);
        }
    }
    drop(tx);
    let mut problem = (item.status != "uploaded").then_some(("cancelled", "This was stopped by a person."));
    if given_up {
        problem = Some(("upload_damaged", "The upload could not be put together. Please upload the file again."));
    }
    if problem.is_none() {
        // The whole file is written next to its parts before those are removed.
        crate::metrics::require_space(state, u.size as u64)?;
    }
    let mut writer = state.blobs.writer_as(item.original_blob_id).await?;
    'parts: for part in &parts {
        let mut stream = std::pin::pin!(part.stream(state, 0, part.size));
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => writer.write(&bytes).await?,
                Err(_) => {
                    problem = Some(("upload_damaged", "A stored part of the upload could not be read. Please upload the file again."));
                    break 'parts;
                }
            }
        }
    }
    let blob = writer.finish().await?;
    if problem.is_none() && u.client_sha256.as_ref().is_some_and(|s| *s != blob.sha256) {
        problem = Some(("hash_mismatch", "The file that arrived is not the file that was sent. Please upload it again."));
    }
    let mut tx = Tx::begin(state, crate::db::Scope::System, format!("user:{}", u.user_id)).await?;
    sqlx::query("UPDATE uploads SET status = 'done' WHERE id = $1").bind(u.id).execute(&mut *tx).await?;
    for part in ids {
        blob::destroy(&mut tx, part).await?;
    }
    match problem {
        Some((code, message)) => {
            sqlx::query("UPDATE items SET status = 'failed', error_code = $2, error_message = $3 WHERE id = $1 AND status = 'uploaded'")
                .bind(item.id)
                .bind(code)
                .bind(message)
                .execute(&mut *tx)
                .await?;
            tx.audit(Some(u.department_id), "item.rejected", ("item", item.id), json!({"code": code, "sha256": blob.sha256}));
            crate::webhooks::queue(&mut tx, u.department_id, "item.failed", json!({"item_id": item.id, "status": "failed"})).await?;
        }
        None => {
            let item = records::hold(&mut tx, item.id).await?;
            let key = content::ItemKey::load(&mut tx, state, &item).await?;
            let owner = Owner { department: Some(u.department_id), item: Some(item.id), job: None };
            blob::insert(&mut tx, state, owner, &blob, "original", &content::filename(&key, &item)?, &u.mime).await?;
            sqlx::query("UPDATE items SET sha256 = $2 WHERE id = $1").bind(item.id).bind(&blob.sha256).execute(&mut *tx).await?;
            if matches!(u.kind.as_str(), "audio" | "video") {
                sqlx::query("UPDATE capture_reports SET whole_sha256 = $2 WHERE upload_id = $1")
                    .bind(u.id)
                    .bind(&blob.sha256)
                    .execute(&mut *tx)
                    .await?;
                let report = capture::load(&mut tx, state, item.id).await?.map(|(c, _)| c);
                let sent = Sent {
                    department: u.department_id,
                    upload: Some(u.id),
                    whole_sha256: Some(&blob.sha256),
                    first_sha256: first.as_deref(),
                };
                capture::compare(&mut tx, state, &sent, report.as_ref(), item.id).await?;
            }
            let job = jobs::enqueue_ingest(&mut tx, &item, Some(u.user_id), u.batch_file_id.is_none()).await?;
            tx.audit(
                Some(u.department_id),
                "item.stored",
                ("item", item.id),
                json!({"sha256": blob.sha256, "size": blob.size, "checked": u.client_sha256.is_some()}),
            );
            if let Some(file) = u.batch_file_id
                && batches::is_stopped(&mut tx, file).await?
            {
                jobs::cancel(&mut tx, job).await?;
            }
        }
    }
    tx.emit(LiveEvent::Item { id: item.id, by: None });
    tx.commit().await
}

/// Removes uploads that were never finished, and the records of finished ones.
pub async fn purge_expired(state: &AppState) -> Result<usize> {
    let mut tx = Tx::system(state).await?;
    let rows: Vec<(Uuid, Uuid, String, Option<Value>, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, department_id, status, capture_log, (SELECT batch_id FROM batch_files WHERE id = batch_file_id) FROM uploads WHERE expires_at < $1 AND status <> 'joining' FOR UPDATE SKIP LOCKED",
    )
    .bind(now())
    .fetch_all(&mut *tx)
    .await?;
    for (id, department, status, report, batch) in &rows {
        discard(&mut tx, *id).await?;
        if status == "open" {
            let entry = batch.map_or(json!({}), |b| json!({"batch_id": b}));
            tx.audit(Some(*department), "upload.expired", ("upload", *id), with_report(entry, report));
        }
    }
    tx.commit().await?;
    Ok(rows.len())
}
