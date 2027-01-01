//! Statement templates, and statements from draft to lock.

use super::items::{present, viewed};
use crate::api::{Api, doc};
use crate::authz::{self, ItemRow, Role};
use crate::content::ItemKey;
use crate::content::seen;
use crate::content::signers::require_signed;
use crate::content::signoff::{self, Work};
use crate::content::statements::{self, Block, BlockInput, Content, StatementRow};
use crate::content::traces;
use crate::content::unnamed::{Save, Unnamed, require_confirmed};
use crate::crypto::{canonical, sha256_hex};
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::jobs::{self, NewJob};
use crate::records;
use crate::util::{Body, Id, check_language, list, require_text, text};
use crate::webhooks;
use axum::Json;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Statements";
    api.get("/templates", templates, doc(T, "Statement templates").ok("{items: [Template], next: string?}"));
    api.post("/templates", add_template, doc(T, "Add a template to a department").body::<NewTemplate>().ok("Template"));
    api.patch(
        "/templates/{id}",
        patch_template,
        doc(T, "Change a department's template")
            .body::<PatchTemplate>()
            .ok("Template")
            .note("Statements keep the template they were made with."),
    );
    api.post("/items/{id}/statements", create, doc(T, "Start a statement").body::<Create>().ok("Statement"));
    api.get("/statements/{id}", get, doc(T, "One statement").key("transcripts:read").ok("Statement"));
    api.put("/statements/{id}", put, doc(T, "Save the text").body::<Put>().ok("Statement"));
    api.post("/statements/{id}/submit", submit, doc(T, "Send for review").body::<Expected>().ok("Statement"));
    api.post(
        "/statements/{id}/readback",
        readback,
        doc(T, "Record that it was read back, with corrections").body::<Readback>().ok("Statement").note(
            "Like submitting, signing and locking it names the version that was read; 409 version_conflict when there is a newer one.",
        ),
    );
    api.post("/statements/{id}/lock", lock, doc(T, "Lock for good").body::<Lock>().ok("Statement")
        .note("409 signatures_missing with error.signers while the witness, the officer or, when this version was read back through one, the interpreter has not signed. Refused for everyone who wrote or corrected any version, unless the department allows it. The signed text is kept with the statement."));
    api.get("/statements/{id}/versions", versions, doc(T, "Every saved version").ok("{items: [StatementVersion], next: string?}"));
    api.post("/statements/{id}/supplementary", supplementary, doc(T, "Start a further statement to a locked one").ok("Statement"));
}

#[derive(Serialize, Deserialize, JsonSchema, Clone)]
struct HeaderField {
    key: String,
    label: String,
    #[serde(default)]
    required: bool,
}
#[derive(sqlx::FromRow)]
struct TemplateRow {
    id: Uuid,
    department_id: Option<Uuid>,
    name: String,
    language: String,
    style: String,
    header_fields: Value,
    opening: String,
    closing: String,
}
impl TemplateRow {
    fn value(&self) -> Value {
        json!({"id": self.id, "name": self.name, "language": self.language, "style": self.style, "header_fields": self.header_fields,
            "opening": self.opening, "closing": self.closing, "built_in": self.department_id.is_none(), "department_id": self.department_id})
    }
}
const TEMPLATE: &str = "SELECT id, department_id, name, language, style, header_fields, opening, closing FROM templates";

async fn templates(ctx: Ctx) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let rows: Vec<TemplateRow> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{TEMPLATE} ORDER BY department_id NULLS FIRST, name"))).fetch_all(&mut *tx).await?;
    Ok(Json(list(rows.iter().map(TemplateRow::value).collect())))
}

fn check_fields(fields: &[HeaderField]) -> Result<Value> {
    let mut keys = HashSet::new();
    for f in fields {
        let ok = !f.key.is_empty() && f.key.len() <= 40 && f.key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !ok || !keys.insert(&f.key) {
            return Err(AppError::invalid("Field keys must be different, in small letters, digits and _."));
        }
        require_text(&f.label, "A field label", 120)?;
    }
    if fields.len() > 40 {
        return Err(AppError::invalid("A template can have at most 40 fields."));
    }
    Ok(serde_json::to_value(fields)?)
}
fn check_long(text: &str) -> Result<()> {
    if text.chars().count() > 5000 { Err(AppError::invalid("The opening and closing can have at most 5000 characters.")) } else { Ok(()) }
}

