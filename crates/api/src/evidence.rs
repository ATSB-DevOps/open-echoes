//! The evidence pack: original, renderings, full history, model calls, a provable audit extract, and a
//! signed manifest that a person can check offline.

use crate::audit::{self, Checkpoint, GENESIS};
use crate::authz::ItemRow;
use crate::background;
use crate::blob::{self, BlobWriter, Handle, NewBlob};
use crate::content::{self, ItemKey, certificates, made_from::Now};
use crate::crypto::sha256_hex;
use crate::error::{AppError, Result};
use crate::jobs::{JobRow, contexts, worker_tx};
use crate::records;
use crate::state::AppState;
use crate::util::{now, text};
use crate::zipstream::ZipWriter;
use anyhow::anyhow;
use axum::http::StatusCode;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// What this file writes into a pack itself. A worker's file by such a name could pass for one of these.
pub const OWN_FILES: [&str; 12] = [
    "item.json",
    "transcript.canonical.json",
    "statements.json",
    "revisions.json",
    "model-calls.json",
    "warnings.json",
    "audit.json",
    "VERIFY.html",
    "verify.py",
    "manifest.json",
    "manifest.sig",
    "public-key.txt",
];

/// The renderings that a worker makes for a pack. What is not there is missing, whatever the worker says.
pub fn renderings(statements: usize) -> Vec<String> {
    let always = ["transcript.pdf", "transcript.docx", "transcript.json", "section-90a-particulars.pdf"];
    always.map(str::to_owned).into_iter().chain((1..=statements).map(|n| format!("statement-{n}.pdf"))).collect()
}

const VERIFY_HTML: &str = include_str!("../assets/VERIFY.html");
const VERIFY_PY: &str = include_str!("../assets/verify.py");

/// Reads a file once to get its CRC, and makes sure it still is what was recorded.
async fn checksum(state: &AppState, handle: &Handle) -> Result<u32> {
    let (mut crc, mut sha) = (crc32fast::Hasher::new(), Sha256::new());
    let mut stream = std::pin::pin!(handle.stream(state, 0, handle.size));
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        crc.update(&chunk);
        sha.update(&chunk);
    }
    if crate::crypto::hex(&sha.finalize()) != handle.sha256 {
        return Err(anyhow!("stored file {} does not match its recorded hash", handle.id).into());
    }
    Ok(crc.finalize())
}

/// A file name that is safe on every system.
fn safe_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || "-_. ()".contains(c) { c } else { '_' }).collect();
    let clean = clean.trim().trim_start_matches('.').to_owned();
    let skip = clean.chars().count().saturating_sub(120);
    if clean.is_empty() { "original".into() } else { clean.chars().skip(skip).collect() }
}

struct Pack {
    zip: ZipWriter,
    files: Vec<Value>,
}
impl Pack {
    async fn add(&mut self, path: &str, data: &[u8]) -> Result<()> {
        self.files.push(json!({"path": path, "size": data.len(), "sha256": sha256_hex(data)}));
        self.zip.add(path, data).await
    }
    async fn add_blob(&mut self, state: &AppState, path: &str, handle: &Handle) -> Result<()> {
        let crc = checksum(state, handle).await?;
        self.copy(path, (handle.size, crc, &handle.sha256), handle.stream(state, 0, handle.size)).await
    }
    async fn copy(&mut self, path: &str, what: (u64, u32, &str), stream: impl Stream<Item = std::io::Result<Bytes>>) -> Result<()> {
        self.files.push(json!({"path": path, "size": what.0, "sha256": what.2}));
        self.zip.start(path, what.0, what.1).await?;
        let mut stream = std::pin::pin!(stream);
        while let Some(chunk) = stream.next().await {
            self.zip.write(&chunk?).await?;
        }
        Ok(())
    }
}

fn pretty(v: &Value) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec_pretty(v)?)
}

fn changed() -> AppError {
    AppError::conflict("item_changed", "The item, or what the audit logs say, changed while the pack was being made. Echoes starts again.")
}

/// Checks both chains that a pack leans on, whole, and raises the alarm as usual. A pack is made all the same, or damaging
/// a log would be a way to stop the evidence of a department, but it says what was found. Of the platform's chain nothing
/// else goes out. While the database is away for a moment nothing is made at all: a sound log must not leave with a bad word.
pub async fn audit_check(state: &AppState, department: Uuid) -> Result<Value> {
    let (own, platform) = (log_check(state, Some(department)).await?, log_check(state, None).await?);
    Ok(json!({"checked_at": text(now()), "department": own, "platform": platform}))
}
pub async fn log_check(state: &AppState, department: Option<Uuid>) -> Result<Value> {
    match background::check_chain(state, department).await {
        Ok(v) => Ok(json!({"valid": v.valid, "problem": v.problem, "broken_at": v.broken_at})),
        Err(e) if e.status == StatusCode::SERVICE_UNAVAILABLE => Err(e),
        Err(_) => Ok(json!({"valid": false, "problem": "not_checked", "broken_at": null})),
    }
}

