//! Items: listing, adding, reading and changing their particulars.

use super::files::{self, Show};
use super::uploads::PART_SIZE;
use super::{Once, reason, remember, replayed};
use crate::api::{Api, doc};
use crate::authz::{self, Access, Classification, ItemRow, Role, VISIBLE, WorkspaceRow};
use crate::blob::{self, NewBlob, Owner};
use crate::content::capture::{self, Capture, Sent};
use crate::content::{self, ItemKey, seen};
use crate::crypto::{DataKey, hex};
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::metrics::require_space;
use crate::netguard::{self, Reach};
use crate::settings::DepartmentSettings;
use crate::state::AppState;
use crate::util::{Body, Id, Page, Q, check_language, parse_time, require_text};
use crate::{jobs, keys, records};
use axum::Json;
use axum::extract::multipart::MultipartError;
use axum::extract::{FromRequest, Multipart, Request};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Items";
    api.get(
        "/items",
        list,
        doc(T, "Items I may open, newest first").key("items:read").query::<ListQuery>().ok("{items: [ItemSummary], next: string?}"),
    );
    api.post("/items", create, doc(T, "Add a file").key("items:write").idempotent().max_body(usize::MAX).ok("ItemSummary")
        .multipart("{workspace_id: uuid, title?: string, classification: Classification, language_hints?: string, source?: string, client_sha256?: string, options?: string, capture?: string, file: file}")
        .note("The fields must come before the file. options is JSON: {diarize, second_opinion, translate_to}. capture is JSON as in POST /uploads. Behind a proxy that limits bodies, use this only for files up to 90 MB and /uploads for larger ones."));
    api.post(
        "/items/url",
        create_from_url,
        doc(T, "Add a web page or file by its address").key("items:write").idempotent().body::<FromUrl>().ok("ItemSummary"),
    );
    api.get("/items/{id}", get, doc(T, "One item").key("items:read").ok("Item"));
    api.patch("/items/{id}", patch, doc(T, "Change title, classification, access or retention").key("items:write").body::<PatchItem>().ok("Item")
        .note("What is left out stays as it is. Operators may raise the classification, also of a certified item. Lowering it needs a workspace admin and a reason. Changing restricted (named people only), legal_hold or retention_until needs a workspace admin. API keys cannot change legal_hold."));
    api.put("/items/{id}/acl", put_acl, doc(T, "Who may open an item that is for named people only").body::<Acl>().ok("Item"));
    api.put(
        "/items/{id}/speakers",
        put_speakers,
        doc(T, "Name the speakers")
            .body::<Vec<SpeakerIn>>()
            .ok("Item")
            .note("Takes labels that the item has; it adds and renames none. Names are encrypted, and every earlier name is kept."),
    );
    api.get("/items/{id}/media", media, doc(T, "Playback version, with byte ranges").key("items:read").file("application/octet-stream"));
    api.get("/items/{id}/original", original, doc(T, "Download the original file").key("items:read").file("application/octet-stream"));
    api.get("/items/{id}/waveform", waveform, doc(T, "Loudness over time").key("items:read").ok("{peaks: [number], step_ms: number}"));
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    workspace_id: Option<Uuid>,
    department_id: Option<Uuid>,
    kind: Option<String>,
    status: Option<String>,
    classification: Option<String>,
    batch_id: Option<Uuid>,
    /// Refused, so that nobody believes that the answer was filtered.
    #[schemars(skip)]
    q: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}
