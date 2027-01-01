//! The job queue. A worker claims a job, gets a token for that job alone, and must keep its lease alive.

pub mod contexts;
pub mod failures;
pub mod queue;
pub mod results;

use crate::authz::{self, Access, ItemRow, Role};
use crate::content::made_from::Now;
use crate::crypto::{new_token, token_hash};
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::state::AppState;
use crate::util::{error_value, now, text, text_opt};
use crate::{blob, webhooks};
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use std::collections::HashMap;
use time::OffsetDateTime;
use uuid::Uuid;

const LEASE_SECONDS: f64 = 120.0;
const MAX_ATTEMPTS: i32 = 3;
/// Seconds. A daily limit of the provider has passed by then.
pub const LONGEST_WAIT: u64 = 86_400;

/// Reasons for not making a paper that whoever asked for it can act on.
const TOLD: [&str; 3] = [crate::content::renditions::STALE, crate::content::renditions::EARLIER, crate::record::DIFFERS];

pub const KINDS: [&str; 11] = [
    "ingest_media",
    "ingest_document",
    "ingest_web",
    "describe_pictures",
    "translate",
    "summary",
    "extraction",
    "statement_draft",
    "translate_file",
    "export",
    "report",
];

#[derive(FromRow, Clone)]
pub struct JobRow {
    pub endpoint: Option<Value>,
    pub id: Uuid,
    pub department_id: Option<Uuid>,
    pub item_id: Option<Uuid>,
    pub target_id: Option<Uuid>,
    pub kind: String,
    pub params: Value,
    pub status: String,
    pub stage: Option<String>,
    pub progress: f32,
    pub attempt: i32,
    pub result_blob_id: Option<Uuid>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub requested_by: Option<Uuid>,
    /// Until when the provider of the models said that it takes no more requests.
    pub provider_until: Option<OffsetDateTime>,
    pub run_after: OffsetDateTime,
    /// What the job's context was made from, for comparison when its result arrives.
    pub snapshot: Option<Value>,
    /// What its file was made from, see content::made_from.
    pub made_from: Option<Value>,
    pub created_at: OffsetDateTime,
    pub started_at: Option<OffsetDateTime>,
    pub finished_at: Option<OffsetDateTime>,
}
impl JobRow {
    pub fn is_ingest(&self) -> bool {
        self.kind.starts_with("ingest")
    }
    /// For a job that waits because the provider told it to.
    fn waits_until(&self) -> Option<OffsetDateTime> {
        self.provider_until.filter(|until| self.status == "queued" && *until > now()).map(|_| self.run_after)
    }
    fn has_file(&self) -> bool {
        self.kind == "export" && self.result_blob_id.is_some()
    }
    fn is_rendition(&self) -> bool {
        matches!(self.kind.as_str(), "translate" | "summary" | "extraction" | "translate_file")
    }
}

