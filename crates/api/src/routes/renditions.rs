//! Translations, summaries, extracted facts and translated files.

use super::files::{self, Show};
use super::items::viewed;
use super::{Once, remember, replayed};
use crate::api::{Api, doc};
use crate::authz::{self, ItemRow, Role};
use crate::content::renditions::{self, RenditionRow};
use crate::content::{ItemKey, seen};
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::util::{Body, Id, Ids, Q, check_language};
use crate::{blob, jobs, records};
use axum::Json;
use axum::http::HeaderMap;
use axum::response::Response;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Renditions";
    api.post(
        "/items/{id}/renditions",
        create,
        doc(T, "Make a translation, summary, list of facts or translated file")
            .key("renditions:write")
            .idempotent()
            .body::<Create>()
            .ok("Rendition"),
    );
    api.get("/renditions/{id}", get, doc(T, "One rendition").key("transcripts:read").ok("Rendition"));
    api.patch(
        "/renditions/{id}/segments/{segment_id}",
        patch,
        doc(T, "Correct a translated line")
            .body::<PatchLine>()
            .ok("{segment_id: uuid, text: string, edited: bool, revision: int, stale: bool}"),
    );
    api.get(
        "/renditions/{id}/segments/{segment_id}/history",
        line_history,
        doc(T, "Every text a translated line has had")
            .key("transcripts:read")
            .ok("{items: [{rev: int, text: string, source: \"machine\" | \"human\", author: Person?, at: time}]}"),
    );
    api.get(
        "/renditions/{id}/file",
        file,
        doc(T, "Download a translated file")
            .key("transcripts:read")
            .query::<WhichFile>()
            .file("application/octet-stream")
            .note("409 rendition_stale when the transcript was changed after the file was made. With allow_stale=true it is handed over all the same, and its name begins with OUT-OF-DATE. A file of an earlier transcript, or of one that is not known, is always refused: 409 earlier_transcript."),
    );
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Create {
    /// translation, summary, extraction or translated_file
    kind: String,
    language: String,
}
async fn create(ctx: Ctx, Id(id): Id, headers: HeaderMap, Body(b): Body<Create>) -> Result<Json<Value>> {
    if !["translation", "summary", "extraction", "translated_file"].contains(&b.kind.as_str()) {
        return Err(AppError::invalid("Unknown kind of rendition."));
    }
    let language = check_language(&b.language)?;
    let once = Once::new(&headers, "renditions", &(id, &b))?;
    let mut tx = ctx.tx().await?;
    if let Some(done) = replayed(&mut tx, &ctx, &once).await? {
        let (row, key, r) = load(&mut tx, &ctx, done, Role::Viewer).await?;
        return Ok(Json(renditions::value(&mut tx, &ctx.state, &key, &row, &r).await?));
    }
    let (row, _) = authz::item(&mut tx, &ctx.access, id, Role::Operator).await?;
    row.require_live()?;
    if row.generation == 0 {
        return Err(AppError::conflict("item_processing", "This item has not been read yet."));
    }
    require_words(&mut tx, &row).await?;
    let office = [".wordprocessingml.", ".presentationml.", ".spreadsheetml."].iter().any(|t| row.mime.contains(t));
    if b.kind == "translated_file"
        && !(office
            || ["application/pdf", "text/plain", "text/markdown", "text/html", "application/x-subrip", "text/vtt"]
                .contains(&row.mime.as_str()))
    {
        return Err(AppError::bad(
            "unsupported_type",
            "Only documents can be translated as a file. Use a translation for recordings and images.",
        ));
    }
    let busy: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM renditions WHERE item_id = $1 AND kind = $2 AND language = $3 AND status IN ('queued', 'running') LIMIT 1",
    )
    .bind(id)
    .bind(&b.kind)
    .bind(&language)
    .fetch_optional(&mut *tx)
    .await?;
    // Asking twice while one is being made returns that one.
    let made = match busy {
        Some(r) => r,
        None => jobs::enqueue_rendition(&mut tx, &row, &b.kind, &language, Some(ctx.user_id()), true).await?,
    };
    remember(&mut tx, &ctx, &once, made).await?;
    tx.emit(LiveEvent::Item { id, by: None });
    let (row, key, r) = load(&mut tx, &ctx, made, Role::Viewer).await?;
    let v = renditions::value(&mut tx, &ctx.state, &key, &row, &r).await?;
    tx.commit().await?;
    Ok(Json(v))
}

