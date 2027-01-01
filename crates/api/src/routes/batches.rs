//! Batches: a list of files that belong together. Each file becomes an ordinary item. What has become of a file is read from
//! its item and the last job that reads it, and is stored nowhere. See CONTRACT section 40.

use super::files::classify;
use super::items::{ItemOptions, check_hints, check_options, check_sha256, open_workspace, too_large};
use super::uploads::{self, Begin};
use crate::api::{Api, doc};
use crate::authz::{self, Classification, ItemRow, Role, VISIBLE, WorkspaceRow};
use crate::content::{self, ItemKey, Keyring};
use crate::crypto::{DataKey, canonical, place};
use crate::ctx::Ctx;
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::jobs::queue::{self, BATCH, URGENT};
use crate::metrics::require_space;
use crate::state::AppState;
use crate::util::{Body, Id, Ids, Page, People, Q, error_value, now, require_text, start_of_today, text, text_opt};
use crate::{jobs, keys, webhooks};
use axum::Json;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, FromRow, PgConnection};
use std::collections::HashMap;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const MAX_FILES: usize = 1000;
/// Unfinished batches of one person or service account.
const MAX_OPEN: i64 = 50;
const STATES: [&str; 7] = ["missing", "received", "working", "ready", "failed", "stopped", "disposed"];
/// Reasons for a failure that only the file itself can mend.
const SEND_AGAIN: &str = "coalesce(i.status = 'failed' AND i.error_code IN ('hash_mismatch', 'upload_damaged'), false)";
/// What has become of file `f` of batch `b`, from its item `i` and the last job `j` that reads it.
const STATE: &str = "CASE WHEN f.item_id IS NULL THEN CASE WHEN b.stopped_at IS NULL THEN 'missing' ELSE 'stopped' END
    WHEN i.status = 'disposed' THEN 'disposed' WHEN i.generation > 0 THEN 'ready'
    WHEN i.status = 'failed' THEN CASE WHEN i.error_code = 'cancelled' THEN 'stopped' ELSE 'failed' END
    WHEN j.status = 'running' THEN 'working' ELSE 'received' END";
const FILES: &str = "batch_files f JOIN batches b ON b.id = f.batch_id LEFT JOIN items i ON i.id = f.item_id
    LEFT JOIN LATERAL (SELECT id, status, stage, progress FROM jobs WHERE item_id = i.id AND kind LIKE 'ingest%' ORDER BY created_at DESC LIMIT 1) j ON true";

pub fn routes(api: &mut Api) {
    const T: &str = "Batches";
    api.post(
        "/batches",
        create,
        doc(T, "Announce a batch of up to 1,000 files").key("items:write").body::<NewBatch>().max_body(8 * 1024 * 1024).ok("Batch")
            .note("The files are sent afterwards, each with POST /batches/{id}/files/{file_id}/upload. Everything in the list is checked before anything is stored, and an error names the file by its number. The same request with the same reference answers with the batch that exists; another request with that reference is refused with batch_conflict."),
    );
    api.get(
        "/batches",
        list,
        doc(T, "Batches of the workspaces that I may open, newest first")
            .key("items:read")
            .query::<ListQuery>()
            .ok("{items: [Batch], next: string?}")
            .note("unsent=true gives only those that I made and that still have a file which only I can send: it never arrived, or it arrived damaged. Stopped ones are among them."),
    );
    api.get("/batches/{id}", get, doc(T, "One batch: how far it is and what it costs").key("items:read").ok("Batch"));
    api.patch(
        "/batches/{id}",
        patch,
        doc(T, "Rename a batch, or let it go before others")
            .body::<PatchBatch>()
            .ok("Batch")
            .note("urgent needs a workspace admin, because the batch then goes before the work of others."),
    );
    api.get(
        "/batches/{id}/files",
        files,
        doc(T, "The files of a batch, in the order of its list").key("items:read").query::<FileQuery>().ok("{items: [BatchFile], next: string?}")
            .note("state is one of missing, received, working, ready, failed, stopped, disposed. At most 1000 at a time, 100 when nothing is said."),
    );
    api.get("/batches/{id}/files.csv", csv, doc(T, "The whole list as CSV").key("items:read").file("text/csv"));
    api.post(
        "/batches/{id}/files/{file_id}/upload",
        upload,
        doc(T, "Send a file of a batch").key("items:write").body::<Send>().ok("Upload | UploadDone")
            .note("Answers with the unfinished upload of this file when there is one. The parts go to PUT /uploads/{id}/parts/{n}; with the last one the upload completes itself. With another sha256 than that of the unfinished upload a new one begins, because the file has changed. Only whoever made the batch can send its files. Several senders at once share one upload."),
    );
    api.post("/batches/{id}/stop", stop, doc(T, "Stop what has not begun").ok("BatchDone"));
    api.post("/batches/{id}/retry", retry, doc(T, "Try again what failed, or what was stopped").body::<Again>().ok("BatchDone"));
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NewBatch {
    workspace_id: Uuid,
    name: String,
    /// The sender's own number for this batch, for sending the request again without harm.
    reference: Option<String>,
    classification: Classification,
    #[serde(default)]
    language_hints: Vec<String>,
    #[serde(default)]
    options: ItemOptions,
    files: Vec<NewFile>,
}
#[derive(Deserialize, Serialize, JsonSchema)]
struct NewFile {
    filename: String,
    size: i64,
    title: Option<String>,
    /// Left out: as for the batch.
    classification: Option<Classification>,
    language_hints: Option<Vec<String>>,
    /// What the sender calls it, for example its path.
    reference: Option<String>,
    sha256: Option<String>,
}
/// The names of a file.
#[derive(Deserialize, Serialize)]
pub struct Detail {
    pub filename: String,
    pub title: String,
    pub reference: Option<String>,
}
struct Checked {
    detail: Detail,
    size: i64,
    kind: &'static str,
    mime: &'static str,
    classification: Classification,
    language_hints: Vec<String>,
    sha256: Option<String>,
}

fn check(b: &NewBatch, f: &NewFile, max: u64) -> Result<Checked> {
    if f.size <= 0 {
        return Err(AppError::invalid("The file is empty."));
    }
    if f.size as u64 > max {
        return Err(too_large());
    }
    let filename = super::files::clean_filename(&f.filename)?;
    let (kind, mime) = classify(&filename, false)?;
    let title = f.title.as_deref().filter(|t| !t.trim().is_empty());
    let title = require_text(title.unwrap_or(&super::files::default_title(&filename)), "The title", 300)?;
    Ok(Checked {
        detail: Detail { filename, title, reference: reference(&f.reference)? },
        size: f.size,
        kind,
        mime,
        classification: f.classification.unwrap_or(b.classification),
        language_hints: check_hints(f.language_hints.as_ref().unwrap_or(&b.language_hints))?,
        sha256: check_sha256(f.sha256.clone())?,
    })
}
fn reference(given: &Option<String>) -> Result<Option<String>> {
    given.as_deref().filter(|r| !r.trim().is_empty()).map(|r| require_text(r, "The reference", 200)).transpose()
}

#[derive(FromRow)]
struct BatchRow {
    id: Uuid,
    department_id: Uuid,
    workspace_id: Uuid,
    name_sealed: Vec<u8>,
    request_digest: String,
    options: Value,
    urgent: bool,
    created_by: Uuid,
    created_at: OffsetDateTime,
    finished_at: Option<OffsetDateTime>,
    stopped_at: Option<OffsetDateTime>,
}
fn name_place(id: &str) -> crate::crypto::Place<'_> {
    place("batches", "name", id, None)
}