/// Everything in a pack is what the item was at one moment: the one whose PDFs the worker made. The item is held while
/// its records are read, and compared with what it was when the job was handed out. Returns what the checks
/// of the audit logs and of the records found, too.
pub async fn assemble(state: &AppState, job: &JobRow, members: Vec<(String, Handle)>) -> Result<(NewBlob, Value)> {
    // Before the item is held, because a long log takes a while, and before the new checkpoint could take the place of a lost one.
    let audit_check = audit_check(state, job.department_id.ok_or_else(AppError::not_found)?).await?;
    let mut tx = worker_tx(state).await?;
    let item: ItemRow = sqlx::query_as("SELECT * FROM items WHERE id = $1 FOR UPDATE")
        .bind(job.item_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(AppError::not_found)?;
    item.require_live()?;
    let key = ItemKey::load(&mut tx, state, &item).await?;
    let (context, moment) = contexts::pack(&mut tx, state, job, &item, &key).await?;
    let original = blob::load(&mut tx, state, item.original_blob_id).await?;
    let labels = contexts::labels(&mut tx, job.requested_by, Some(item.department_id)).await?;
    let found = records::examine(&mut tx, state, &key, &item, &labels, None).await?;
    if job.snapshot != Some(contexts::told(&moment, &audit_check, &found)) {
        return Err(changed());
    }
    let source = format!("original/{}", safe_name(&content::filename(&key, &item)?));
    let mut required = vec![source.clone()];
    required.extend(renderings(found.papers.statements["statements"].as_array().map_or(0, Vec::len)));
    let pictures = &context["pictures"];
    if !pictures.is_null() {
        required.push("pictures.pdf".into());
    }
    if let Some(name) = required[1..].iter().find(|name| !members.iter().any(|(path, _)| path == *name)) {
        return Err(AppError::bad("invalid_result", format!("The result is not valid: {name} is missing.")));
    }
    let mut copies = vec![];
    if !pictures.is_null() {
        required.push("pictures.json".into());
        for p in pictures["items"].as_array().into_iter().flatten() {
            if let Some(path) = p["file"].as_str() {
                let id: Uuid = serde_json::from_value(p["blob_id"].clone())?;
                let handle = blob::load(&mut tx, state, id).await?;
                if handle.sha256 != p["clean_sha256"] || handle.kind != "picture" {
                    return Err(changed());
                }
                copies.push((path, handle));
                required.push(path.to_string());
            }
        }
    }
    required.extend(OWN_FILES.iter().map(|n| n.to_string()));
    // Calls are entered without holding the item, so their number is compared once more.
    let excluded = &moment["pictures"]["excluded_from_call_count"];
    let counted = found.papers.calls["calls"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["status"] != "refused" && (excluded.is_null() || &c["job_id"] != excluded))
        .count();
    if counted != moment["model_calls"] {
        return Err(changed());
    }
    let certificate = certificates::current(&mut tx, &key).await?;
    // A pack whose records contradict the log is made all the same, for the reason that audit_check gives, and says so.
    let check = found.value();
    // Signed now, so that the extract ends at a checkpoint that covers everything up to this pack.
    let point = tx.checkpoint(Some(item.department_id)).await?.ok_or_else(|| anyhow!("the audit chain of this department is empty"))?;
    // Again, because translations are in the pack as they are now and are no part of the moment.
    Now::new(&mut tx, state, &item).await?.note(&mut tx, job).await?;
    tx.commit().await?;
    if !found.problems.is_empty() {
        records::alarm(state, &item, &found.problems).await?;
    }
    let trail = trail(state, &item, &point).await?;

    let mut pack = Pack { zip: ZipWriter::new(state.blobs.writer().await?), files: vec![] };
    pack.add_blob(state, &source, &original).await?;
    for (path, handle) in &members {
        pack.add_blob(state, path, handle).await?;
    }
    if !pictures.is_null() {
        let mut paper = pictures.clone();
        paper["notice"]="Descriptions were written by an AI model and checked by the persons named. They are not part of the transcript or of its certificate.".into();
        pack.add("pictures.json", &pretty(&paper)?).await?;
        for (path, handle) in copies {
            pack.add_blob(state, path, &handle).await?;
        }
    }
    pack.add("item.json", &pretty(&found.papers.item)?).await?;
    pack.add("transcript.canonical.json", found.transcript.as_bytes()).await?;
    pack.add("statements.json", &pretty(&found.papers.statements)?).await?;
    pack.add("revisions.json", &pretty(&found.papers.history)?).await?;
    pack.add("model-calls.json", &pretty(&found.papers.calls)?).await?;
    pack.add("warnings.json", &pretty(&found.papers.warnings)?).await?;
    pack.copy("audit.json", (trail.0.size, trail.1, &trail.0.sha256), trail.0.stream(state)).await?;
    pack.add("VERIFY.html", VERIFY_HTML.as_bytes()).await?;
    pack.add("verify.py", VERIFY_PY.as_bytes()).await?;
    // The checkers know from this list what a pack must hold.
    let manifest = pretty(&json!({
        "format": "echoes-evidence-v2", "item_id": item.id, "source_sha256": item.sha256, "generated_at": text(now()),
        "generated_by": labels["generated_by"], "organisation": labels["organisation"], "department": labels["department"],
        "moment": moment, "certification": certificate, "audit_checkpoint": {"seq": point.seq, "entry_hash": point.entry_hash},
        "audit_check": audit_check, "record_check": check, "key_fingerprint": state.signing.fingerprint(), "app_version": env!("CARGO_PKG_VERSION"), "required_files": required, "files": pack.files,
    }))?;
    pack.zip.add("manifest.json", &manifest).await?;
    pack.zip.add("manifest.sig", state.signing.sign(&manifest).as_bytes()).await?;
    pack.zip.add("public-key.txt", state.signing.public_key().as_bytes()).await?;
    Ok((pack.zip.finish().await?, json!({"audit_check": audit_check, "record_check": check})))
}

/// Writes a file of its own piece by piece, and its CRC with it.
struct Spool {
    out: BlobWriter,
    crc: crc32fast::Hasher,
}
impl Spool {
    async fn write(&mut self, data: &[u8]) -> Result<()> {
        self.crc.update(data);
        self.out.write(data).await
    }
}

/// From the last checkpoint before this item to the given one, written in batches because a department's log can be
/// long. Entries about other things show only their body hash, which is enough to recompute the chain.
async fn trail(state: &AppState, item: &ItemRow, point: &Checkpoint) -> Result<(NewBlob, u32)> {
    let mut tx = worker_tx(state).await?;
    let mut ids: Vec<String> =
        sqlx::query_scalar("SELECT id::text FROM statements WHERE item_id = $1").bind(item.id).fetch_all(&mut *tx).await?;
    ids.push(item.id.to_string());
    let first: Option<i64> = sqlx::query_scalar("SELECT min(seq) FROM audit_log WHERE chain = $1 AND object_id = ANY($2)")
        .bind(item.department_id)
        .bind(&ids)
        .fetch_one(&mut *tx)
        .await?;
    let first = first.ok_or_else(|| anyhow!("no audit entry names this item"))?;
    let start = audit::checkpoint_before(&mut tx, item.department_id, first).await?;
    drop(tx);
    let mut last = start.as_ref().map_or(0, |s| s.seq);
    let head = json!({
        "about": "body_hash = SHA-256 of department_id, actor, action, object_type, object_id, detail, at_ms, request_id joined by line feeds. entry_hash = SHA-256 of seq, previous entry_hash, body_hash joined by line feeds. The entries begin after start_checkpoint, or at the start of the log when that is null. The last entry_hash must equal checkpoint.entry_hash. A checkpoint's signature is Ed25519 over its message.",
        "chain": item.department_id, "start_seq": last + 1, "start_prev_hash": start.as_ref().map_or(GENESIS, |s| s.entry_hash.as_str()),
        "start_checkpoint": start, "start_checkpoint_message": start.as_ref().map(Checkpoint::message),
        "checkpoint": point, "checkpoint_message": point.message(), "public_key": state.signing.public_key(),
    });
    let mut spool = Spool { out: state.blobs.writer().await?, crc: crc32fast::Hasher::new() };
    let head = serde_json::to_string_pretty(&head)?;
    spool.write(format!("{},\n  \"entries\": [", head.trim_end_matches('}').trim_end()).as_bytes()).await?;
    let sql = format!("SELECT {} FROM audit_log WHERE chain = $1 AND seq > $2 AND seq <= $3 ORDER BY seq LIMIT 2000", audit::ROW);
    let mut comma = "";
    while last < point.seq {
        let mut tx = worker_tx(state).await?;
        let rows: Vec<audit::Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql.clone()))
            .bind(item.department_id)
            .bind(last)
            .bind(point.seq)
            .fetch_all(&mut *tx)
            .await?;
        drop(tx);
        last = rows.last().ok_or_else(|| anyhow!("the audit log ends before its checkpoint"))?.seq;
        for r in rows {
            let entry = if r.object_id.as_ref().is_some_and(|o| ids.contains(o)) {
                json!({"seq": r.seq, "department_id": r.department_id, "actor": r.actor, "action": r.action, "object_type": r.object_type,
                    "object_id": r.object_id, "detail": r.detail, "at_ms": r.at_ms, "request_id": r.request_id, "body_hash": r.body_hash})
            } else {
                json!({"seq": r.seq, "body_hash": r.body_hash})
            };
            spool.write(format!("{comma}\n{entry}").as_bytes()).await?;
            comma = ",";
        }
    }
    spool.write(b"\n]}\n").await?;
    let crc = spool.crc.finalize();
    Ok((spool.out.finish().await?, crc))
}

/// Refuses early, with a sentence for people, when a pack could not be written.
pub fn check_size(item: &ItemRow) -> Result<()> {
    if item.size as u64 > u32::MAX as u64 - 512 * 1024 * 1024 {
        return Err(AppError::invalid("This file is too large for an evidence pack (about 3.5 GB is the limit)."));
    }
    Ok(())
}