#[derive(Deserialize, JsonSchema)]
struct NewTemplate {
    department_id: Uuid,
    name: String,
    language: String,
    /// "qa" or "narrative"
    style: String,
    header_fields: Vec<HeaderField>,
    #[serde(default)]
    opening: String,
    #[serde(default)]
    closing: String,
}
async fn add_template(ctx: Ctx, Body(b): Body<NewTemplate>) -> Result<Json<Value>> {
    ctx.access.require_department(b.department_id, Role::Admin)?;
    if b.style != "qa" && b.style != "narrative" {
        return Err(AppError::invalid("style must be qa or narrative."));
    }
    check_long(&b.opening)?;
    check_long(&b.closing)?;
    let row = TemplateRow {
        id: Uuid::new_v4(),
        department_id: Some(b.department_id),
        name: require_text(&b.name, "The name", 120)?,
        language: check_language(&b.language)?,
        style: b.style,
        header_fields: check_fields(&b.header_fields)?,
        opening: b.opening,
        closing: b.closing,
    };
    let mut tx = ctx.tx().await?;
    sqlx::query("INSERT INTO templates (id, department_id, name, language, style, header_fields, opening, closing) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(row.id)
        .bind(row.department_id)
        .bind(&row.name)
        .bind(&row.language)
        .bind(&row.style)
        .bind(&row.header_fields)
        .bind(&row.opening)
        .bind(&row.closing)
        .execute(&mut *tx)
        .await?;
    tx.audit(row.department_id, "template.created", ("template", row.id), json!({}));
    tx.commit().await?;
    Ok(Json(row.value()))
}

#[derive(Deserialize, JsonSchema)]
struct PatchTemplate {
    name: Option<String>,
    language: Option<String>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<Vec<HeaderField>>")]
    header_fields: Option<Option<Vec<HeaderField>>>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<String>")]
    opening: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<String>")]
    closing: Option<Option<String>>,
}
async fn patch_template(ctx: Ctx, Id(id): Id, Body(b): Body<PatchTemplate>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let mut row = template(&mut tx, id).await?;
    let department =
        row.department_id.ok_or_else(|| AppError::forbidden("Built-in templates cannot be changed. Make your own from one."))?;
    ctx.access.require_department(department, Role::Admin)?;
    if let Some(name) = b.name {
        row.name = require_text(&name, "The name", 120)?;
    }
    if let Some(language) = b.language {
        row.language = check_language(&language)?;
    }
    if let Some(fields) = b.header_fields.map(Option::unwrap_or_default) {
        row.header_fields = check_fields(&fields)?;
    }
    if let Some(text) = b.opening.map(Option::unwrap_or_default) {
        check_long(&text)?;
        row.opening = text;
    }
    if let Some(text) = b.closing.map(Option::unwrap_or_default) {
        check_long(&text)?;
        row.closing = text;
    }
    sqlx::query("UPDATE templates SET name = $2, language = $3, header_fields = $4, opening = $5, closing = $6 WHERE id = $1")
        .bind(id)
        .bind(&row.name)
        .bind(&row.language)
        .bind(&row.header_fields)
        .bind(&row.opening)
        .bind(&row.closing)
        .execute(&mut *tx)
        .await?;
    tx.audit(row.department_id, "template.changed", ("template", id), json!({}));
    tx.commit().await?;
    Ok(Json(row.value()))
}
async fn template(tx: &mut Tx, id: Uuid) -> Result<TemplateRow> {
    let row = sqlx::query_as(sqlx::AssertSqlSafe(format!("{TEMPLATE} WHERE id = $1"))).bind(id).fetch_optional(&mut **tx).await?;
    row.ok_or_else(AppError::not_found)
}

pub(super) struct Open {
    pub item: ItemRow,
    role: Role,
    pub key: ItemKey,
    pub row: StatementRow,
}
impl Open {
    /// Submitting, reading back, signing and locking are about one version, the one that the person has seen.
    pub async fn seen(&self, tx: &mut Tx, expected: i32) -> Result<(Content, String, Vec<Uuid>)> {
        if self.row.version != expected {
            return Err(AppError::conflict("version_conflict", "Someone else saved this statement. Reload it and try again."));
        }
        statements::content(tx, &self.key, self.row.id, self.row.version).await
    }
}
#[derive(Deserialize, JsonSchema)]
struct Expected {
    /// The version that the person has read.
    expected_version: i32,
}
/// Loads a statement for a change, holding its item and then its row until commit.
pub(super) async fn open(tx: &mut Tx, ctx: &Ctx, id: Uuid, need: Role, allowed: &[&str]) -> Result<Open> {
    let row = statements::row(tx, id, false).await?;
    let (item, role) = match allowed.is_empty() {
        true => authz::item(tx, &ctx.access, row.item_id, need).await?,
        false => authz::item_for_update(tx, &ctx.access, row.item_id, need).await?,
    };
    item.require_live()?;
    let row = if allowed.is_empty() { row } else { statements::row(tx, id, true).await? };
    if !allowed.is_empty() && !allowed.contains(&row.status.as_str()) {
        return Err(match row.status.as_str() {
            "locked" => AppError::conflict("statement_locked", "This statement is locked and cannot be changed."),
            _ => wrong_status(),
        });
    }
    let key = ItemKey::load(tx, &ctx.state, &item).await?;
    Ok(Open { item, role, key, row })
}
fn wrong_status() -> AppError {
    AppError::conflict("wrong_status", "This cannot be done at the statement's present stage. Reload the page.")
}
/// Records that a person stands for a block although nobody knows who said the words behind it.
pub(super) fn confirmed(tx: &mut Tx, o: &Open, version: i32, block: &str, segments: &[Uuid], how: &str) {
    // kept: the mark of this confirmation is in the text of that version.
    let detail =
        json!({"statement_id": o.row.id, "version": version, "block_id": block, "segment_ids": segments, "how": how, "kept": true});
    tx.audit(Some(o.row.department_id), "statement.speaker_confirmed", ("item", o.row.item_id), detail);
}
/// Records the change, commits, and returns the statement as it is now.
pub(super) async fn done(mut tx: Tx, ctx: &Ctx, o: Open, action: &'static str, mut detail: Value) -> Result<Json<Value>> {
    let row = statements::row(&mut tx, o.row.id, false).await?;
    detail["statement_id"] = json!(row.id);
    detail["version"] = json!(row.version);
    tx.audit(Some(row.department_id), action, ("item", row.item_id), detail);
    tx.emit(LiveEvent::Statement { id: row.id });
    let v = statements::value(&mut tx, &ctx.state, &o.key, &o.item, o.role, &row, Some(&ctx.access)).await?;
    tx.commit().await?;
    Ok(Json(v))
}
pub(super) async fn set_status(tx: &mut Tx, id: Uuid, status: &str) -> Result<()> {
    sqlx::query("UPDATE statements SET status = $2 WHERE id = $1").bind(id).bind(status).execute(&mut **tx).await?;
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct Create {
    template_id: Uuid,
    language: Option<String>,
    #[serde(default)]
    ai_draft: bool,
}
#[expect(clippy::too_many_arguments)]
async fn insert(
    tx: &mut Tx,
    ctx: &Ctx,
    item: &ItemRow,
    key: &ItemKey,
    template: (Uuid, Value),
    language: &str,
    content: &Content,
    parent: Option<Uuid>,
) -> Result<StatementRow> {
    let row: StatementRow = sqlx::query_as(
        "INSERT INTO statements (id, department_id, item_id, template_id, template, language, supplementary_to, created_by)
         VALUES ($1,$2,$3,$4,CASE WHEN $7 IS NULL THEN $5 ELSE neutral_template($5) END,$6,$7,$8) RETURNING *",
    )
    .bind(Uuid::new_v4())
    .bind(item.department_id)
    .bind(item.id)
    .bind(template.0)
    .bind(template.1)
    .bind(language)
    .bind(parent)
    .bind(ctx.user_id())
    .fetch_one(&mut **tx)
    .await?;
    statements::add_version(tx, key, &row, 1, content, Some(ctx.user_id()), None, &[]).await?;
    Ok(row)
}
async fn create(ctx: Ctx, Id(id): Id, Body(b): Body<Create>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (item, role) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Operator).await?;
    item.require_live()?;
    if item.generation == 0 {
        return Err(AppError::conflict("item_processing", "This item has not been read yet."));
    }
    let key = ItemKey::load(&mut tx, &ctx.state, &item).await?;
    let t = template(&mut tx, b.template_id).await?;
    if t.department_id.is_some_and(|d| d != item.department_id) {
        return Err(AppError::not_found());
    }
    let language = check_language(b.language.as_deref().unwrap_or(&t.language))?;
    let row = insert(&mut tx, &ctx, &item, &key, (t.id, t.value()), &language, &Content::default(), None).await?;
    if b.ai_draft {
        super::renditions::require_words(&mut tx, &item).await?;
        let job = NewJob {
            asked: true,
            department: Some(item.department_id),
            item: Some(id),
            target: Some(row.id),
            kind: "statement_draft",
            params: json!({"statement_id": row.id}),
            requested_by: Some(ctx.user_id()),
        };
        jobs::enqueue(&mut tx, job).await?;
    }
    tx.emit(LiveEvent::Item { id, by: None });
    done(tx, &ctx, Open { item, role, key, row }, "statement.created", json!({"ai_draft": b.ai_draft})).await
}

async fn get(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Viewer, &[]).await?;
    let v = statements::value(&mut tx, &ctx.state, &o.key, &o.item, o.role, &o.row, Some(&ctx.access)).await?;
    viewed(&mut tx, &ctx, &o.item, "item.statement_view");
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct Put {
    header: Map<String, Value>,
    blocks: Vec<BlockInput>,
    expected_version: i32,
    /// For every place that the blocks cite, the revision of that Segment as the person had it before him. One that he saw is no
    /// longer in the transcript is left out. Looked at for the blocks that this request changes.
    seen_segments: seen::Places,
}

async fn known_segments(tx: &mut Tx, item: Uuid) -> Result<HashSet<Uuid>> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM segments WHERE item_id = $1").bind(item).fetch_all(&mut **tx).await?;
    Ok(ids.into_iter().collect())
}
fn check_header(template: &Value, header: &Map<String, Value>) -> Result<()> {
    let keys: HashSet<&str> = template["header_fields"].as_array().into_iter().flatten().filter_map(|f| f["key"].as_str()).collect();
    let ok = header.iter().all(|(k, v)| keys.contains(k.as_str()) && v.as_str().is_some_and(|s| s.chars().count() <= 1000));
    if ok { Ok(()) } else { Err(AppError::invalid("The particulars hold an unknown field or a value that is too long.")) }
}
fn check_blocks(blocks: &[Block], known: &HashSet<Uuid>) -> Result<()> {
    let mut ids = HashSet::new();
    let long = |t: &Option<String>| t.as_ref().is_some_and(|s| s.chars().count() > 20_000);
    for b in blocks {
        let shape = match b.kind.as_str() {
            "qa" => b.question.is_some() && b.answer.is_some() && b.text.is_none(),
            "para" => b.text.is_some() && b.question.is_none() && b.answer.is_none(),
            _ => false,
        };
        if !shape || b.id.is_empty() || b.id.len() > 64 || !ids.insert(&b.id) || long(&b.question) || long(&b.answer) || long(&b.text) {
            return Err(AppError::invalid("A part of the statement is not valid."));
        }
        if !b.segment_ids.iter().all(|s| known.contains(s)) {
            return Err(AppError::invalid("A part of the statement points to a place that is not in this item."));
        }
    }
    if blocks.len() > 2000 { Err(AppError::invalid("A statement can have at most 2000 parts.")) } else { Ok(()) }
}