/// A batch is open to whoever may open its workspace.
async fn load(tx: &mut Tx, ctx: &Ctx, id: Uuid, need: Role) -> Result<(BatchRow, WorkspaceRow, Role)> {
    let row: Option<BatchRow> = sqlx::query_as("SELECT * FROM batches WHERE id = $1").bind(id).fetch_optional(&mut **tx).await?;
    let row = row.ok_or_else(AppError::not_found)?;
    let (workspace, role) = authz::workspace(tx, &ctx.access, row.workspace_id, need).await?;
    Ok((row, workspace, role))
}

/// Holds a batch. A statement that waits for a lock reads everything else as it was before the wait, so what is to be known
/// under the lock is read by another statement after it. The same goes for hold_file.
async fn hold(tx: &mut Tx, id: Uuid) -> Result<()> {
    sqlx::query("SELECT 1 FROM batches WHERE id = $1 FOR NO KEY UPDATE").bind(id).execute(&mut **tx).await?;
    Ok(())
}
/// Holds a file of a batch: whoever sends it, starts an upload for it or gives one up comes one after the other. Taken before
/// the lock on an upload, and that before the one on the batch.
pub async fn hold_file(tx: &mut Tx, file: Uuid) -> Result<()> {
    sqlx::query("SELECT 1 FROM batch_files WHERE id = $1 FOR UPDATE").bind(file).execute(&mut **tx).await?;
    Ok(())
}