async fn load(tx: &mut Tx, ctx: &Ctx, id: Uuid, need: Role) -> Result<(ItemRow, ItemKey, RenditionRow)> {
    let r = renditions::row(tx, id).await?;
    let (row, _) = if need > Role::Viewer {
        let held = authz::item_for_update(tx, &ctx.access, r.item_id, need).await?;
        records::watch_rendition(tx, r.item_id, id).await?;
        held
    } else {
        authz::item(tx, &ctx.access, r.item_id, need).await?
    };
    row.require_live()?;
    let key = ItemKey::load(tx, &ctx.state, &row).await?;
    Ok((row, key, r))
}

async fn get(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, key, r) = load(&mut tx, &ctx, id, Role::Viewer).await?;
    let v = renditions::value(&mut tx, &ctx.state, &key, &row, &r).await?;
    viewed(&mut tx, &ctx, &row, "item.rendition_view");
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct PatchLine {
    text: String,
    /// The revision that the person saw.
    expected_revision: i32,
    /// The revision of the part of the transcript that the person read beside it (Segment.revision).
    expected_source_revision: i32,
}
async fn patch(ctx: Ctx, Ids(id, segment): Ids, Body(b): Body<PatchLine>) -> Result<Json<Value>> {
    let text = b.text.trim().to_owned();
    if text.chars().count() > 20_000 {
        return Err(AppError::invalid("A line can hold at most 20000 characters."));
    }
    let mut tx = ctx.tx().await?;
    let (row, key, r) = load(&mut tx, &ctx, id, Role::Operator).await?;
    row.require_editable()?;
    if r.kind != "translation" || r.status != "done" {
        return Err(AppError::conflict("not_editable", "Only a finished translation can be corrected."));
    }
    let read = [(segment, b.expected_source_revision)].into();
    seen::places(&mut tx, row.id, &read, &[segment].into(), &Default::default()).await?;
    let source = b.expected_source_revision;
    let (before, revision) = renditions::edit_line(&mut tx, &key, &r, (segment, b.expected_revision), source, &text, ctx.user_id()).await?;
    sqlx::query("UPDATE items SET last_edited_by = $2 WHERE id = $1").bind(row.id).bind(ctx.user_id()).execute(&mut *tx).await?;
    tx.audit(
        Some(row.department_id),
        "rendition.edited",
        ("item", row.id),
        json!({"rendition_id": id, "segment_id": segment, "revision": revision, "source_revision": source, "before_hmac_sha256": key.digest(&before), "after_hmac_sha256": key.digest(&text)}),
    );
    tx.commit().await?;
    Ok(Json(json!({"segment_id": segment, "text": text, "edited": true, "revision": revision, "stale": false})))
}

async fn line_history(ctx: Ctx, Ids(id, segment): Ids) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, key, r) = load(&mut tx, &ctx, id, Role::Viewer).await?;
    let items = renditions::line_history(&mut tx, &key, &r, segment).await?;
    viewed(&mut tx, &ctx, &row, "item.lineage_view");
    tx.commit().await?;
    Ok(Json(json!({"items": items})))
}

#[derive(Deserialize, JsonSchema)]
struct WhichFile {
    /// Hand it over although the transcript or its translation was changed after it was made.
    #[serde(default)]
    allow_stale: bool,
}
async fn file(ctx: Ctx, Id(id): Id, Q(q): Q<WhichFile>, headers: HeaderMap) -> Result<Response> {
    let mut tx = ctx.tx().await?;
    let (row, _, r) = load(&mut tx, &ctx, id, Role::Viewer).await?;
    let mut handle = blob::load(&mut tx, &ctx.state, r.blob_id.ok_or_else(AppError::not_found)?).await?;
    let found = renditions::require_current_file(&mut tx, &ctx.state, &row, &r, q.allow_stale).await?;
    if found.stale {
        // The file itself cannot say it any more.
        handle.name = format!("OUT-OF-DATE {}", handle.name);
    }
    let detail = json!({"rendition_id": id, "sha256": handle.sha256, "out_of_date": found.stale, "differs": found.differs});
    tx.audit(Some(row.department_id), "rendition.download", ("item", row.id), detail);
    tx.commit().await?;
    files::send(&ctx.state, &headers, &handle, Show::Download)
}

pub(super) async fn require_words(tx: &mut Tx, row: &ItemRow) -> Result<()> {
    let found: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM segments WHERE item_id=$1 AND generation=$2 AND merged_into IS NULL)")
        .bind(row.id)
        .bind(row.generation)
        .fetch_one(&mut **tx)
        .await?;
    if !found {
        return Err(AppError::conflict("no_words", "There are no words in this transcript."));
    }
    Ok(())
}