async fn list(ctx: Ctx, Q(q): Q<ListQuery>) -> Result<Json<Value>> {
    if q.q.is_some() {
        return Err(AppError::invalid("Search words do not belong in an address. Use POST /search."));
    }
    let page = Page::new(q.cursor.as_deref(), q.limit)?;
    let mut tx = ctx.tx().await?;
    if let Some(w) = q.workspace_id {
        authz::workspace(&mut tx, &ctx.access, w, Role::Viewer).await?;
    }
    let v = authz::visible(&mut tx, &ctx.access).await?;
    let sql = format!(
        "SELECT i.* FROM items i WHERE {VISIBLE} AND (i.created_at, i.id) < ($4, $5) AND ($6::uuid IS NULL OR i.workspace_id = $6)
           AND ($7::uuid IS NULL OR i.department_id = $7) AND ($8::text IS NULL OR i.kind = $8) AND ($9::text IS NULL OR i.status = $9)
           AND ($10::text IS NULL OR i.classification = $10)
           AND ($12::uuid IS NULL OR i.id IN (SELECT item_id FROM batch_files WHERE batch_id = $12)) ORDER BY i.created_at DESC, i.id DESC LIMIT $11"
    );
    let rows: Vec<ItemRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(&v.workspaces)
        .bind(&v.admin)
        .bind(v.user_id)
        .bind(page.before)
        .bind(page.before_id)
        .bind(q.workspace_id)
        .bind(q.department_id)
        .bind(&q.kind)
        .bind(&q.status)
        .bind(&q.classification)
        .bind(page.limit)
        .bind(q.batch_id)
        .fetch_all(&mut *tx)
        .await?;
    let next = page.next(&rows.iter().map(|r| (r.created_at, r.id)).collect::<Vec<_>>());
    Ok(Json(json!({"items": content::summaries(&mut tx, &ctx.state, &rows).await?, "next": next})))
}

#[derive(Serialize, Deserialize, Clone, JsonSchema)]
pub struct ItemOptions {
    #[serde(default = "yes")]
    pub diarize: bool,
    pub second_opinion: Option<bool>,
    #[serde(default)]
    pub translate_to: Vec<String>,
}
fn yes() -> bool {
    true
}
impl Default for ItemOptions {
    fn default() -> Self {
        Self { diarize: true, second_opinion: None, translate_to: vec![] }
    }
}

/// What a person says about a new item, checked.
#[derive(Clone)]
pub struct NewItem {
    pub kind: &'static str,
    pub mime: String,
    pub filename: String,
    pub title: String,
    pub url: Option<String>,
    pub classification: Classification,
    pub language_hints: Vec<String>,
    pub options: ItemOptions,
    pub source: String,
    pub capture: Option<Capture>,
}
pub fn check_hints(hints: &[String]) -> Result<Vec<String>> {
    let mut out = vec![];
    for h in hints.iter().map(|h| h.trim()).filter(|h| !h.is_empty()) {
        out.push(check_language(h)?);
    }
    if out.len() > 8 {
        return Err(AppError::invalid("Choose at most 8 languages."));
    }
    out.dedup();
    Ok(out)
}
pub fn check_options(o: &ItemOptions) -> Result<()> {
    if o.translate_to.len() > 8 {
        return Err(AppError::invalid("Choose at most 8 languages to translate into."));
    }
    o.translate_to.iter().try_for_each(|l| check_language(l).map(|_| ()))
}
pub fn check_source(source: Option<String>) -> Result<String> {
    match source.as_deref() {
        None | Some("upload") => Ok("upload".into()),
        Some("recording") => Ok("recording".into()),
        Some(_) => Err(AppError::invalid("source must be upload or recording.")),
    }
}
pub fn check_sha256(sha: Option<String>) -> Result<Option<String>> {
    let sha = sha.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    match &sha {
        Some(s) if s.len() != 64 || !s.chars().all(|c| c.is_ascii_hexdigit()) => {
            Err(AppError::invalid("client_sha256 must be 64 hexadecimal characters."))
        }
        _ => Ok(sha),
    }
}
pub fn hash_mismatch() -> AppError {
    AppError::bad("hash_mismatch", "The file that arrived is not the file that was sent. Please upload it again.")
}

/// A workspace that takes new items.
pub async fn open_workspace(tx: &mut Tx, access: &Access, id: Uuid) -> Result<WorkspaceRow> {
    let (workspace, _) = authz::workspace(tx, access, id, Role::Operator).await?;
    if workspace.closed {
        return Err(AppError::conflict("workspace_closed", "This workspace is closed."));
    }
    Ok(workspace)
}