async fn create(ctx: Ctx, Body(b): Body<NewBatch>) -> Result<Json<Value>> {
    let name = require_text(&b.name, "The name", 200)?;
    let own = reference(&b.reference)?;
    check_options(&b.options)?;
    if b.files.is_empty() || b.files.len() > MAX_FILES {
        return Err(AppError::invalid(format!("A batch has between 1 and {MAX_FILES} files.")));
    }
    let checked = |(n, f): (usize, &NewFile)| {
        check(&b, f, ctx.state.cfg.max_upload_bytes).map_err(|e| AppError {
            message: format!("File {}: {}", n + 1, e.message),
            file: Some(n as u16 + 1),
            ..e
        })
    };
    let list: Vec<Checked> = b.files.iter().enumerate().map(checked).collect::<Result<_>>()?;
    let mut tx = ctx.tx().await?;
    let (w, role) = authz::workspace(&mut tx, &ctx.access, b.workspace_id, Role::Operator).await?;
    let key = keys::department(&mut tx, &ctx.state, w.department_id).await?;
    let digest = |text: &str| key.derive("echoes:v1:batches").mac(text.as_bytes());
    let request = digest(&canonical(&serde_json::to_value(&b)?));
    let own = own.map(|r| digest(&r));
    // The same request twice at once makes one batch, and the last place is given once.
    sqlx::query("SELECT pg_advisory_xact_lock(21, hashtext($1))").bind(ctx.user_id().to_string()).execute(&mut *tx).await?;
    let known: Option<BatchRow> =
        sqlx::query_as("SELECT * FROM batches WHERE created_by = $1 AND workspace_id = $2 AND reference_digest = $3")
            .bind(ctx.user_id())
            .bind(w.id)
            .bind(&own)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(row) = known {
        if row.request_digest != request {
            return Err(AppError::conflict("batch_conflict", "This reference was used for a batch with other files or particulars."));
        }
        return Ok(Json(value(&mut tx, &ctx, &row, role).await?));
    }
    open_workspace(&mut tx, &ctx.access, w.id).await?;
    let size: i64 = list.iter().map(|f| f.size).sum();
    require_space(&ctx.state, size as u64)?;
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM batches WHERE created_by = $1 AND finished_at IS NULL")
        .bind(ctx.user_id())
        .fetch_one(&mut *tx)
        .await?;
    if open >= MAX_OPEN {
        return Err(AppError::conflict("too_many_batches", format!("You have {MAX_OPEN} unfinished batches. Finish or stop one first.")));
    }
    let id = Uuid::new_v4();
    let row: BatchRow = sqlx::query_as(
        "INSERT INTO batches (id, department_id, workspace_id, name_sealed, reference_digest, request_digest, options, created_by, key_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING *",
    )
    .bind(id)
    .bind(w.department_id)
    .bind(w.id)
    .bind(key.seal_str(name_place(&id.to_string()), &name)?)
    .bind(own)
    .bind(request)
    .bind(serde_json::to_value(&b.options)?)
    .bind(ctx.user_id())
    .bind(ctx.key_id)
    .fetch_one(&mut *tx)
    .await?;
    add_files(&mut tx, &key, &row, &list).await?;
    tx.audit(Some(w.department_id), "batch.created", ("batch", id), json!({"workspace_id": w.id, "files": list.len(), "size": size}));
    let v = value(&mut tx, &ctx, &row, role).await?;
    tx.commit().await?;
    Ok(Json(v))
}
async fn add_files(tx: &mut Tx, key: &DataKey, batch: &BatchRow, list: &[Checked]) -> Result<()> {
    let ids: Vec<Uuid> = list.iter().map(|_| Uuid::new_v4()).collect();
    let seal = |(id, f): (&Uuid, &Checked)| key.seal_json(place("batch_files", "detail", &id.to_string(), None), &f.detail);
    let details: Vec<Vec<u8>> = ids.iter().zip(list).map(seal).collect::<Result<_>>()?;
    let column = |f: fn(&Checked) -> String| list.iter().map(f).collect::<Vec<String>>();
    sqlx::query(
        "INSERT INTO batch_files (id, batch_id, department_id, n, size, kind, mime, classification, client_sha256, language_hints, detail_sealed)
         SELECT id, $1, $2, n, size, kind, mime, classification, sha256, string_to_array(hints, ','), detail
         FROM unnest($3::uuid[], $4::bigint[], $5::text[], $6::text[], $7::text[], $8::text[], $9::text[], $10::bytea[])
           WITH ORDINALITY x (id, size, kind, mime, classification, sha256, hints, detail, n)",
    )
    .bind(batch.id)
    .bind(batch.department_id)
    .bind(ids)
    .bind(list.iter().map(|f| f.size).collect::<Vec<_>>())
    .bind(column(|f| f.kind.into()))
    .bind(column(|f| f.mime.into()))
    .bind(column(|f| f.classification.as_str().into()))
    .bind(list.iter().map(|f| f.sha256.clone()).collect::<Vec<_>>())
    .bind(column(|f| f.language_hints.join(",")))
    .bind(details)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// What the files of a batch have come to.
#[derive(Default)]
struct Totals {
    counts: HashMap<String, i64>,
    size: i64,
    cost: f64,
    /// For recordings and for other files: bytes and cost of what was read, and bytes that are still to be read.
    sorts: [(i64, f64, i64); 2],
    /// Cost of what is over, however it ended.
    over: f64,
    /// Those of the failed ones that need the file again.
    send_again: i64,
}
impl Totals {
    fn of(&self, state: &str) -> i64 {
        self.counts.get(state).copied().unwrap_or(0)
    }
    fn open(&self) -> i64 {
        self.of("missing") + self.of("received") + self.of("working")
    }
    fn counts(&self) -> Value {
        STATES.iter().map(|s| (s.to_string(), json!(self.of(s)))).collect::<serde_json::Map<_, _>>().into()
    }
    /// What the whole may come to, by what a byte of the same sort has cost so far.
    fn estimate(&self) -> Option<f64> {
        let mut sum = self.over;
        for (read, cost, left) in self.sorts {
            if left > 0 {
                sum += cost / (read > 0).then_some(read as f64)? * left as f64;
            }
        }
        Some(sum.max(self.cost))
    }
}
async fn totals(conn: &mut PgConnection, batches: &[Uuid]) -> Result<HashMap<Uuid, Totals>> {
    let rows: Vec<(Uuid, String, bool, i64, i64, f64, i64)> = sqlx::query_as(AssertSqlSafe(format!(
        "WITH c AS (SELECT m.item_id, sum(m.cost_usd)::float8 AS cost FROM batch_files f JOIN model_call_log m ON m.item_id = f.item_id
           WHERE f.batch_id = ANY($1) GROUP BY 1)
         SELECT f.batch_id, {STATE} AS state, f.kind IN ('audio', 'video') AS sound, count(*), sum(f.size)::bigint, coalesce(sum(c.cost), 0)::float8,
                count(*) FILTER (WHERE {SEND_AGAIN})
         FROM {FILES} LEFT JOIN c ON c.item_id = f.item_id WHERE f.batch_id = ANY($1) GROUP BY 1, 2, 3"
    )))
    .bind(batches)
    .fetch_all(conn)
    .await?;
    let mut out: HashMap<Uuid, Totals> = HashMap::new();
    for (batch, state, sound, files, size, cost, send_again) in rows {
        let t = out.entry(batch).or_default();
        let sort = &mut t.sorts[sound as usize];
        match state.as_str() {
            "missing" | "received" | "working" => sort.2 += size,
            _ => t.over += cost,
        }
        if state == "ready" {
            sort.0 += size;
            sort.1 += cost;
        }
        t.size += size;
        t.cost += cost;
        t.send_again += send_again;
        *t.counts.entry(state).or_default() += files;
    }
    Ok(out)
}