async fn put(ctx: Ctx, Id(id): Id, Body(b): Body<Put>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Operator, &["draft", "in_review"]).await?;
    if !jobs::drafting(&mut tx, &ctx.state, id).await?.is_null() {
        return Err(AppError::conflict("drafting", "The first draft is still being written."));
    }
    if o.row.version != b.expected_version {
        return Err(AppError::conflict("version_conflict", "Someone else saved this statement. Reload it and try again."));
    }
    check_header(&o.row.template, &b.header)?;
    let sent: Vec<Block> = b.blocks.into_iter().map(Block::from).collect();
    check_blocks(&sent, &known_segments(&mut tx, o.item.id).await?)?;
    let (old, _, calls) = statements::content(&mut tx, &o.key, id, o.row.version).await?;
    let before: HashMap<&str, &Block> = old.blocks.iter().map(|x| (x.id.as_str(), x)).collect();
    let same = |x: &Block| before.get(x.id.as_str()).is_some_and(|p| p.wording() == x.wording() && p.segment_ids == x.segment_ids);
    let cited = sent.iter().filter(|x| !same(x)).flat_map(|x| x.segment_ids.iter().copied()).collect();
    let known = old.blocks.iter().flat_map(|x| x.segment_ids.iter().copied()).collect();
    seen::places(&mut tx, o.item.id, &b.seen_segments, &cited, &known).await?;
    let mut blocks: Vec<Block> = sent
        .into_iter()
        .map(|x| {
            // Wording that a person changed is that person's, whatever the browser says.
            let untouched = before.get(x.id.as_str()).filter(|p| p.wording() == x.wording());
            Block { origin: untouched.map_or("human".into(), |p| p.origin.clone()), ..x }
        })
        .collect();
    let unnamed = Unnamed::load(&mut tx, &o.item, &o.row).await?;
    let drafted = statements::drafted(&mut tx, &o.key, id).await?;
    let earlier = traces::unmarked(&mut tx, &o.key, id, &old.marks_removed).await?;
    let spoken = traces::spoken(&mut tx, &o.key, unnamed.places(old.blocks.iter().chain(&earlier))).await?;
    let version = o.row.version + 1;
    let save = Save { old: &old.blocks, drafted: &drafted, earlier: &earlier, spoken: &spoken, by: ctx.user_id(), version };
    let settled = unnamed.saved(&save, &mut blocks);
    for (block, segments) in &settled.rewritten {
        confirmed(&mut tx, &o, version, block, segments, "rewritten");
    }
    for r in &settled.removed {
        let detail = json!({"statement_id": id, "version": version, "block_id": r.block_id, "segment_ids": r.segment_ids, "how": r.how,
            "moved_to": r.moved_to, "confirmed": r.confirmed});
        tx.audit(Some(o.row.department_id), "statement.speaker_mark_removed", ("item", o.row.item_id), detail);
    }
    let mut marks_removed = old.marks_removed;
    marks_removed.extend(settled.removed);
    let content = Content { header: b.header, blocks, gaps: old.gaps, marks_removed };
    let ai = content.blocks.iter().filter(|x| x.origin == "ai").count();
    statements::add_version(&mut tx, &o.key, &o.row, version, &content, Some(ctx.user_id()), None, &calls).await?;
    let detail = json!({"blocks": content.blocks.len(), "blocks_from_ai_unchanged": ai});
    done(tx, &ctx, o, "statement.saved", detail).await
}