/// Creates the row and its key. The original may still have to be stored under `original`. Returns with it what the log says
/// about the report of the recording device.
#[expect(clippy::too_many_arguments)]
pub async fn insert(
    tx: &mut Tx,
    ctx_user: Uuid,
    state: &AppState,
    w: &WorkspaceRow,
    new: &NewItem,
    original: Uuid,
    size: u64,
    sha256: &str,
) -> Result<(ItemRow, Option<Value>)> {
    let settings: DepartmentSettings = crate::settings::department(tx, w.department_id).await?;
    let key = ItemKey { item: Uuid::new_v4(), key: DataKey::random() };
    let id = key.item;
    let parent = keys::department(tx, state, w.department_id).await?;
    let options = json!({"diarize": new.options.diarize, "second_opinion": new.options.second_opinion.unwrap_or(settings.second_opinion),
        "translate_to": new.options.translate_to});
    let row: ItemRow = sqlx::query_as(
        "INSERT INTO items (id, department_id, workspace_id, kind, wrapped_key, title_sealed, filename_sealed, url_sealed, mime, size, sha256, source,
           classification, status, options, language_hints, original_blob_id, retention_until, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,'uploaded',$14,$15,$16, now() + make_interval(days => $17), $18) RETURNING *",
    )
    .bind(id)
    .bind(w.department_id)
    .bind(w.id)
    .bind(new.kind)
    .bind(keys::wrap_item(&parent, id, &key.key)?)
    .bind(key.seal("items", "title", id, &new.title)?)
    .bind(key.seal("items", "filename", id, &new.filename)?)
    .bind(new.url.as_ref().map(|u| key.seal("items", "url", id, u)).transpose()?)
    .bind(&new.mime)
    .bind(size as i64)
    .bind(sha256)
    .bind(&new.source)
    .bind(new.classification.as_str())
    .bind(options)
    .bind(&new.language_hints)
    .bind(original)
    .bind(settings.retention_days)
    .bind(ctx_user)
    .fetch_one(&mut **tx)
    .await?;
    let capture = match &new.capture {
        Some(c) => Some(c.store(tx, state, w.department_id, id).await?),
        None => None,
    };
    crate::content::search::refresh(tx, &key, None).await?;
    records::watch_new(tx, key);
    tx.emit(LiveEvent::Item { id, by: None });
    Ok((row, capture))
}

/// Creates an item whose original is already stored, and queues its processing.
async fn add(tx: &mut Tx, ctx: &Ctx, workspace: Uuid, new: &NewItem, blob: &NewBlob, first: Option<&str>) -> Result<Value> {
    let w = open_workspace(tx, &ctx.access, workspace).await?;
    let (row, capture) = insert(tx, ctx.user_id(), &ctx.state, &w, new, blob.id, blob.size, &blob.sha256).await?;
    let owner = Owner { department: Some(row.department_id), item: Some(row.id), job: None };
    blob::insert(tx, &ctx.state, owner, blob, "original", &new.filename, &new.mime).await?;
    jobs::enqueue_ingest(tx, &row, Some(ctx.user_id()), true).await?;
    let mut entry = json!({"sha256": row.sha256, "size": row.size, "kind": row.kind, "source": new.source, "classification": row.classification, "workspace_id": w.id});
    if let Some(c) = capture {
        entry["capture"] = c;
    }
    if matches!(new.kind, "audio" | "video") {
        let sent = Sent { department: row.department_id, upload: None, whole_sha256: Some(&blob.sha256), first_sha256: first };
        capture::compare(tx, &ctx.state, &sent, new.capture.as_ref(), row.id).await?;
        capture::remember(tx, &ctx.state, &sent, new.capture.as_ref()).await?;
    }
    tx.audit(Some(row.department_id), "item.created", ("item", row.id), entry);
    content::summary(tx, &ctx.state, &row).await
}

async fn existing(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<Json<Value>> {
    let (row, _) = authz::item(tx, &ctx.access, id, Role::Viewer).await?;
    Ok(Json(content::summary(tx, &ctx.state, &row).await?))
}

fn upload_error(e: MultipartError) -> AppError {
    match e.status() {
        StatusCode::PAYLOAD_TOO_LARGE => too_large(),
        _ => AppError::bad("upload_interrupted", "The upload was interrupted or is not a valid form."),
    }
}
pub fn too_large() -> AppError {
    AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "This file is larger than this server allows.")
}

/// The form before the file. Whatever is wrong with it is said before the file is read.
pub const FORM_LIMIT: u64 = 1024 * 1024;