async fn value(tx: &mut Tx, ctx: &Ctx, row: &BatchRow, role: Role) -> Result<Value> {
    Ok(values(tx, ctx, std::slice::from_ref(row), |_| Some(role)).await?.remove(0))
}
async fn values(tx: &mut Tx, ctx: &Ctx, rows: &[BatchRow], role: impl Fn(Uuid) -> Option<Role>) -> Result<Vec<Value>> {
    let mut totals = totals(tx, &rows.iter().map(|r| r.id).collect::<Vec<_>>()).await?;
    let people = People::load(tx, rows.iter().map(|r| Some(r.created_by))).await?;
    let waiting: Vec<(Uuid, Uuid, String, bool)> =
        sqlx::query_as("SELECT DISTINCT lane,department_id,coalesce(endpoint->>'url',''),coalesce((endpoint->>'local')::boolean,false) FROM jobs WHERE lane=ANY($1) AND status='queued'")
            .bind(rows.iter().map(|r| r.id).collect::<Vec<_>>())
            .fetch_all(&mut **tx)
            .await?;
    let paid: Vec<_> = waiting.iter().filter(|row| !row.3).map(|row| row.1).collect();
    let capped = queue::at_their_limit(tx, &paid).await?;
    let mut ring = Keyring::new(&ctx.state);
    let mut out = vec![];
    for r in rows {
        let t = totals.remove(&r.id).unwrap_or_default();
        let key = ring.department(tx, r.department_id).await?;
        let mut waits = Value::Null;
        for (_, d, url, local) in waiting.iter().filter(|(lane, ..)| *lane == r.id) {
            if !local && capped.contains(d) {
                waits = json!({"reason":"cost_cap","until":text(start_of_today()+Duration::days(1))});
            } else if let Some(p) = queue::provider_pause(&ctx.state, url) {
                waits = json!({"reason":"provider","until":text(now()+p)});
            } else {
                waits = Value::Null;
                break;
            }
        }
        out.push(json!({
            "id": r.id, "workspace_id": r.workspace_id, "department_id": r.department_id, "name": key.open_str(name_place(&r.id.to_string()), &r.name_sealed)?,
            "urgent": r.urgent, "created_by": people.get(Some(r.created_by)), "created_at": text(r.created_at), "finished_at": text_opt(r.finished_at),
            "stopped_at": text_opt(r.stopped_at), "files": t.counts.values().sum::<i64>(), "size": t.size, "counts": t.counts(), "send_again": t.send_again, "cost_usd": t.cost,
            "estimate_usd": t.estimate(), "waits": waits, "can_send": r.created_by == ctx.user_id(), "my_role": role(r.workspace_id),
        }));
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    workspace_id: Option<Uuid>,
    department_id: Option<Uuid>,
    unsent: Option<bool>,
    cursor: Option<String>,
    limit: Option<i64>,
}
async fn list(ctx: Ctx, Q(q): Q<ListQuery>) -> Result<Json<Value>> {
    let page = Page::new(q.cursor.as_deref(), q.limit)?;
    let mut tx = ctx.tx().await?;
    if let Some(w) = q.workspace_id {
        authz::workspace(&mut tx, &ctx.access, w, Role::Viewer).await?;
    }
    let roles: HashMap<Uuid, Role> = authz::workspaces(&mut tx, &ctx.access).await?.into_iter().map(|(w, r)| (w.id, r)).collect();
    let rows: Vec<BatchRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT * FROM batches b WHERE workspace_id = ANY($1) AND (created_at, id) < ($2, $3) AND ($4::uuid IS NULL OR workspace_id = $4)
           AND ($5::uuid IS NULL OR department_id = $5)
           AND ($7::uuid IS NULL OR (created_by = $7 AND EXISTS (SELECT 1 FROM batch_files f LEFT JOIN items i ON i.id = f.item_id
             WHERE f.batch_id = b.id AND (f.item_id IS NULL OR {SEND_AGAIN}))))
         ORDER BY created_at DESC, id DESC LIMIT $6"
    )))
    .bind(roles.keys().copied().collect::<Vec<_>>())
    .bind(page.before)
    .bind(page.before_id)
    .bind(q.workspace_id)
    .bind(q.department_id)
    .bind(page.limit)
    .bind(q.unsent.filter(|u| *u).map(|_| ctx.user_id()))
    .fetch_all(&mut *tx)
    .await?;
    let next = page.next(&rows.iter().map(|r| (r.created_at, r.id)).collect::<Vec<_>>());
    Ok(Json(json!({"items": values(&mut tx, &ctx, &rows, |w| roles.get(&w).copied()).await?, "next": next})))
}
async fn get(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _, role) = load(&mut tx, &ctx, id, Role::Viewer).await?;
    Ok(Json(value(&mut tx, &ctx, &row, role).await?))
}