async fn submit(ctx: Ctx, Id(id): Id, Body(b): Body<Expected>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Operator, &["draft"]).await?;
    if !jobs::drafting(&mut tx, &ctx.state, id).await?.is_null() {
        return Err(AppError::conflict("drafting", "The first draft is still being written."));
    }
    let (content, sha, _) = o.seen(&mut tx, b.expected_version).await?;
    if content.blocks.is_empty() {
        return Err(AppError::conflict("incomplete", "The statement has no text yet."));
    }
    let empty = |k: &str| content.header.get(k).and_then(Value::as_str).is_none_or(|v| v.trim().is_empty());
    let missing: Vec<&str> = o.row.template["header_fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["required"] == true && empty(f["key"].as_str().unwrap_or("")))
        .filter_map(|f| f["label"].as_str())
        .collect();
    if !missing.is_empty() {
        return Err(AppError::conflict("incomplete", format!("Fill in first: {}.", missing.join(", "))));
    }
    sqlx::query("UPDATE statements SET status = 'in_review', returned_reason_sealed = NULL, submitted_sha256 = $2 WHERE id = $1")
        .bind(id)
        .bind(&sha)
        .execute(&mut *tx)
        .await?;
    done(tx, &ctx, o, "statement.submitted", json!({"content_sha256": sha})).await
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Correction {
    block_id: String,
    before: String,
    after: String,
}
#[derive(Deserialize, JsonSchema)]
struct Readback {
    expected_version: i32,
    language: String,
    /// officer_read, interpreter or self_read
    method: String,
    interpreter_name: Option<String>,
    #[serde(default)]
    corrections: Vec<Correction>,
    /// The person confirmed that the statement is right.
    confirmed: bool,
}
async fn readback(ctx: Ctx, Id(id): Id, Body(b): Body<Readback>) -> Result<Json<Value>> {
    if !b.confirmed {
        return Err(AppError::invalid("Record the read-back only after the person has confirmed the statement."));
    }
    if !["officer_read", "interpreter", "self_read"].contains(&b.method.as_str()) {
        return Err(AppError::invalid("Unknown way of reading back."));
    }
    let language = check_language(&b.language)?;
    let interpreter = b
        .interpreter_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| require_text(n, "The interpreter's name", 120))
        .transpose()?;
    if b.method == "interpreter" && interpreter.is_none() {
        return Err(AppError::invalid("Give the interpreter's name."));
    }
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Operator, &["in_review"]).await?;
    let (mut content, mut sha, calls) = o.seen(&mut tx, b.expected_version).await?;
    require_confirmed(&mut tx, &o.item, &o.row, &content).await?;
    let mut version = o.row.version;
    if !b.corrections.is_empty() {
        let unnamed = Unnamed::load(&mut tx, &o.item, &o.row).await?;
        for c in &b.corrections {
            let block = content
                .blocks
                .iter_mut()
                .find(|x| x.id == c.block_id)
                .ok_or_else(|| AppError::invalid("A correction names a part that does not exist."))?;
            if block.answer_mut().as_deref() != Some(c.before.as_str()) {
                return Err(AppError::conflict(
                    "version_conflict",
                    "The statement changed since the read-back began. Reload it and try again.",
                ));
            }
            if c.after.chars().count() > 20_000 {
                return Err(AppError::invalid("A correction is too long."));
            }
            *block.answer_mut() = Some(c.after.clone());
            block.origin = "human".into();
            // The person whose statement it is has just said how it should read.
            unnamed.confirm(block, ctx.user_id(), "readback");
            let segments = unnamed.segments(block);
            if !segments.is_empty() {
                confirmed(&mut tx, &o, version + 1, &c.block_id, &segments, "readback");
            }
        }
        version += 1;
        statements::add_version(
            &mut tx,
            &o.key,
            &o.row,
            version,
            &content,
            Some(ctx.user_id()),
            Some("Corrected during read-back"),
            &calls,
        )
        .await?;
        sha = statements::content(&mut tx, &o.key, id, version).await?.1;
    }
    let row = Uuid::new_v4();
    let detail = o.key.seal_json(
        "readbacks",
        "detail",
        row,
        &json!({"interpreter_name": interpreter, "corrections": b.corrections, "confirmed": b.confirmed}),
    )?;
    let at: time::OffsetDateTime = sqlx::query_scalar("INSERT INTO readbacks (id, statement_id, department_id, item_id, version, language, method, detail_sealed, recorded_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING created_at")
        .bind(row)
        .bind(id)
        .bind(o.row.department_id)
        .bind(o.row.item_id)
        .bind(version)
        .bind(&language)
        .bind(&b.method)
        .bind(detail)
        .bind(ctx.user_id())
        .fetch_one(&mut *tx)
        .await?;
    let record = json!({"id": row, "version": version, "language": language, "method": b.method, "interpreter_name": interpreter,
        "corrections": b.corrections, "confirmed": b.confirmed, "at": text(at), "by": {"id": ctx.user_id()}});
    let record = sha256_hex(statements::readback_record(&o.key, id, &record).as_bytes());
    set_status(&mut tx, id, "read_back").await?;
    done(
        tx,
        &ctx,
        o,
        "statement.read_back",
        json!({"method": b.method, "language": language, "corrections": b.corrections.len(), "content_sha256": sha, "readback_id": row, "record_sha256": record}),
    )
    .await
}