/// Reads a text field and stops as soon as it is too long.
async fn text_field(mut field: axum::extract::multipart::Field<'_>, max: usize) -> Result<String> {
    let bad = || AppError::invalid("The form has too many or too long fields.");
    let mut out = vec![];
    while let Some(chunk) = field.chunk().await.map_err(upload_error)? {
        if out.len() + chunk.len() > max {
            return Err(bad());
        }
        out.extend_from_slice(&chunk);
    }
    String::from_utf8(out).map_err(|_| bad())
}

/// The form of a request whose body may have `allowed` bytes. The number can be raised while it is read.
pub async fn bounded_form(request: Request, allowed: Arc<AtomicU64>) -> Result<Multipart> {
    let (parts, body) = request.into_parts();
    let mut read = 0;
    let body = body.into_data_stream().map(move |chunk| {
        let chunk = chunk.map_err(std::io::Error::other)?;
        read += chunk.len() as u64;
        if read > allowed.load(Ordering::Relaxed) { Err(std::io::Error::other("too much")) } else { Ok(chunk) }
    });
    Multipart::from_request(Request::from_parts(parts, axum::body::Body::from_stream(body)), &())
        .await
        .map_err(|_| AppError::invalid("The request must be a form with a file."))
}

async fn create(ctx: Ctx, headers: HeaderMap, request: Request) -> Result<Json<Value>> {
    let allowed = Arc::new(AtomicU64::new(FORM_LIMIT));
    let length = headers.get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).unwrap_or(0);
    if length > ctx.state.cfg.max_upload_bytes.saturating_add(FORM_LIMIT) {
        return Err(too_large());
    }
    let mut form = bounded_form(request, allowed.clone()).await?;
    let mut fields = std::collections::BTreeMap::<String, String>::new();
    let mut part = loop {
        let field = form.next_field().await.map_err(upload_error)?.ok_or_else(|| AppError::invalid("The file is missing."))?;
        let name = field.name().unwrap_or("").to_owned();
        if name == "file" {
            break field;
        }
        if fields.len() >= 20 {
            return Err(AppError::invalid("The form has too many or too long fields."));
        }
        // A report with the most stretches allowed needs more room than what people type.
        let max = if name == "capture" { 200_000 } else { 10_000 };
        fields.insert(name, text_field(field, max).await?);
    };
    let filename = files::clean_filename(part.file_name().unwrap_or(""))?;
    let take = |k: &str| fields.get(k).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    let workspace: Uuid = take("workspace_id")
        .and_then(|w| w.parse().ok())
        .ok_or_else(|| AppError::invalid("workspace_id is missing. Fields must come before the file."))?;
    let source = check_source(take("source"))?;
    let (kind, mime) = files::classify(&filename, source == "recording")?;
    let options: ItemOptions = match take("options") {
        Some(o) => serde_json::from_str(&o).map_err(|_| AppError::invalid("options is not valid JSON."))?,
        None => ItemOptions::default(),
    };
    check_options(&options)?;
    let capture = match take("capture") {
        Some(c) => Some(
            serde_json::from_str(&c)
                .map_err(|_| AppError::invalid("capture is not valid JSON or has fields or codes that do not exist."))?,
        ),
        None => None,
    };
    let expected = check_sha256(take("client_sha256"))?;
    let new = NewItem {
        kind,
        mime: mime.into(),
        title: require_text(&take("title").unwrap_or_else(|| files::default_title(&filename)), "The title", 300)?,
        url: None,
        classification: take("classification").ok_or_else(|| AppError::invalid("classification is missing."))?.parse()?,
        language_hints: check_hints(&take("language_hints").unwrap_or_default().split(',').map(str::to_owned).collect::<Vec<_>>())?,
        options,
        source,
        filename,
        capture: Capture::accept(capture, kind)?,
    };
    let once = Once::new(&headers, "items", &(&fields, &new.filename))?;
    let mut tx = ctx.tx().await?;
    if let Some(id) = replayed(&mut tx, &ctx, &once).await? {
        return existing(&mut tx, &ctx, id).await;
    }
    open_workspace(&mut tx, &ctx.access, workspace).await?;
    drop(tx);
    require_space(&ctx.state, length)?;
    allowed.store(ctx.state.cfg.max_upload_bytes.saturating_add(FORM_LIMIT), Ordering::Relaxed);
    let mut writer = ctx.state.blobs.writer().await?;
    // The hash of what would be the first part of an upload in parts, to know the same recording again.
    let (mut first, mut left) = (Sha256::new(), PART_SIZE as usize);
    while let Some(chunk) = part.chunk().await.map_err(upload_error)? {
        let head = &chunk[..chunk.len().min(left)];
        first.update(head);
        left -= head.len();
        writer.write(&chunk).await?;
        if writer.size() > ctx.state.cfg.max_upload_bytes {
            return Err(too_large());
        }
    }
    if writer.size() == 0 {
        return Err(AppError::invalid("The file is empty."));
    }
    let blob = writer.finish().await?;
    if expected.is_some_and(|e| e != blob.sha256) {
        return Err(hash_mismatch());
    }
    store(&ctx, workspace, &new, blob, Some(&hex(&first.finalize())), &once).await
}