#[derive(Deserialize, JsonSchema)]
struct PatchBatch {
    name: Option<String>,
    urgent: Option<bool>,
}
async fn patch(ctx: Ctx, Id(id): Id, Body(b): Body<PatchBatch>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    load(&mut tx, &ctx, id, if b.urgent.is_some() { Role::Admin } else { Role::Operator }).await?;
    hold(&mut tx, id).await?;
    let (row, w, _) = load(&mut tx, &ctx, id, Role::Operator).await?;
    let mut changes = json!({});
    if let Some(name) = &b.name {
        let key = keys::department(&mut tx, &ctx.state, w.department_id).await?;
        let sealed = key.seal_str(name_place(&id.to_string()), &require_text(name, "The name", 200)?)?;
        sqlx::query("UPDATE batches SET name_sealed = $2 WHERE id = $1").bind(id).bind(sealed).execute(&mut *tx).await?;
        changes["name"] = "changed".into();
    }
    if let Some(urgent) = b.urgent.filter(|u| *u != row.urgent) {
        sqlx::query("UPDATE batches SET urgent = $2 WHERE id = $1").bind(id).bind(urgent).execute(&mut *tx).await?;
        // One that is just being started or finished is left alone.
        sqlx::query(
            "UPDATE jobs SET class = $2 WHERE id IN (SELECT id FROM jobs WHERE item_id IN (SELECT item_id FROM batch_files WHERE batch_id = $1)
               AND lane = $1 AND class IN ($3, $4) AND status <> 'done' FOR UPDATE SKIP LOCKED)",
        )
        .bind(id)
        .bind(if urgent { URGENT } else { BATCH })
        .bind(URGENT)
        .bind(BATCH)
        .execute(&mut *tx)
        .await?;
        changes["urgent"] = json!([row.urgent, urgent]);
    }
    if changes != json!({}) {
        tx.audit(Some(w.department_id), "batch.changed", ("batch", id), changes);
    }
    let (row, _, role) = load(&mut tx, &ctx, id, Role::Operator).await?;
    let v = value(&mut tx, &ctx, &row, role).await?;
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct FileQuery {
    state: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}
