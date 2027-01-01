//! Processing again, certifying, reopening and disposing of items.

use super::items::{ItemOptions, check_hints, check_options, detail};
use super::{reason, uploads};
use crate::api::{Api, doc};
use crate::auth::{StepUp, require_step_up};
use crate::authz::{self, Role};
use crate::blob;
use crate::content::certificates::{self, Certificate};
use crate::content::signoff::{self, Work};
use crate::content::{ItemKey, seen, warnings};
use crate::crypto::{canonical, sha256_hex};
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::util::{Body, Id, Ids, now, text, text_opt};
use crate::{jobs, records, webhooks};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Items";
    api.post(
        "/items/{id}/reprocess",
        reprocess,
        doc(T, "Read the file again")
            .body::<Reprocess>()
            .ok("Item")
            .note("Makes a new pass. Earlier passes and human corrections stay in the history but are no longer current."),
    );
    api.post(
        "/items/{id}/certify",
        certify,
        doc(T, "Certify the transcript")
            .body::<Certify>()
            .ok("Item")
            .note("Names the version that was read; 409 transcript_changed when it is no longer the current one. The hash of the text is stored with the certificate. While the models disagree on words that nobody has settled, 409 open_marks tells their count; accept_open_marks with that count and a note certifies the text all the same."),
    );
    api.post(
        "/items/{id}/warnings/{warning_id}/acknowledge",
        acknowledge,
        doc(T, "Say that a warning has been looked at")
            .body::<Acknowledge>()
            .ok("Item")
            .note("An item cannot be certified while a serious warning about it is open. Warnings about translated files are acknowledged here too."),
    );
    api.post("/items/{id}/reopen", reopen, doc(T, "Take back a certification").body::<Reopen>().ok("Item"));
    api.post("/items/{id}/dispose", dispose, doc(T, "Destroy the content of an item for good").body::<Dispose>().ok("Item")
        .note("Refused under legal hold and before retention_until. The key and files are destroyed; the audit trail and a signed certificate stay."));
}