pub struct NewJob<'a> {
    /// A person asked for just this. Otherwise it follows from something else, and its turn comes later.
    pub asked: bool,
    pub department: Option<Uuid>,
    pub item: Option<Uuid>,
    pub target: Option<Uuid>,
    pub kind: &'a str,
    pub params: Value,
    pub requested_by: Option<Uuid>,
}
pub async fn enqueue(tx: &mut Tx, job: NewJob<'_>) -> Result<Uuid> {
    let id = Uuid::new_v4();
    // The caller may only have looked at the item. If somebody is destroying it, this waits and then finds that out.
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM items WHERE id = $1 FOR KEY SHARE").bind(job.item).fetch_optional(&mut **tx).await?;
    if status.as_deref() == Some("disposed") && job.params["format"] != "disposal_certificate" {
        return Err(AppError::conflict("item_disposed", "This item was disposed of. Its content no longer exists."));
    }
    let own = job.requested_by.unwrap_or_default();
    let (class, lane) = if job.asked { (queue::ASKED, own) } else { batch_of(tx, job.item).await?.unwrap_or((queue::ITSELF, own)) };
    let class = if !job.asked && job.kind == "describe_pictures" { queue::AUTO_PICTURES } else { class };
    sqlx::query(
        "INSERT INTO jobs (id, department_id, item_id, target_id, kind, params, requested_by, class, lane, endpoint)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,
            (SELECT e FROM jsonb_array_elements((SELECT value FROM settings WHERE key='text_ai')) e
             WHERE e->'purposes' ? $10::text))",
    )
    .bind(id)
    .bind(job.department)
    .bind(job.item)
    .bind(job.target)
    .bind(job.kind)
    .bind(job.params)
    .bind(job.requested_by)
    .bind(class)
    .bind(lane)
    .bind(crate::broker::openai::purpose(job.kind))
    .execute(&mut **tx)
    .await?;
    tx.emit(LiveEvent::Job { id });
    Ok(id)
}
/// The place in the queue of what belongs to a batch. The lock lets a batch that is made urgent at this moment go first or after.
async fn batch_of(tx: &mut Tx, item: Option<Uuid>) -> Result<Option<(i16, Uuid)>> {
    let row: Option<(bool, Uuid)> =
        sqlx::query_as("SELECT b.urgent, b.id FROM batches b WHERE b.id = (SELECT batch_id FROM batch_files WHERE item_id = $1) FOR SHARE")
            .bind(item)
            .fetch_optional(&mut **tx)
            .await?;
    Ok(row.map(|(urgent, id)| (if urgent { queue::URGENT } else { queue::BATCH }, id)))
}

/// The ingest job for the kind of item.
pub async fn enqueue_ingest(tx: &mut Tx, item: &ItemRow, by: Option<Uuid>, asked: bool) -> Result<Uuid> {
    let kind = match item.kind.as_str() {
        "audio" | "video" => "ingest_media",
        "web" => "ingest_web",
        _ => "ingest_document",
    };
    enqueue(
        tx,
        NewJob {
            asked,
            department: Some(item.department_id),
            item: Some(item.id),
            target: None,
            kind,
            params: json!({}),
            requested_by: by,
        },
    )
    .await
}

/// Creates a queued rendition with its job.
pub async fn enqueue_rendition(tx: &mut Tx, item: &ItemRow, kind: &str, language: &str, by: Option<Uuid>, asked: bool) -> Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO renditions (id, department_id, item_id, kind, language, source_version, created_by, pass) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(id)
    .bind(item.department_id)
    .bind(item.id)
    .bind(kind)
    .bind(language)
    .bind(item.text_version)
    .bind(by)
    .bind(item.generation)
    .execute(&mut **tx)
    .await?;
    let job = NewJob {
        asked,
        department: Some(item.department_id),
        item: Some(item.id),
        target: Some(id),
        kind: if kind == "translation" {
            "translate"
        } else if kind == "translated_file" {
            "translate_file"
        } else {
            kind
        },
        params: json!({"rendition_id": id}),
        requested_by: by,
    };
    enqueue(tx, job).await?;
    tx.audit(
        Some(item.department_id),
        "rendition.requested",
        ("item", item.id),
        json!({"rendition_id": id, "kind": kind, "language": language}),
    );
    Ok(id)
}

pub async fn row(conn: &mut PgConnection, id: Uuid) -> Result<JobRow> {
    sqlx::query_as("SELECT * FROM jobs WHERE id = $1").bind(id).fetch_optional(conn).await?.ok_or_else(AppError::not_found)
}