/// Access is checked again here, because an upload can take long enough for it to change.
async fn store(ctx: &Ctx, workspace: Uuid, new: &NewItem, blob: NewBlob, first: Option<&str>, once: &Option<Once>) -> Result<Json<Value>> {
    let mut conn = ctx.state.db.acquire().await?;
    let access = Access::load(&mut conn, ctx.user_id(), ctx.access.service).await?;
    drop(conn);
    let mut tx = ctx.tx().await?;
    authz::workspace(&mut tx, &access, workspace, Role::Operator).await?;
    let v = add(&mut tx, ctx, workspace, new, &blob, first).await?;
    let id = v["id"].as_str().and_then(|s| s.parse().ok()).unwrap_or_default();
    remember(&mut tx, ctx, once, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

const URL_LIMIT: u64 = 20 * 1024 * 1024;

#[derive(Deserialize, Serialize, JsonSchema)]
struct FromUrl {
    workspace_id: Uuid,
    url: String,
    classification: Classification,
    title: Option<String>,
}
async fn create_from_url(ctx: Ctx, headers: HeaderMap, Body(b): Body<FromUrl>) -> Result<Json<Value>> {
    ctx.state.limits.take(&format!("url:{}", ctx.user_id()), 10.0, 10.0)?;
    let once = Once::new(&headers, "items_url", &b)?;
    let mut tx = ctx.tx().await?;
    if let Some(id) = replayed(&mut tx, &ctx, &once).await? {
        return existing(&mut tx, &ctx, id).await;
    }
    let w = open_workspace(&mut tx, &ctx.access, b.workspace_id).await?;
    let hosts = crate::settings::department(&mut tx, w.department_id).await?.url_import_hosts;
    drop(tx);
    require_space(&ctx.state, URL_LIMIT)?;
    let (blob, url, content_type) = tokio::time::timeout(std::time::Duration::from_secs(25), fetch(&ctx, &b.url, &hosts))
        .await
        .map_err(|_| AppError::bad("address_slow", "That address took too long to answer."))??;
    let last = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
    let mime = content_type.split(';').next().unwrap_or("").trim().to_lowercase();
    // A link to a known file type is treated as that file; anything else must be a web page.
    let (kind, mime, filename) = match files::classify(last, false) {
        Ok((kind, known)) if known != "text/html" => (kind, known.to_owned(), files::clean_filename(last)?),
        _ if mime == "text/html" || mime == "application/xhtml+xml" => ("web", content_type.clone(), "page.html".to_owned()),
        _ if mime == "application/pdf" => ("document", mime.clone(), "document.pdf".to_owned()),
        _ => {
            return Err(AppError::bad("unsupported_type", "Echoes cannot read what is at that address."));
        }
    };
    let new = NewItem {
        kind,
        mime,
        title: b.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(url.as_str()).chars().take(300).collect(),
        filename,
        url: Some(url.to_string()),
        classification: b.classification,
        language_hints: vec![],
        options: ItemOptions::default(),
        source: "url".into(),
        capture: None,
    };
    store(&ctx, b.workspace_id, &new, blob, None, &once).await
}

async fn fetch(ctx: &Ctx, start: &str, hosts: &[String]) -> Result<(NewBlob, reqwest::Url, String)> {
    let local = ctx.state.cfg.test_allow_local_import;
    let reach = if local { Reach::Test } else { Reach::Public };
    let mut url = reqwest::Url::parse(start).map_err(|_| AppError::invalid("That is not a web address."))?;
    for _ in 0..5 {
        let host = url.host_str().unwrap_or("").to_lowercase();
        if (url.scheme() != "https" && !local) || !url.username().is_empty() || url.password().is_some() {
            return Err(AppError::bad("address_not_allowed", "The address must start with https:// and hold no user name."));
        }
        if !hosts.contains(&host) {
            return Err(AppError::denied(
                "host_not_allowed",
                "This department does not allow imports from that site. A department admin can add it.",
            ));
        }
        let client = netguard::client_for(&ctx.state.cfg, &url, reach).await?;
        let response =
            client.get(url.clone()).send().await.map_err(|_| AppError::bad("address_unreachable", "That address could not be reached."))?;
        if response.status().is_redirection() {
            let next = response.headers().get("location").and_then(|l| l.to_str().ok()).and_then(|l| url.join(l).ok());
            url = next.ok_or_else(|| AppError::bad("address_unreachable", "That address redirects to nowhere."))?;
            continue;
        }
        if !response.status().is_success() {
            return Err(AppError::bad("address_refused", format!("The site answered with status {}.", response.status().as_u16())));
        }
        let content_type = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
        let mut writer = ctx.state.blobs.writer().await?;
        let mut body = response.bytes_stream();
        while let Some(chunk) = body.next().await {
            writer.write(&chunk.map_err(|_| AppError::bad("address_unreachable", "The download was interrupted."))?).await?;
            if writer.size() > URL_LIMIT {
                return Err(AppError::bad("too_large", "What is at that address is larger than 20 MB."));
            }
        }
        return Ok((writer.finish().await?, url, content_type));
    }
    Err(AppError::bad("address_unreachable", "That address redirects too often."))
}

pub async fn detail(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<Value> {
    let (row, role) = authz::item(tx, &ctx.access, id, Role::Viewer).await?;
    content::detail(tx, &ctx.state, &row, role, &ctx.access).await
}

/// Audits that someone looked at a part of an item, once in five minutes.
pub fn viewed(tx: &mut Tx, ctx: &Ctx, row: &ItemRow, action: &'static str) {
    if ctx.state.first_view(ctx.user_id(), format!("{action}:{}", row.id)) {
        tx.audit(Some(row.department_id), action, ("item", row.id), json!({}));
    }
}

async fn get(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, role) = authz::item(&mut tx, &ctx.access, id, Role::Viewer).await?;
    let v = content::detail(&mut tx, &ctx.state, &row, role, &ctx.access).await?;
    viewed(&mut tx, &ctx, &row, "item.view");
    tx.commit().await?;
    Ok(Json(v))
}

/// Tells a field that is null from one that is missing.
pub fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Deserialize, JsonSchema)]
struct PatchItem {
    title: Option<String>,
    classification: Option<Classification>,
    restricted: Option<bool>,
    legal_hold: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<String>")]
    retention_until: Option<Option<String>>,
    /// Goes into the audit log.
    reason: Option<String>,
}
async fn patch(ctx: Ctx, Id(id): Id, Body(b): Body<PatchItem>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, role) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Operator).await?;
    row.require_live()?;
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    let old: Classification = row.classification.parse()?;
    // Only what differs is a change. The page may send back what it was given.
    let title = b.title.as_deref().map(|t| require_text(t, "The title", 300)).transpose()?;
    let shown = content::title(Some(&key), &row)?;
    let title = title.filter(|t| *t != shown);
    let classification = b.classification.filter(|c| *c != old);
    let restricted = b.restricted.filter(|r| *r != row.restricted);
    let legal_hold = b.legal_hold.filter(|h| *h != row.legal_hold);
    let retention = match &b.retention_until {
        Some(Some(t)) => Some(Some(parse_time(t, true)?)),
        Some(None) => Some(None),
        None => None,
    };
    let retention = retention.filter(|r| *r != row.retention_until);
    let lowers = classification.is_some_and(|c| c < old);
    if (lowers || restricted.is_some() || legal_hold.is_some() || retention.is_some()) && role < Role::Admin {
        return Err(AppError::forbidden("Only a workspace admin can lower the classification or change access, legal hold or retention."));
    }
    if legal_hold.is_some() && ctx.key_id.is_some() {
        return Err(AppError::forbidden("API keys cannot place or lift a legal hold."));
    }
    let note = b.reason.as_deref().filter(|r| !r.trim().is_empty()).map(|r| reason(r, 1)).transpose()?;
    let shortens = retention.is_some_and(|new| row.retention_until.is_some_and(|old| new.is_none_or(|new| new < old)));
    let why = match () {
        _ if lowers => Some("Give a reason for lowering the classification."),
        _ if legal_hold == Some(false) => Some("Give a reason for lifting the legal hold."),
        _ if shortens => Some("Give a reason for removing the retention date or bringing it forward."),
        _ => None,
    };
    if let Some(why) = why.filter(|_| note.is_none()) {
        return Err(AppError::invalid(why));
    }
    if title.is_some() && row.status == "certified" {
        return Err(AppError::conflict("item_certified", "This item is certified. Reopen it before changing it."));
    }
    let mut changes = serde_json::Map::new();
    if let Some(title) = &title {
        sqlx::query("UPDATE items SET title_sealed = $2 WHERE id = $1")
            .bind(id)
            .bind(key.seal("items", "title", id, title)?)
            .execute(&mut *tx)
            .await?;
        crate::content::search::refresh(&mut tx, &key, None).await?;
        changes.insert("title".into(), "changed".into());
    }
    if let Some(c) = classification {
        changes.insert("classification".into(), json!([old, c]));
    }
    if let Some(r) = restricted {
        changes.insert("restricted".into(), json!([row.restricted, r]));
    }
    if let Some(h) = legal_hold {
        changes.insert("legal_hold".into(), json!([row.legal_hold, h]));
    }
    if let Some(r) = retention {
        changes.insert("retention_until".into(), json!([crate::util::text_opt(row.retention_until), crate::util::text_opt(r)]));
    }
    if changes.is_empty() {
        return Ok(Json(self::detail(&mut tx, &ctx, id).await?));
    }
    sqlx::query(
        "UPDATE items SET classification = coalesce($2, classification), restricted = coalesce($3, restricted), legal_hold = coalesce($4, legal_hold),
           retention_until = CASE WHEN $5 THEN $6 ELSE retention_until END WHERE id = $1",
    )
    .bind(id)
    .bind(classification.map(Classification::as_str))
    .bind(restricted)
    .bind(legal_hold)
    .bind(retention.is_some())
    .bind(retention.flatten())
    .execute(&mut *tx)
    .await?;
    let mut detail = json!({"changes": changes});
    if let Some(note) = note {
        detail["reason"] = note.into();
    }
    tx.audit(Some(row.department_id), "item.updated", ("item", id), detail);
    tx.emit(LiveEvent::Item { id, by: Some(ctx.user_id()) });
    let v = self::detail(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct Acl {
    user_ids: Vec<Uuid>,
}
async fn put_acl(ctx: Ctx, Id(id): Id, Body(b): Body<Acl>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Admin).await?;
    row.require_live()?;
    let users: HashSet<Uuid> = b.user_ids.into_iter().collect();
    if users.len() > 500 {
        return Err(AppError::invalid("The list is too long."));
    }
    for user in &users {
        // The list narrows access; it cannot let in someone who has none to the workspace.
        let theirs = Access::load(&mut tx, *user, false).await?;
        if authz::workspace(&mut tx, &theirs, row.workspace_id, Role::Viewer).await.is_err() {
            return Err(AppError::bad("no_workspace_access", "Everyone on the list must have access to the workspace first."));
        }
    }
    sqlx::query("DELETE FROM item_acl WHERE item_id = $1").bind(id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO item_acl (item_id, department_id, user_id) SELECT $1, $2, unnest($3::uuid[])")
        .bind(id)
        .bind(row.department_id)
        .bind(users.iter().copied().collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
    tx.audit(Some(row.department_id), "item.access_changed", ("item", id), json!({"user_ids": users}));
    tx.emit(LiveEvent::Item { id, by: Some(ctx.user_id()) });
    let v = detail(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct SpeakerIn {
    label: String,
    name: Option<String>,
    role: Option<String>,
    /// revision in Item.speakers, as the person saw it.
    expected_revision: i32,
}
async fn put_speakers(ctx: Ctx, Id(id): Id, Body(b): Body<Vec<SpeakerIn>>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Operator).await?;
    row.require_editable()?;
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    let known: HashMap<String, Value> =
        content::speakers(&mut tx, &key).await?.into_iter().map(|s| (s["label"].as_str().unwrap_or("").to_owned(), s)).collect();
    let numbers = seen::speakers(&mut tx, id).await?;
    let mut changes = vec![];
    for s in &b {
        if s.role.as_deref().is_some_and(|r| !["officer", "witness", "interpreter", "other"].contains(&r)) {
            return Err(AppError::invalid("Unknown speaker role."));
        }
        let name =
            s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(|n| require_text(n, "A speaker name", 120)).transpose()?;
        let before = known.get(&s.label).ok_or_else(|| AppError::invalid("There is no speaker with that label."))?;
        if before["name"].as_str() == name.as_deref() && before["role"].as_str() == s.role.as_deref() {
            continue;
        }
        if numbers.get(&s.label) != Some(&s.expected_revision) {
            return Err(seen::speaker_changed());
        }
        let seal = |table: &str, row: String| name.as_deref().map(|n| key.seal(table, "name", row, n)).transpose();
        sqlx::query("UPDATE speakers SET name_sealed = $3, role = $4 WHERE item_id = $1 AND label = $2")
            .bind(id)
            .bind(&s.label)
            .bind(seal("speakers", format!("{id}:{}", s.label))?)
            .bind(&s.role)
            .execute(&mut *tx)
            .await?;
        let change = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO speaker_changes (id, department_id, item_id, generation, label, name_sealed, role, author_id) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
        )
        .bind(change)
        .bind(row.department_id)
        .bind(id)
        .bind(row.generation)
        .bind(&s.label)
        .bind(seal("speaker_changes", change.to_string())?)
        .bind(&s.role)
        .bind(ctx.user_id())
        .execute(&mut *tx)
        .await?;
        changes.push(json!({"label": s.label, "role": {"from": before["role"], "to": s.role},
            "name_before_hmac_sha256": before["name"].as_str().map(|n| key.digest(n)), "name_after_hmac_sha256": name.as_deref().map(|n| key.digest(n))}));
    }
    if !changes.is_empty() {
        sqlx::query("UPDATE items SET last_edited_by = $2, transcript_version = transcript_version + 1 WHERE id = $1")
            .bind(id)
            .bind(ctx.user_id())
            .execute(&mut *tx)
            .await?;
        crate::content::search::refresh(&mut tx, &key, Some(&[])).await?;
        tx.audit(Some(row.department_id), "item.speakers_changed", ("item", id), json!({"speakers": changes}));
        tx.emit(LiveEvent::Item { id, by: Some(ctx.user_id()) });
    }
    let v = detail(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

async fn file(ctx: Ctx, id: Uuid, headers: HeaderMap, playback: bool) -> Result<Response> {
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item(&mut tx, &ctx.access, id, Role::Viewer).await?;
    row.require_live()?;
    let blob = match (playback, row.playback_blob_id) {
        (true, Some(b)) => b,
        // Images can be shown as they are. Anything else has no version for the browser.
        (true, None) if !["image/png", "image/jpeg", "image/webp"].contains(&row.mime.as_str()) => {
            return Err(AppError::not_found());
        }
        _ => row.original_blob_id,
    };
    let handle = blob::load(&mut tx, &ctx.state, blob).await?;
    if playback {
        viewed(&mut tx, &ctx, &row, "item.media_view");
    } else {
        viewed(&mut tx, &ctx, &row, "blob.download");
    }
    tx.commit().await?;
    files::send(&ctx.state, &headers, &handle, if playback { Show::Inline } else { Show::Download })
}
async fn media(ctx: Ctx, Id(id): Id, headers: HeaderMap) -> Result<Response> {
    file(ctx, id, headers, true).await
}
async fn original(ctx: Ctx, Id(id): Id, headers: HeaderMap) -> Result<Response> {
    file(ctx, id, headers, false).await
}

async fn waveform(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item(&mut tx, &ctx.access, id, Role::Viewer).await?;
    row.require_live()?;
    let sealed = row.waveform_sealed.as_deref().ok_or_else(AppError::not_found)?;
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    Ok(Json(key.open_json("items", "waveform", id, sealed)?))
}