#[derive(Deserialize, JsonSchema)]
struct Lock {
    /// The version that the person has read.
    expected_version: i32,
    /// How many signatures of this version he has seen (the length of Statement.signatures).
    expected_signatures: i64,
}
async fn lock(ctx: Ctx, Id(id): Id, Body(b): Body<Lock>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Admin, &["signed"]).await?;
    let (content, _, _) = o.seen(&mut tx, b.expected_version).await?;
    seen::signatures(&mut tx, id, o.row.version, b.expected_signatures).await?;
    require_confirmed(&mut tx, &o.item, &o.row, &content).await?;
    require_signed(&mut tx, id).await?;
    records::require_sound(&mut tx, &ctx.state, &o.item).await?;
    let own_edit = signoff::check(&mut tx, &ctx.access, &o.item, Work::Statement(id)).await?;
    let v = statements::value(&mut tx, &ctx.state, &o.key, &o.item, o.role, &o.row, None).await?;
    let at: time::OffsetDateTime = sqlx::query_scalar("SELECT now()").fetch_one(&mut *tx).await?;
    let document =
        canonical(&statements::lock_document(statements::LOCK_FORMAT, &v, &v["other_unlocked"], o.item.department_id, ctx.user_id(), at));
    let sha = sha256_hex(document.as_bytes());
    let signature = ctx.state.signing.sign(statements::lock_message(id, &sha).as_bytes());
    sqlx::query(
        "UPDATE statements SET status = 'locked', locked_at = $5, locked_by = $2, sha256 = $3, lock_signature = $4, lock_document_sealed = $6 WHERE id = $1",
    )
    .bind(id)
    .bind(ctx.user_id())
    .bind(&sha)
    .bind(&signature)
    .bind(at)
    .bind(o.key.seal("statements", "lock_document", id, &document)?)
    .execute(&mut *tx)
    .await?;
    webhooks::queue(
        &mut tx,
        o.item.department_id,
        "statement.locked",
        json!({"item_id": o.item.id, "statement_id": id, "status": "locked"}),
    )
    .await?;
    let ids = |list: &Value, field: &str| list.as_array().into_iter().flatten().map(|x| x[field].clone()).collect::<Vec<_>>();
    let detail = json!({"sha256": sha, "content_sha256": v["content_sha256"], "self_certified": own_edit,
        "other_unlocked": ids(&v["other_unlocked"], "id"), "signed_without_handover": ids(&v["signed_without_handover"], "signature_id")});
    done(tx, &ctx, o, "statement.locked", detail).await
}

async fn versions(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Viewer, &[]).await?;
    let versions = statements::versions(&mut tx, &o.key, id).await?;
    viewed(&mut tx, &ctx, &o.item, "item.statement_view");
    tx.commit().await?;
    Ok(Json(list(versions)))
}

async fn supplementary(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Operator, &[]).await?;
    if o.row.status != "locked" {
        return Err(AppError::conflict("not_locked", "Change this statement instead: it is not locked yet."));
    }
    records::hold(&mut tx, o.item.id).await?.require_live()?;
    let (content, _, _) = statements::content(&mut tx, &o.key, id, o.row.version).await?;
    let template: Uuid = sqlx::query_scalar("SELECT template_id FROM statements WHERE id = $1").bind(id).fetch_one(&mut *tx).await?;
    let fresh = Content { header: content.header, ..Default::default() };
    let row = insert(&mut tx, &ctx, &o.item, &o.key, (template, o.row.template.clone()), &o.row.language, &fresh, Some(id)).await?;
    tx.emit(LiveEvent::Item { id: o.item.id, by: None });
    done(tx, &ctx, Open { row, ..o }, "statement.created", json!({"supplementary_to": id})).await
}