#[derive(FromRow)]
struct FileRow {
    id: Uuid,
    n: i32,
    size: i64,
    kind: String,
    classification: String,
    language_hints: Vec<String>,
    client_sha256: Option<String>,
    item_id: Option<Uuid>,
    detail_sealed: Vec<u8>,
    state: String,
    send_again: bool,
    stage: Option<String>,
    progress: Option<f32>,
}
/// The files after number `after`, with what I may know about them.
async fn file_values(
    tx: &mut Tx,
    ctx: &Ctx,
    w: &WorkspaceRow,
    batch: Uuid,
    state: Option<&str>,
    after: i32,
    limit: i64,
) -> Result<Vec<Value>> {
    let rows: Vec<FileRow> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT * FROM (SELECT f.*, {STATE} AS state, {SEND_AGAIN} AS send_again, j.stage, j.progress FROM {FILES} WHERE f.batch_id = $1) x
         WHERE n > $2 AND ($3::text IS NULL OR state = $3) ORDER BY n LIMIT $4"
    )))
    .bind(batch)
    .bind(after)
    .bind(state)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    let ids: Vec<Uuid> = rows.iter().filter_map(|r| r.item_id).collect();
    let v = authz::visible(tx, &ctx.access).await?;
    let items: Vec<ItemRow> = sqlx::query_as(AssertSqlSafe(format!("SELECT i.* FROM items i WHERE {VISIBLE} AND i.id = ANY($4)")))
        .bind(&v.workspaces)
        .bind(&v.admin)
        .bind(v.user_id)
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await?;
    let items: HashMap<Uuid, ItemRow> = items.into_iter().map(|i| (i.id, i)).collect();
    let mut ring = Keyring::new(&ctx.state);
    let parent = ring.department(tx, w.department_id).await?;
    let mut out = vec![];
    for r in rows {
        let item = r.item_id.and_then(|i| items.get(&i));
        let hidden = r.item_id.is_some() && item.is_none();
        let (mut detail, mut title): (Option<Detail>, _) = (None, None);
        match item {
            Some(item) => {
                if let Some(key) = ring.item(tx, item).await? {
                    detail = Some(open_detail(Some(&key), &parent, r.id, &r.detail_sealed)?);
                    title = Some(content::title(Some(&key), item)?);
                }
            }
            None if !hidden => {
                let d = open_detail(None, &parent, r.id, &r.detail_sealed)?;
                title = Some(d.title.clone());
                detail = Some(d);
            }
            None => {}
        }
        let failed = item.filter(|_| r.state == "failed");
        let working = r.state == "working";
        out.push(json!({
            "id": r.id, "n": r.n, "state": r.state, "item_id": item.map(|i| i.id), "hidden": hidden, "filename": detail.as_ref().map(|d| &d.filename),
            "title": title, "reference": detail.as_ref().and_then(|d| d.reference.as_ref()), "size": r.size, "kind": r.kind,
            "classification": item.map_or(&r.classification, |i| &i.classification), "language_hints": r.language_hints, "sha256": r.client_sha256,
            "error": failed.map_or(Value::Null, |i| error_value(&i.error_code, &i.error_message)),
            "stage": r.stage.filter(|_| working), "progress": r.progress.filter(|_| working), "send_again": r.state == "failed" && r.send_again,
        }));
    }
    Ok(out)
}
/// The names of a file are under the key of its item as soon as there is one.
fn open_detail(item: Option<&ItemKey>, department: &DataKey, file: Uuid, sealed: &[u8]) -> Result<Detail> {
    match item {
        Some(key) => key.open_json("batch_files", "detail", file, sealed),
        None => department.open_json(place("batch_files", "detail", &file.to_string(), None), sealed),
    }
}
async fn files(ctx: Ctx, Id(id): Id, Q(q): Q<FileQuery>) -> Result<Json<Value>> {
    let state = q.state.as_deref().filter(|s| !s.is_empty());
    if state.is_some_and(|s| !STATES.contains(&s)) {
        return Err(AppError::invalid("There is no such state."));
    }
    let after = match q.cursor.as_deref().filter(|c| !c.is_empty()) {
        Some(c) => c.parse().map_err(|_| AppError::invalid("The cursor is not valid."))?,
        None => 0,
    };
    let limit = q.limit.unwrap_or(100).clamp(1, MAX_FILES as i64);
    let mut tx = ctx.tx().await?;
    let (_, w, _) = load(&mut tx, &ctx, id, Role::Viewer).await?;
    let items = file_values(&mut tx, &ctx, &w, id, state, after, limit).await?;
    if ctx.state.first_view(ctx.user_id(), format!("batch.view:{id}")) {
        tx.audit(Some(w.department_id), "batch.view", ("batch", id), json!({}));
    }
    tx.commit().await?;
    let next = items.last().filter(|_| items.len() as i64 == limit).map(|f| f["n"].to_string());
    Ok(Json(json!({"items": items, "next": next})))
}
async fn csv(ctx: Ctx, Id(id): Id) -> Result<Response> {
    let mut tx = ctx.tx().await?;
    let (_, w, _) = load(&mut tx, &ctx, id, Role::Viewer).await?;
    let list = file_values(&mut tx, &ctx, &w, id, None, 0, MAX_FILES as i64).await?;
    tx.audit(Some(w.department_id), "batch.list_downloaded", ("batch", id), json!({"files": list.len()}));
    tx.commit().await?;
    const COLUMNS: [&str; 13] = [
        "n",
        "filename",
        "title",
        "reference",
        "state",
        "size",
        "kind",
        "classification",
        "language_hints",
        "sha256",
        "item_id",
        "error_code",
        "error",
    ];
    let mut out = format!("\u{feff}{}\r\n", COLUMNS.join(","));
    for mut f in list {
        f["error_code"] = f["error"]["code"].take();
        f["error"] = f["error"]["message"].take();
        f["language_hints"] =
            json!(f["language_hints"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" "));
        out.push_str(&COLUMNS.map(|c| crate::reports::csv_field(&f[c])).join(","));
        out.push_str("\r\n");
    }
    let headers = [
        (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"batch-{id}.csv\"")),
    ];
    Ok((headers, out).into_response())
}

#[derive(Deserialize, JsonSchema)]
struct Send {
    /// Of the whole file, for a sender that did not know it yet when it announced the batch.
    sha256: Option<String>,
}
async fn upload(ctx: Ctx, Ids(id, file): Ids, Body(b): Body<Send>) -> Result<Json<Value>> {
    let sha256 = check_sha256(b.sha256)?;
    let mut tx = ctx.tx().await?;
    let (batch, ..) = load(&mut tx, &ctx, id, Role::Operator).await?;
    if batch.created_by != ctx.user_id() {
        return Err(AppError::forbidden("Only whoever made the batch can send its files."));
    }
    #[derive(FromRow)]
    struct Wanted {
        size: i64,
        kind: String,
        mime: String,
        classification: String,
        language_hints: Vec<String>,
        client_sha256: Option<String>,
        item_id: Option<Uuid>,
        detail_sealed: Vec<u8>,
        again: bool,
    }
    hold_file(&mut tx, file).await?;
    let f: Option<Wanted> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT f.*, {SEND_AGAIN} AS again FROM batch_files f LEFT JOIN items i ON i.id = f.item_id WHERE f.id = $1 AND f.batch_id = $2"
    )))
    .bind(file)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let f = f.ok_or_else(AppError::not_found)?;
    if let Some(item) = f.item_id.filter(|_| !f.again) {
        let upload: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM uploads WHERE item_id = $1").bind(item).fetch_optional(&mut *tx).await?;
        return uploads::done(&mut tx, &ctx, upload.unwrap_or(file), item).await;
    }
    if f.client_sha256.is_some() && sha256.is_some() && f.client_sha256 != sha256 {
        return Err(AppError::bad("hash_mismatch", "This is not the file that was announced: its SHA-256 is another one."));
    }
    // Locked, because it may just be given up.
    let open: Option<(Uuid, Option<String>, bool)> = sqlx::query_as(
        "SELECT id, client_sha256, expires_at > now() FROM uploads WHERE batch_file_id = $1 AND status <> 'done' FOR UPDATE",
    )
    .bind(file)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((upload, of, alive)) = open {
        if alive && (sha256.is_none() || sha256 == of) {
            return uploads::state_by_id(&mut tx, &ctx, upload).await;
        }
        // It ran out, or the file has changed since. What arrived of the earlier one must not be joined with it.
        uploads::discard(&mut tx, upload).await?;
        let action = if alive { "upload.cancelled" } else { "upload.expired" };
        tx.audit(Some(batch.department_id), action, ("upload", upload), json!({"batch_id": id}));
    }
    // Asked under a lock: it may have been stopped since it was loaded.
    let stopped: bool =
        sqlx::query_scalar("SELECT stopped_at IS NOT NULL FROM batches WHERE id = $1 FOR SHARE").bind(id).fetch_one(&mut *tx).await?;
    if stopped {
        return Err(AppError::conflict("batch_stopped", "This batch was stopped. Take that back first."));
    }
    let w = open_workspace(&mut tx, &ctx.access, batch.workspace_id).await?;
    let parent = keys::department(&mut tx, &ctx.state, w.department_id).await?;
    let key = match f.item_id {
        Some(item) => Some(ItemKey::by_id(&mut tx, &ctx.state, w.department_id, item).await?),
        None => None,
    };
    let detail = open_detail(key.as_ref(), &parent, file, &f.detail_sealed)?;
    let begin = Begin {
        filename: detail.filename,
        title: detail.title,
        size: f.size,
        kind: f.kind,
        mime: f.mime,
        classification: f.classification.parse()?,
        source: "upload".into(),
        language_hints: f.language_hints,
        options: batch.options,
        client_sha256: sha256.or(f.client_sha256),
        capture: None,
        batch: Some((id, file)),
    };
    let u = uploads::begin(&mut tx, &ctx, &w, begin).await?;
    let v = uploads::state_of(&mut tx, &ctx, &u).await?;
    tx.commit().await?;
    Ok(v)
}