pub async fn value(conn: &mut PgConnection, state: &AppState, job: &JobRow) -> Result<Value> {
    if !job.has_file() {
        return plain(conn, state, job).await;
    }
    let item = contexts::item_row(&mut *conn, job.item_id).await?;
    let mut now = Now::new(&mut *conn, state, &item).await?;
    shown(conn, state, &mut now, job).await
}
async fn shown(conn: &mut PgConnection, state: &AppState, now: &mut Now<'_>, job: &JobRow) -> Result<Value> {
    let mut v = plain(&mut *conn, state, job).await?;
    if job.has_file() && !v["result"].is_null() {
        let differs = now.differs(conn, job).await?;
        v["outdated"] = json!(differs.as_ref().map(|d| !d.is_empty()));
        v["differs"] = json!(differs.unwrap_or_default());
    }
    Ok(v)
}
/// Without the word on whether its file is older than what it was made from.
async fn plain(conn: &mut PgConnection, state: &AppState, job: &JobRow) -> Result<Value> {
    let result = match job.result_blob_id {
        Some(id) => match blob::load(&mut *conn, state, id).await {
            Ok(h) => json!({"name": h.name, "size": h.size, "sha256": h.sha256}),
            Err(e) if e.code == "not_found" => Value::Null,
            Err(e) => return Err(e),
        },
        None => Value::Null,
    };
    let mut v = json!({
        "id": job.id, "item_id": job.item_id, "kind": job.kind, "status": job.status, "stage": job.stage, "progress": job.progress,
        "error": error_value(&job.error_code, &job.error_message), "created_at": text(job.created_at), "finished_at": text_opt(job.finished_at),
        "result": result, "waits_until": text_opt(job.waits_until()), "discarded": job.params["discarded"], "invented": job.params["invented"],
    });
    // Left out where nothing was checked: null would be a check that cannot be read.
    for name in ["audit_check", "record_check"] {
        if !job.params[name].is_null() {
            v[name] = job.params[name].clone();
        }
    }
    Ok(v)
}

/// The newest jobs of an item, and how many it has.
pub async fn for_item(conn: &mut PgConnection, state: &AppState, now: &mut Now<'_>, item: Uuid) -> Result<(Vec<Value>, i64)> {
    let rows: Vec<JobRow> =
        sqlx::query_as("SELECT * FROM jobs WHERE item_id = $1 ORDER BY created_at DESC LIMIT 30").bind(item).fetch_all(&mut *conn).await?;
    let total = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE item_id = $1").bind(item).fetch_one(&mut *conn).await?;
    let mut out = vec![];
    for r in &rows {
        out.push(shown(&mut *conn, state, now, r).await?);
    }
    Ok((out, total))
}

/// The job that is writing a draft for a statement, while there is one.
pub async fn drafting(conn: &mut PgConnection, state: &AppState, statement: Uuid) -> Result<Value> {
    let row: Option<JobRow> = sqlx::query_as(
        "SELECT * FROM jobs WHERE target_id = $1 AND kind = 'statement_draft' AND status IN ('queued', 'running') ORDER BY created_at DESC LIMIT 1",
    )
    .bind(statement)
    .fetch_optional(&mut *conn)
    .await?;
    match row {
        Some(r) => plain(conn, state, &r).await,
        None => Ok(Value::Null),
    }
}

pub fn lease_lost() -> AppError {
    AppError::new(StatusCode::GONE, "lease_lost", "This job is no longer yours.")
}

pub async fn worker_tx(state: &AppState) -> Result<Tx> {
    Tx::begin(state, crate::db::Scope::System, "worker").await
}