#[derive(Deserialize, JsonSchema)]
struct Reprocess {
    #[serde(default)]
    options: Again,
    language_hints: Option<Vec<String>>,
}
#[derive(Deserialize, JsonSchema, Default)]
struct Again {
    #[serde(flatten)]
    options: ItemOptions,
    language_hints: Option<Vec<String>>,
}
async fn reprocess(ctx: Ctx, Id(id): Id, Body(b): Body<Reprocess>) -> Result<Json<Value>> {
    let hints = b.language_hints.or(b.options.language_hints);
    let options = b.options.options;
    check_options(&options)?;
    let hints = hints.as_deref().map(check_hints).transpose()?;
    let mut tx = ctx.tx().await?;
    let (mut row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Operator).await?;
    row.require_live()?;
    if row.status == "certified" {
        return Err(AppError::conflict("item_certified", "This item is certified. Reopen it before changing it."));
    }
    if row.sha256.is_empty() || row.error_code.as_deref() == Some("hash_mismatch") {
        return Err(AppError::conflict("no_original", "The original of this item did not arrive whole. Please upload it again."));
    }
    jobs::require_no_ingest(&mut tx, Some(id)).await?;
    row.options = json!({"diarize": options.diarize, "translate_to": options.translate_to,
        "second_opinion": options.second_opinion.unwrap_or(row.options["second_opinion"].as_bool().unwrap_or(false))});
    sqlx::query("UPDATE items SET options = $2, language_hints = coalesce($3, language_hints), status = 'processing' WHERE id = $1")
        .bind(id)
        .bind(&row.options)
        .bind(&hints)
        .execute(&mut *tx)
        .await?;
    let job = jobs::enqueue_ingest(&mut tx, &row, Some(ctx.user_id()), true).await?;
    tx.audit(Some(row.department_id), "item.reprocess", ("item", id), json!({"job_id": job, "options": row.options}));
    tx.emit(LiveEvent::Item { id, by: Some(ctx.user_id()) });
    let v = detail(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct Certify {
    /// transcript_version as it came with the segments that were read.
    expected_transcript_version: i32,
    /// How many words the models still disagree on, when the text is certified in spite of them. Needs a note.
    accept_open_marks: Option<i64>,
    /// The ids of the acknowledged warnings in Item.warnings whose notes were read.
    warnings_read: HashSet<Uuid>,
    note: Option<String>,
}
async fn certify(ctx: Ctx, Id(id): Id, Body(b): Body<Certify>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Admin).await?;
    row.require_editable()?;
    if row.status != "needs_review" {
        return Err(AppError::conflict("not_ready", "Only an item that has been read can be certified."));
    }
    if row.transcript_version != b.expected_transcript_version {
        return Err(AppError::conflict(
            "transcript_changed",
            "The transcript has changed since you opened it. Read the new version before you certify it.",
        ));
    }
    if warnings::open(&mut tx, &[id]).await?.contains_key(&id) {
        return Err(AppError::conflict(
            "warnings_open",
            "There are open warnings about the source. Look at each one and acknowledge it first.",
        ));
    }
    records::require_sound(&mut tx, &ctx.state, &row).await?;
    let own_edit = signoff::check(&mut tx, &ctx.access, &row, Work::Transcript).await?;
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    let note = b.note.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(|n| reason(n, 1)).transpose()?;
    if seen::answered_warnings(&mut tx, &key).await? != b.warnings_read {
        return Err(seen::changed("A warning about the source was answered after you opened this."));
    }
    let open_marks = certificates::open_marks(&mut tx, &key, row.generation).await?;
    if open_marks > 0 && (b.accept_open_marks != Some(open_marks) || note.is_none()) {
        let words = if open_marks == 1 { "1 word".to_owned() } else { format!("{open_marks} words") };
        let mut e = AppError::conflict(
            "open_marks",
            format!("The models disagree on {words} that nobody has settled. Check them, or accept that number and say why in the note."),
        );
        e.count = Some(open_marks);
        return Err(e);
    }
    let certificate = Certificate { by: ctx.user_id(), note: note.as_deref(), self_certified: own_edit, open_marks };
    let sha = certificates::issue(&mut tx, &key, &row, certificate).await?;
    sqlx::query("UPDATE items SET status = 'certified', certified_at = now(), certified_by = $2, certify_note_sealed = $3 WHERE id = $1")
        .bind(id)
        .bind(ctx.user_id())
        .bind(note.map(|n| key.seal("items", "certify_note", id, &n)).transpose()?)
        .execute(&mut *tx)
        .await?;
    tx.audit(
        Some(row.department_id),
        "item.certified",
        ("item", id),
        json!({"generation": row.generation, "transcript_version": row.transcript_version, "transcript_sha256": sha, "self_certified": own_edit,
            "open_marks": open_marks}),
    );
    tx.emit(LiveEvent::Item { id, by: Some(ctx.user_id()) });
    webhooks::queue(&mut tx, row.department_id, "item.certified", json!({"item_id": id, "status": "certified"})).await?;
    let v = detail(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct Acknowledge {
    /// What was found and why the item can still be used. Shown with the warning and kept in the evidence pack.
    note: String,
}
async fn acknowledge(ctx: Ctx, Ids(id, warning): Ids, Body(b): Body<Acknowledge>) -> Result<Json<Value>> {
    let note = reason(&b.note, 3)?;
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Operator).await?;
    row.require_live()?;
    let found: Option<(String, bool, Value, bool)> =
        sqlx::query_as("SELECT code, serious, params, acknowledged_at IS NOT NULL FROM item_warnings WHERE id = $1 AND item_id = $2")
            .bind(warning)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (code, serious, params, done) = found.ok_or_else(AppError::not_found)?;
    if done {
        return Err(AppError::conflict("already_acknowledged", "Someone has already acknowledged this warning."));
    }
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    let sql =
        "UPDATE item_warnings SET acknowledged_by = $2, acknowledged_at = now(), note_sealed = $3 WHERE id = $1 RETURNING acknowledged_at";
    let at: time::OffsetDateTime = sqlx::query_scalar(sql)
        .bind(warning)
        .bind(ctx.user_id())
        .bind(key.seal("item_warnings", "note", warning, &note)?)
        .fetch_one(&mut *tx)
        .await?;
    // The note may repeat content, so it stays with the item. The log gets a salted hash of it.
    let record = warnings::record(&key, &json!(warning), &json!(note), &json!(text(at)), &json!(ctx.user_id()));
    let entry =
        json!({"warning_id": warning, "code": code, "serious": serious, "params": params, "record_sha256": sha256_hex(record.as_bytes())});
    tx.audit(Some(row.department_id), "item.warning_acknowledged", ("item", id), entry);
    tx.emit(LiveEvent::Item { id, by: Some(ctx.user_id()) });
    let v = detail(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct Reopen {
    /// Goes into the audit log.
    reason: String,
    /// id of Item.certification, the one that the person saw.
    expected_certification_id: Uuid,
}
async fn reopen(ctx: Ctx, Id(id): Id, Body(b): Body<Reopen>) -> Result<Json<Value>> {
    let why = reason(&b.reason, 5)?;
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Admin).await?;
    if row.status != "certified" {
        return Err(AppError::conflict("not_certified", "This item is not certified."));
    }
    let current: Option<Uuid> = sqlx::query_scalar("SELECT id FROM certifications WHERE item_id = $1 AND reopened_at IS NULL")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if current != Some(b.expected_certification_id) {
        return Err(seen::changed("This item was certified anew after you opened it."));
    }
    sqlx::query(
        "UPDATE items SET status = 'needs_review', certified_at = NULL, certified_by = NULL, certify_note_sealed = NULL WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    certificates::close(&mut tx, id, ctx.user_id(), &why).await?;
    tx.audit(Some(row.department_id), "item.reopened", ("item", id), json!({"reason": why, "was_certified_by": row.certified_by}));
    tx.emit(LiveEvent::Item { id, by: Some(ctx.user_id()) });
    let v = detail(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct Dispose {
    /// Goes into the audit log and the certificate.
    reason: String,
    /// state of the Item that the person saw. It is another one as soon as anything in the item has changed.
    expected_state: String,
    step_up: Option<StepUp>,
}
async fn dispose(ctx: Ctx, Id(id): Id, Body(b): Body<Dispose>) -> Result<Json<Value>> {
    let why = reason(&b.reason, 5)?;
    // Checked before the code is used up, and again below under a lock.
    let mut tx = ctx.tx().await?;
    disposable(&authz::item(&mut tx, &ctx.access, id, Role::Admin).await?.0)?;
    unchanged(&mut tx, id, &b.expected_state).await?;
    drop(tx);
    require_step_up(&ctx, b.step_up.as_ref()).await?;
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Admin).await?;
    disposable(&row)?;
    unchanged(&mut tx, id, &b.expected_state).await?;
    // Or the traces of a change made in the database would be destroyed with it.
    records::require_sound(&mut tx, &ctx.state, &row).await?;
    let running: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM jobs WHERE item_id = $1 AND status IN ('queued', 'running')")
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    for job in running {
        jobs::cancel(&mut tx, job).await?;
    }
    let (segments, renditions, statements): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM segments WHERE item_id = $1), (SELECT count(*) FROM renditions WHERE item_id = $1),
                (SELECT count(*) FROM statements WHERE item_id = $1)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let files: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM blobs WHERE item_id = $1 AND deleted_at IS NULL").bind(id).fetch_all(&mut *tx).await?;
    for file in &files {
        blob::destroy(&mut tx, *file).await?;
    }
    for sql in [
        "DELETE FROM search_summaries WHERE item_id = $1",
        "UPDATE items SET status = 'disposed', disposed_at = now(), wrapped_key = NULL, title_sealed = NULL, filename_sealed = NULL, url_sealed = NULL,
           waveform_sealed = NULL, certify_note_sealed = NULL, playback_blob_id = NULL,
           error_message = NULL WHERE id = $1",
        // Written by a worker that had the text open.
        "UPDATE jobs SET error_message = NULL WHERE item_id = $1",
        "UPDATE renditions SET error_message = NULL WHERE item_id = $1",
        "UPDATE speakers SET name_sealed = NULL WHERE item_id = $1",
        // May hold the name of a sheet.
        "UPDATE segments SET locator = NULL WHERE item_id = $1",
        "UPDATE item_warnings SET note_sealed = NULL WHERE item_id = $1 AND note_sealed IS NOT NULL",
        "UPDATE renditions SET content_sealed = NULL WHERE item_id = $1",
        "UPDATE rendition_segments SET machine_sealed = NULL, text_sealed = NULL WHERE item_id = $1",
        "UPDATE statements SET returned_reason_sealed = NULL WHERE item_id = $1 AND status <> 'locked'",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    }
    // These hold the title and the file name under the key of the department.
    uploads::forget(&mut tx, id).await?;
    let reports = crate::reports::forget(&mut tx, id).await?;
    let who: String = sqlx::query_scalar("SELECT display_name FROM users WHERE id = $1").bind(ctx.user_id()).fetch_one(&mut *tx).await?;
    let certificate = json!({
        "format": "echoes-disposal-v1", "item_id": id, "department_id": row.department_id, "sha256": row.sha256, "size": row.size, "kind": row.kind,
        "classification": row.classification, "created_at": text(row.created_at), "key_fingerprint": ctx.state.signing.fingerprint(),
        "disposal": {"reason": why, "disposed_at": text(now()), "disposed_by": who, "disposed_by_id": ctx.user_id(), "retention_until": text_opt(row.retention_until),
            "segments": segments, "blobs": files.len(), "renditions": renditions, "statements": statements, "key_destroyed": true}
    });
    let signed = canonical(&certificate);
    sqlx::query("INSERT INTO disposals (item_id, department_id, certificate, signature) VALUES ($1,$2,$3,$4)")
        .bind(id)
        .bind(row.department_id)
        .bind(&signed)
        .bind(ctx.state.signing.sign(signed.as_bytes()))
        .execute(&mut *tx)
        .await?;
    tx.audit(
        Some(row.department_id),
        "item.disposed",
        ("item", id),
        json!({"reason": why, "sha256": row.sha256, "files": files.len(), "reports": reports, "certificate_sha256": sha256_hex(signed.as_bytes())}),
    );
    tx.emit(LiveEvent::Item { id, by: Some(ctx.user_id()) });
    tx.commit().await?;
    // What is shown of a disposal is held against the log, which has its entry from here on.
    Ok(Json(detail(&mut ctx.tx().await?, &ctx, id).await?))
}

async fn unchanged(tx: &mut Tx, item: Uuid, seen: &str) -> Result<()> {
    if seen::state(tx, item).await? == seen {
        return Ok(());
    }
    Err(seen::changed("Something in this item was changed after you opened it."))
}
fn disposable(row: &authz::ItemRow) -> Result<()> {
    row.require_live()?;
    if row.legal_hold {
        return Err(AppError::conflict("legal_hold", "This item is on legal hold and cannot be disposed of."));
    }
    if row.retention_until.is_some_and(|t| t > now()) {
        return Err(AppError::conflict(
            "retention_active",
            "This item must be kept until its retention date. Change the date first if it is wrong.",
        ));
    }
    Ok(())
}