/// The file has arrived: from now on it is this item, and its names are under the key of that. The caller holds the file.
pub async fn arrived(tx: &mut Tx, state: &AppState, file: Uuid, item: &ItemRow) -> Result<Uuid> {
    let (batch, before, sealed, wanted): (Uuid, Option<Uuid>, Vec<u8>, bool) = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT f.batch_id, f.item_id, f.detail_sealed, f.item_id IS NULL OR {SEND_AGAIN}
         FROM batch_files f LEFT JOIN items i ON i.id = f.item_id WHERE f.id = $1"
    )))
    .bind(file)
    .fetch_one(&mut **tx)
    .await?;
    if !wanted {
        return Err(AppError::conflict("upload_complete", "This file has already arrived."));
    }
    let parent = keys::department(tx, state, item.department_id).await?;
    let old = match before {
        Some(id) => Some(ItemKey::by_id(tx, state, item.department_id, id).await?),
        None => None,
    };
    let detail = open_detail(old.as_ref(), &parent, file, &sealed)?;
    let key = ItemKey::load(tx, state, item).await?;
    sqlx::query("UPDATE batch_files SET item_id = $2, detail_sealed = $3 WHERE id = $1")
        .bind(file)
        .bind(item.id)
        .bind(key.seal_json("batch_files", "detail", file, &detail)?)
        .execute(&mut **tx)
        .await?;
    go_on(tx, item.id).await?;
    Ok(batch)
}
/// A batch with a file that has just arrived or is tried again is not finished. The one place where that is taken back, also
/// for what arrives after a stop. Always writes, so that this, a stop and the look for finished batches wait for each other.
pub async fn go_on(tx: &mut Tx, item: Uuid) -> Result<()> {
    sqlx::query("UPDATE batches SET finished_at = NULL WHERE id = (SELECT batch_id FROM batch_files WHERE item_id = $1)")
        .bind(item)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
/// Whether the batch of this file was stopped.
pub async fn is_stopped(conn: &mut PgConnection, file: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT stopped_at IS NOT NULL FROM batches WHERE id = (SELECT batch_id FROM batch_files WHERE id = $1)")
        .bind(file)
        .fetch_one(conn)
        .await?)
}

#[derive(Default)]
struct Done {
    changed: i64,
    send_again: i64,
    not_allowed: i64,
}
async fn answer(ctx: &Ctx, id: Uuid, d: Done) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _, role) = load(&mut tx, ctx, id, Role::Viewer).await?;
    let batch = value(&mut tx, ctx, &row, role).await?;
    Ok(Json(json!({"changed": d.changed, "send_again": d.send_again, "not_allowed": d.not_allowed, "batch": batch})))
}
/// The files in a state: item, last job, and whether only the file itself helps.
async fn in_state(conn: &mut PgConnection, batch: Uuid, state: &str) -> Result<Vec<(Option<Uuid>, Option<Uuid>, bool)>> {
    Ok(sqlx::query_as(AssertSqlSafe(format!(
        "SELECT f.item_id, j.id, {SEND_AGAIN} FROM {FILES} WHERE f.batch_id = $1 AND {STATE} = $2 ORDER BY f.n"
    )))
    .bind(batch)
    .bind(state)
    .fetch_all(conn)
    .await?)
}