/// Takes the first job of the lane whose turn it is. When others hold all of a lane at this moment, the next lane is tried.
/// Workers choose one after the other, or two at the same moment would both serve the same lane. So whoever calls this
/// commits soon.
pub async fn take(tx: &mut Tx, state: &AppState, worker: &str, kinds: &[String], hash: &[u8]) -> Result<Option<JobRow>> {
    sqlx::query("SELECT pg_advisory_xact_lock(22)").execute(&mut **tx).await?;
    for lane in queue::lanes(tx, state, kinds).await? {
        let job: Option<JobRow> = sqlx::query_as(
            "UPDATE jobs SET status = 'running', attempt = attempt + 1, started_at = clock_timestamp(), lease_until = now() + make_interval(secs => $2),
                    token_hash = $3, worker_id = $1, stage = NULL, progress = 0, cancel_requested = false
             WHERE id = (SELECT id FROM jobs WHERE status = 'queued' AND run_after <= now() AND class = $4 AND lane = $6 AND kind = $7
                           AND department_or_nil = $5 AND coalesce(endpoint->>'url','')=$8
                           AND (kind <> 'describe_pictures' OR NOT EXISTS (
                               SELECT FROM jobs prior WHERE prior.item_id=jobs.item_id AND prior.kind='describe_pictures'
                               AND (prior.status='running' OR (prior.status='queued' AND (prior.created_at,prior.id)<(jobs.created_at,jobs.id)))
                           ))
                         ORDER BY run_after LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING *",
        )
        .bind(worker)
        .bind(LEASE_SECONDS)
        .bind(hash)
        .bind(lane.class)
        .bind(lane.department)
        .bind(lane.lane)
        .bind(&lane.kind).bind(&lane.destination)
        .fetch_optional(&mut **tx)
        .await?;
        if job.is_some() {
            return Ok(job);
        }
    }
    Ok(None)
}

/// Hands the next waiting job of the given kinds to a worker, with a token and everything it needs.
pub async fn claim(state: &AppState, worker: &str, kinds: &[String], landlock: Option<bool>) -> Result<Option<Value>> {
    // A job whose context cannot be built is failed, and the next one is tried.
    for _ in 0..10 {
        let mut tx = worker_tx(state).await?;
        let (token, hash) = new_token();
        let job = take(&mut tx, state, worker, kinds, &hash).await?;
        beat(&mut tx, worker, job.as_ref()).await?;
        sqlx::query("UPDATE worker_heartbeats SET capabilities = $2 WHERE worker_id = $1")
            .bind(worker)
            .bind(json!({"landlock": landlock}))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if job.is_none() {
            return Ok(None);
        }
        // From here on others may choose. The job is this worker's, unless somebody has just cancelled it.
        let mut tx = worker_tx(state).await?;
        let job = match by_token(&mut tx, &token, true).await {
            Err(e) if e.code == "lease_lost" => continue,
            job => job?,
        };
        let prepared = if job.kind == "export" && job.params["redacted"] == true {
            let result = crate::broker::masks::prepare_copy(tx, state, &job).await;
            tx = worker_tx(state).await?;
            match by_token(&mut tx, &token, true).await {
                Err(e) if e.code == "lease_lost" => continue,
                check => check?,
            };
            result.map(Some)
        } else {
            Ok(None)
        };
        let built = match prepared {
            Ok(found) => contexts::build(&mut tx, state, &job, found.as_ref()).await,
            Err(e) => Err(e),
        };
        match built {
            Ok(context) => {
                mark_started(&mut tx, &job).await?;
                tx.emit(LiveEvent::Job { id: job.id });
                tx.commit().await?;
                return Ok(Some(json!({
                    "job": {"id": job.id, "kind": job.kind, "params": job.params, "attempt": job.attempt}, "token": token, "context": context
                })));
            }
            Err(e) => {
                drop(tx);
                state.system_event(
                    "error",
                    "jobs",
                    "context_failed",
                    json!({"job_id": job.id}),
                    format!("The job could not be prepared ({}).", e.code),
                );
                tracing::error!(job = %job.id, cause = ?e.source, "job context failed");
                let mut tx = worker_tx(state).await?;
                let job = match by_token(&mut tx, &token, true).await {
                    Err(e) if e.code == "lease_lost" => continue,
                    job => job?,
                };
                // A fault of the moment, such as a lost connection, must not end the job.
                let code = if TOLD.contains(&e.code) { e.code } else { "not_prepared" };
                fail(&mut tx, &job, code, &e.message, e.status.is_server_error()).await?;
                tx.commit().await?;
            }
        }
    }
    Ok(None)
}

/// A worker that stops in order is not missed.
pub async fn goodbye(state: &AppState, worker: &str) -> Result<()> {
    let mut tx = worker_tx(state).await?;
    sqlx::query("DELETE FROM worker_heartbeats WHERE worker_id = $1").bind(worker).execute(&mut *tx).await?;
    tx.commit().await
}

async fn beat(tx: &mut Tx, worker: &str, job: Option<&JobRow>) -> Result<()> {
    sqlx::query(
        "INSERT INTO worker_heartbeats (worker_id, job_kind, job_id) VALUES ($1, $2, $3)
         ON CONFLICT (worker_id) DO UPDATE SET last_seen = now(), job_kind = $2, job_id = $3",
    )
    .bind(worker)
    .bind(job.map(|j| &j.kind))
    .bind(job.map(|j| j.id))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn mark_started(tx: &mut Tx, job: &JobRow) -> Result<()> {
    if let (true, Some(item)) = (job.is_ingest(), job.item_id) {
        sqlx::query(
            "UPDATE items SET status = 'processing', error_code = NULL, error_message = NULL WHERE id = $1 AND status <> 'disposed'",
        )
        .bind(item)
        .execute(&mut **tx)
        .await?;
        tx.emit(LiveEvent::Item { id: item, by: None });
    }
    if let (true, Some(rendition)) = (job.is_rendition(), job.target_id) {
        sqlx::query("UPDATE renditions SET status = 'running', error_code = NULL, error_message = NULL WHERE id = $1")
            .bind(rendition)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// The running job a token belongs to.
pub async fn by_token(conn: &mut PgConnection, token: &str, lock: bool) -> Result<JobRow> {
    let sql = format!(
        "SELECT * FROM jobs WHERE token_hash = $1 AND status = 'running' AND lease_until > now(){}",
        if lock { " FOR UPDATE" } else { "" }
    );
    sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(token_hash(token)).fetch_optional(conn).await?.ok_or_else(lease_lost)
}

pub async fn is_cancelled(conn: &mut PgConnection, token: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM jobs WHERE token_hash = $1 AND status = 'cancelled')")
        .bind(token_hash(token))
        .fetch_one(conn)
        .await?)
}

/// Extends the lease. True means the job was cancelled and the worker must stop.
pub async fn heartbeat(state: &AppState, token: &str, progress: f64, stage: &str) -> Result<bool> {
    if stage.len() > 40 || !stage.chars().all(|c| c.is_ascii_lowercase() || c == '_') || !(0.0..=1.0).contains(&progress) {
        return Err(AppError::invalid("The stage or progress is not valid."));
    }
    let mut tx = worker_tx(state).await?;
    if is_cancelled(&mut tx, token).await? {
        return Ok(true);
    }
    let job = by_token(&mut tx, token, true).await?;
    let worker: String = sqlx::query_scalar(
        "UPDATE jobs SET lease_until = now() + make_interval(secs => $2), progress = $3, stage = $4 WHERE id = $1 RETURNING worker_id",
    )
    .bind(job.id)
    .bind(LEASE_SECONDS)
    .bind(progress as f32)
    .bind((!stage.is_empty()).then_some(stage))
    .fetch_one(&mut *tx)
    .await?;
    beat(&mut tx, &worker, Some(&job)).await?;
    if job.stage.as_deref() != Some(stage) || (job.progress as f64 - progress).abs() >= 0.01 {
        tx.emit(LiveEvent::Job { id: job.id });
        if let (true, Some(item)) = (job.is_ingest(), job.item_id) {
            tx.emit(LiveEvent::Item { id: item, by: None });
        }
    }
    tx.commit().await?;
    Ok(false)
}

/// Extends the lease of a job that the API itself is still working on.
async fn extend(state: &AppState, job: Uuid) -> Result<()> {
    let mut tx = worker_tx(state).await?;
    sqlx::query(
        "UPDATE jobs SET lease_until = now() + make_interval(secs => $2) WHERE id = $1 AND status = 'running' AND lease_until > now()",
    )
    .bind(job)
    .bind(LEASE_SECONDS)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Marks a job done and removes files it made that nothing refers to.
pub async fn finish(tx: &mut Tx, job: &JobRow, result: Option<Uuid>, keep: &[Uuid]) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET status = 'done', progress = 1, stage = NULL, finished_at = now(), lease_until = NULL, token_hash = NULL, result_blob_id = $2 WHERE id = $1",
    )
    .bind(job.id)
    .bind(result)
    .execute(&mut **tx)
    .await?;
    discard_files(tx, job, keep).await?;
    tx.emit(LiveEvent::Job { id: job.id });
    Ok(())
}
async fn discard_files(tx: &mut Tx, job: &JobRow, keep: &[Uuid]) -> Result<()> {
    let extra: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM blobs WHERE job_id = $1 AND deleted_at IS NULL AND id <> ALL($2)")
        .bind(job.id)
        .bind(keep)
        .fetch_all(&mut **tx)
        .await?;
    for id in extra {
        blob::destroy(tx, id).await?;
    }
    Ok(())
}

/// Keeps until when the provider refuses requests.
pub async fn wait_for_provider(state: &AppState, job: Uuid, seconds: u64) -> Result<()> {
    let mut tx = worker_tx(state).await?;
    sqlx::query(
        "UPDATE jobs SET provider_until = greatest(provider_until, now() + make_interval(secs => $2)) WHERE id = $1 AND status = 'running'",
    )
    .bind(job)
    .bind(seconds.clamp(1, LONGEST_WAIT) as f64)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Puts a job of a batch back into its place when its department has reached its cost limit, without counting the attempt: the
/// batch waits then. False for a single job, and for one that has used up the whole limit by itself; that would do so every day.
pub async fn put_back(tx: &mut Tx, id: Uuid, cap: f64) -> Result<bool> {
    let job: Option<JobRow> = sqlx::query_as(
        "SELECT * FROM jobs WHERE id = $1 AND status = 'running' AND (class IN ($2, $3) OR (class=$6 AND EXISTS (SELECT FROM batches WHERE id=jobs.lane)))
           AND (SELECT coalesce(sum(cost_usd), 0) < greatest($5, 1e-9) FROM model_call_log WHERE job_id = $1 AND created_at >= $4) FOR UPDATE",
    )
    .bind(id)
    .bind(queue::URGENT)
    .bind(queue::BATCH)
    .bind(crate::util::start_of_today())
    .bind(cap)
    .bind(queue::AUTO_PICTURES)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(job) = job else { return Ok(false) };
    discard_files(tx, &job, &[]).await?;
    sqlx::query("UPDATE jobs SET status = 'queued', lease_until = NULL, token_hash = NULL, stage = NULL, progress = 0, attempt = attempt - 1 WHERE id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    tx.emit(LiveEvent::Job { id });
    Ok(true)
}

/// Ends an attempt. The job waits and runs again if that may help, else it and what it was for have failed.
pub async fn fail(tx: &mut Tx, job: &JobRow, code: &str, message: &str, retryable: bool) -> Result<()> {
    discard_files(tx, job, &[]).await?;
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(60).collect();
    let message: String = message.chars().take(300).collect();
    tx.emit(LiveEvent::Job { id: job.id });
    let refused = matches!(code.as_str(), "model_busy" | "model_unavailable");
    if let Some(until) = job.provider_until.filter(|until| retryable && refused && *until > now()) {
        // It was told when to come back, so this attempt does not count.
        sqlx::query(
            "UPDATE jobs SET status = 'queued', lease_until = NULL, token_hash = NULL, stage = NULL, progress = 0, attempt = attempt - 1, run_after = $2 WHERE id = $1",
        )
        .bind(job.id)
        .bind(until)
        .execute(&mut **tx)
        .await?;
        return Ok(());
    }
    if retryable && job.attempt < MAX_ATTEMPTS {
        sqlx::query(
            "UPDATE jobs SET status = 'queued', lease_until = NULL, token_hash = NULL, stage = NULL, progress = 0,
                    run_after = now() + make_interval(secs => $2) WHERE id = $1",
        )
        .bind(job.id)
        .bind(20.0 * 3f64.powi(job.attempt - 1))
        .execute(&mut **tx)
        .await?;
        return Ok(());
    }
    end(tx, job, "failed", &code, &message).await
}

async fn end(tx: &mut Tx, job: &JobRow, status: &str, code: &str, message: &str) -> Result<()> {
    // The token stays, so that the worker learns from its next heartbeat that the job was cancelled.
    sqlx::query("UPDATE jobs SET status = $2, finished_at = now(), lease_until = NULL, stage = NULL, error_code = $3, error_message = $4 WHERE id = $1")
        .bind(job.id)
        .bind(status)
        .bind(code)
        .bind(message)
        .execute(&mut **tx)
        .await?;
    let detail = json!({"job_id": job.id, "kind": job.kind, "code": code});
    if let (true, Some(item)) = (job.is_ingest(), job.item_id) {
        // An item that was read before keeps its earlier transcript.
        let now: Option<String> = sqlx::query_scalar(
            "UPDATE items SET status = CASE WHEN generation > 0 THEN 'needs_review' ELSE 'failed' END, error_code = CASE WHEN generation > 0 THEN NULL ELSE $2 END,
                    error_message = CASE WHEN generation > 0 THEN NULL ELSE $3 END WHERE id = $1 AND status <> 'disposed' RETURNING status",
        )
        .bind(item)
        .bind(code)
        .bind(message)
        .fetch_optional(&mut **tx)
        .await?;
        tx.emit(LiveEvent::Item { id: item, by: None });
        if let (Some("failed"), Some(d)) = (now.as_deref(), job.department_id) {
            webhooks::queue(tx, d, "item.failed", json!({"item_id": item, "status": "failed"})).await?;
        }
    }
    if let (true, Some(rendition)) = (job.is_rendition(), job.target_id) {
        sqlx::query("UPDATE renditions SET status = $2, error_code = $3, error_message = $4 WHERE id = $1")
            .bind(rendition)
            .bind(status)
            .bind(code)
            .bind(message)
            .execute(&mut **tx)
            .await?;
    }
    if let ("statement_draft", Some(statement)) = (job.kind.as_str(), job.target_id) {
        tx.emit(LiveEvent::Statement { id: statement });
    }
    let action = if status == "cancelled" { "job.cancelled" } else { "job.failed" };
    match job.item_id {
        Some(item) => tx.audit(job.department_id, action, ("item", item), detail),
        None => tx.audit(job.department_id, action, ("job", job.id), detail),
    }
    Ok(())
}

pub async fn cancel(tx: &mut Tx, id: Uuid) -> Result<()> {
    let job: Option<JobRow> = sqlx::query_as("SELECT * FROM jobs WHERE id = $1 AND status IN ('queued', 'running') FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    let job = job.ok_or_else(|| AppError::conflict("job_finished", "This job has already ended."))?;
    discard_files(tx, &job, &[]).await?;
    tx.emit(LiveEvent::Job { id });
    end(tx, &job, "cancelled", "cancelled", "This was stopped by a person.").await
}

/// Tries the job of an item again for a person, as far as the item allows it.
pub async fn again(tx: &mut Tx, access: &Access, item: Uuid, id: Uuid) -> Result<()> {
    let (row, _) = authz::item_for_update(tx, access, item, Role::Operator).await?;
    row.require_live()?;
    let kind: String = sqlx::query_scalar("SELECT kind FROM jobs WHERE id = $1").bind(id).fetch_one(&mut **tx).await?;
    if kind.starts_with("ingest") && row.status == "certified" {
        return Err(AppError::conflict("item_certified", "This item is certified. Reopen it before changing it."));
    }
    retry(tx, id).await?;
    tx.audit(Some(row.department_id), "job.retried", ("item", item), json!({"job_id": id, "kind": kind}));
    Ok(())
}

pub async fn retry(tx: &mut Tx, id: Uuid) -> Result<()> {
    let job: Option<JobRow> = sqlx::query_as("SELECT * FROM jobs WHERE id = $1 AND status IN ('failed', 'cancelled') FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    let job = job.ok_or_else(|| AppError::conflict("job_not_failed", "Only a job that failed or was stopped can be tried again."))?;
    if job.kind == "describe_pictures" && crate::routes::pictures::running(tx, job.item_id.ok_or_else(AppError::not_found)?).await? {
        return Err(AppError::conflict("pictures_running", "Pictures are already being described."));
    }
    if job.is_ingest() {
        require_no_ingest(tx, job.item_id).await?;
        sqlx::query("UPDATE items SET status = 'processing', error_code = NULL, error_message = NULL WHERE id = $1 AND status IN ('failed', 'needs_review')")
            .bind(job.item_id)
            .execute(&mut **tx)
            .await?;
        if let Some(item) = job.item_id {
            crate::routes::batches::go_on(tx, item).await?;
            tx.emit(LiveEvent::Item { id: item, by: None });
        }
    }
    if job.is_rendition() {
        sqlx::query("UPDATE renditions SET status = 'queued', error_code = NULL, error_message = NULL WHERE id = $1")
            .bind(job.target_id)
            .execute(&mut **tx)
            .await?;
    }
    sqlx::query(
        "UPDATE jobs SET status = 'queued', attempt = 0, run_after = now(), provider_until = NULL, finished_at = NULL, token_hash = NULL, error_code = NULL,
                error_message = NULL, progress = 0,
                endpoint = (SELECT e FROM jsonb_array_elements((SELECT value FROM settings WHERE key='text_ai')) e
                            WHERE e->'purposes' ? $2::text) WHERE id = $1",
    )
    .bind(id)
    .bind(crate::broker::openai::purpose(&job.kind))
    .execute(&mut **tx)
    .await?;
    tx.emit(LiveEvent::Job { id });
    Ok(())
}

pub async fn require_no_ingest(conn: &mut PgConnection, item: Option<Uuid>) -> Result<()> {
    let busy: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM jobs WHERE item_id = $1 AND kind LIKE 'ingest%' AND status IN ('queued', 'running'))",
    )
    .bind(item)
    .fetch_one(conn)
    .await?;
    if busy { Err(AppError::conflict("item_processing", "This item is still being processed.")) } else { Ok(()) }
}

/// Takes back jobs whose worker went silent.
pub async fn sweep(state: &AppState) -> Result<()> {
    let mut tx = worker_tx(state).await?;
    let rows: Vec<JobRow> = sqlx::query_as("SELECT * FROM jobs WHERE status = 'running' AND lease_until < now() FOR UPDATE SKIP LOCKED")
        .fetch_all(&mut *tx)
        .await?;
    for job in &rows {
        fail(&mut tx, job, "worker_lost", "The worker stopped before it was finished.", true).await?;
    }
    tx.commit().await?;
    for job in rows {
        state.system_event(
            "warn",
            "jobs",
            "lease_expired",
            json!({"job_id": job.id}),
            "A worker stopped answering. Its job was taken back.",
        );
    }
    Ok(())
}

/// Ids of the model calls made for a job, and the model each used. A result may name only these.
pub async fn calls_of(conn: &mut PgConnection, job: Uuid) -> Result<HashMap<Uuid, String>> {
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, model FROM model_call_log WHERE job_id = $1 AND status = 'ok'").bind(job).fetch_all(conn).await?;
    Ok(rows.into_iter().collect())
}