async fn stop(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    load(&mut tx, &ctx, id, Role::Operator).await?;
    hold(&mut tx, id).await?;
    let (batch, w, _) = load(&mut tx, &ctx, id, Role::Operator).await?;
    let missing = in_state(&mut tx, id, "missing").await?.len() as i64;
    let waiting = in_state(&mut tx, id, "received").await?.len() as i64;
    // From here on what arrives is stopped as it arrives, see uploads::join.
    sqlx::query("UPDATE batches SET stopped_at = coalesce(stopped_at, now()) WHERE id = $1").bind(id).execute(&mut *tx).await?;
    if batch.stopped_at.is_none() || waiting > 0 {
        tx.audit(Some(w.department_id), "batch.stopped", ("batch", id), json!({"files": missing + waiting}));
    }
    tx.commit().await?;
    let waiting = in_state(&mut *ctx.tx().await?, id, "received").await?;
    let mut done = Done { changed: missing, ..Done::default() };
    // One transaction for each: the items of others are held only for a moment, and nothing waits in a circle.
    for (item, job, _) in waiting {
        let (Some(item), Some(job)) = (item, job) else {
            // It is still being put together and will be stopped after that.
            done.changed += 1;
            continue;
        };
        let mut tx = ctx.tx().await?;
        if authz::item(&mut tx, &ctx.access, item, Role::Operator).await.is_err() {
            done.not_allowed += 1;
            continue;
        }
        let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id = $1 FOR UPDATE").bind(job).fetch_one(&mut *tx).await?;
        if status == "queued" {
            jobs::cancel(&mut tx, job).await?;
            tx.commit().await?;
            done.changed += 1;
        }
    }
    answer(&ctx, id, done).await
}

#[derive(Deserialize, Serialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Ended {
    Failed,
    Stopped,
}
#[derive(Deserialize, JsonSchema)]
struct Again {
    state: Ended,
}
async fn retry(ctx: Ctx, Id(id): Id, Body(b): Body<Again>) -> Result<Json<Value>> {
    let state = match b.state {
        Ended::Failed => "failed",
        Ended::Stopped => "stopped",
    };
    let mut tx = ctx.tx().await?;
    load(&mut tx, &ctx, id, Role::Operator).await?;
    hold(&mut tx, id).await?;
    let (batch, w, _) = load(&mut tx, &ctx, id, Role::Operator).await?;
    let list = in_state(&mut tx, id, state).await?;
    let mut done = Done {
        // A file that never arrived is missing again as soon as the batch is not stopped any more.
        changed: list.iter().filter(|f| f.0.is_none()).count() as i64,
        send_again: list.iter().filter(|f| f.0.is_some() && (f.2 || f.1.is_none())).count() as i64,
        not_allowed: 0,
    };
    let files = list.len() as i64 - done.send_again;
    // The stop is lifted also when no file is stopped: a damaged one may be waiting to be sent again.
    let stopped_at = batch.stopped_at.filter(|_| state != "stopped");
    sqlx::query("UPDATE batches SET finished_at = CASE WHEN $2 THEN NULL ELSE finished_at END, stopped_at = $3 WHERE id = $1")
        .bind(id)
        .bind(files > 0)
        .bind(stopped_at)
        .execute(&mut *tx)
        .await?;
    if !list.is_empty() || stopped_at != batch.stopped_at {
        let entry = json!({"state": state, "files": files, "send_again": done.send_again});
        tx.audit(Some(w.department_id), "batch.retried", ("batch", id), entry);
    }
    tx.commit().await?;
    for (item, job, again) in list {
        let (Some(item), Some(job), false) = (item, job, again) else { continue };
        let mut tx = ctx.tx().await?;
        match jobs::again(&mut tx, &ctx.access, item, job).await {
            Ok(()) => {
                // The batch is held since. If somebody has stopped it meanwhile, that holds for the rest.
                if load(&mut tx, &ctx, id, Role::Viewer).await?.0.stopped_at != stopped_at {
                    break;
                }
                tx.commit().await?;
                done.changed += 1;
            }
            Err(e) if matches!(e.code, "not_found" | "forbidden") => done.not_allowed += 1,
            // Somebody was quicker.
            Err(e) if e.status == axum::http::StatusCode::CONFLICT => {}
            Err(e) => return Err(e),
        }
    }
    answer(&ctx, id, done).await
}

/// Notes which batches are finished, and tells webhooks. Runs every few seconds, so that no item has to look at its batch.
pub async fn finish_due(state: &AppState) -> Result<()> {
    let mut tx = Tx::system(state).await?;
    let open: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM batches WHERE finished_at IS NULL").fetch_all(&mut *tx).await?;
    let ready: Vec<Uuid> = totals(&mut tx, &open).await?.into_iter().filter(|(_, t)| t.open() == 0).map(|(id, _)| id).collect();
    drop(tx);
    for id in ready {
        let mut tx = Tx::system(state).await?;
        // Held while its files are counted again: somebody may be trying one again.
        let department: Option<Uuid> =
            sqlx::query_scalar("SELECT department_id FROM batches WHERE id = $1 AND finished_at IS NULL FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        let (Some(department), Some(t)) = (department, totals(&mut tx, &[id]).await?.remove(&id)) else { continue };
        if t.open() > 0 {
            continue;
        }
        sqlx::query("UPDATE batches SET finished_at = now() WHERE id = $1").bind(id).execute(&mut *tx).await?;
        tx.audit(Some(department), "batch.finished", ("batch", id), json!({"counts": t.counts()}));
        webhooks::queue(&mut tx, department, "batch.finished", json!({"batch_id": id, "counts": t.counts()})).await?;
        tx.commit().await?;
    }
    Ok(())
}
