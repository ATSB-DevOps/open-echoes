//! Translations, summaries, extracted facts and translated files made from an item.

use super::ItemKey;
use super::made_from::{CORRECTIONS, Now, SPEAKERS, TRANSCRIPT};
use crate::authz::ItemRow;
use crate::blob;
use crate::error::{AppError, Result};
use crate::jobs::JobRow;
use crate::state::AppState;
use crate::util::{People, error_value, text};
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use std::collections::{HashMap, HashSet};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(FromRow, Clone)]
pub struct RenditionRow {
    pub id: Uuid,
    pub department_id: Uuid,
    pub item_id: Uuid,
    pub kind: String,
    pub language: String,
    pub status: String,
    pub source_version: i32,
    /// The pass of the transcript that it was made from. None: not known, for one from before migration 0021.
    pub pass: Option<i32>,
    pub content_sealed: Option<Vec<u8>>,
    pub blob_id: Option<Uuid>,
    pub model: Option<String>,
    pub model_call_ids: Vec<Uuid>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub created_at: OffsetDateTime,
}

pub const STALE: &str = "rendition_stale";
pub const EARLIER: &str = "earlier_transcript";
/// Said in differs of a translation that has no line for a part of the transcript.
const MISSING: &str = "missing";
/// A line l is old when its source line s is not the one that it was held against: changed, or joined to another.
const OLD: &str = "(l.source_revision <> s.revision OR s.merged_into IS NOT NULL)";
/// Those finished renditions of the item that no longer say what the transcript says, or belong to another pass. A translation is stale when one of its
/// lines is, or when the transcript has words without a line.
pub async fn stale(conn: &mut PgConnection, item: &ItemRow) -> Result<HashSet<Uuid>> {
    let sql = format!(
        "SELECT r.id FROM renditions r WHERE r.item_id = $1 AND r.status = 'done' AND (r.pass IS DISTINCT FROM $3 OR (r.kind <> 'translation' AND r.source_version <> $2)
           OR r.kind = 'translation' AND (EXISTS (SELECT 1 FROM rendition_segments l JOIN segments s ON s.id = l.segment_id
             WHERE l.rendition_id = r.id AND {OLD})
           OR EXISTS (SELECT 1 FROM segments s WHERE s.item_id = $1 AND s.generation = $3 AND s.merged_into IS NULL AND s.word_count > 0
             AND NOT EXISTS (SELECT 1 FROM rendition_segments l WHERE l.rendition_id = r.id AND l.segment_id = s.id))))"
    );
    let ids: Vec<Uuid> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(item.id).bind(item.text_version).bind(item.generation).fetch_all(conn).await?;
    Ok(ids.into_iter().collect())
}
/// How a rendition stands to what it was made from.
pub struct Standing {
    /// The words are no longer right: those of the transcript, or for a file also those that a person corrected in its translation.
    pub stale: bool,
    /// Anything that went into it has changed. None: not known, for a file from before this was noted.
    pub outdated: Option<bool>,
    pub differs: Vec<&'static str>,
}
impl Standing {
    fn write(&self, v: &mut Value) {
        v["stale"] = self.stale.into();
        v["outdated"] = json!(self.outdated);
        v["differs"] = json!(self.differs);
    }
}
pub async fn standing(conn: &mut PgConnection, now: &mut Now<'_>, stale: &HashSet<Uuid>, r: &RenditionRow) -> Result<Standing> {
    let old = stale.contains(&r.id);
    let file = r.kind == "translated_file";
    if r.status != "done" || !(old || file) {
        return Ok(Standing { stale: false, outdated: Some(false), differs: vec![] });
    }
    let job: Option<JobRow> = sqlx::query_as("SELECT * FROM jobs WHERE target_id = $1 ORDER BY created_at DESC LIMIT 1")
        .bind(r.id)
        .fetch_optional(&mut *conn)
        .await?;
    let found = match job {
        Some(job) => now.differs(conn, &job).await?,
        None => None,
    };
    let known = found.is_some();
    let mut differs = found.unwrap_or_default();
    if old && differs.is_empty() {
        // From before this was noted the transcript is all that is known. Else nothing has changed: a line was never translated.
        differs.push(if known { MISSING } else { TRANSCRIPT });
    }
    let stale = old || file && differs.iter().any(|d| [TRANSCRIPT, SPEAKERS, CORRECTIONS].contains(d));
    Ok(Standing { stale, outdated: (known || old).then_some(!differs.is_empty()), differs })
}
/// What was made from an earlier pass, or from one that is not known, does not leave Echoes: beside it would stand the text,
/// the people, the warnings and the certificate of another reading.
fn require_pass(item: &ItemRow, r: &RenditionRow) -> Result<()> {
    if r.pass == Some(item.generation) {
        return Ok(());
    }
    Err(AppError::conflict(EARLIER, "This belongs to an earlier transcript. Make a new one."))
}
/// Nothing leaves Echoes on an out-of-date basis unless whoever asks says so.
pub async fn require_current(conn: &mut PgConnection, item: &ItemRow, r: &RenditionRow, allowed: bool) -> Result<bool> {
    require_pass(item, r)?;
    let old = stale(conn, item).await?.contains(&r.id);
    if old && !allowed {
        return Err(AppError::conflict(
            STALE,
            "This does not match the transcript as it is now: something in it was changed afterwards, or a part has no translation. Make it again, or ask for the out-of-date one expressly.",
        ));
    }
    Ok(old)
}
/// The same for a translated file, which also contains what people corrected in the translation.
pub async fn require_current_file(
    conn: &mut PgConnection,
    state: &AppState,
    item: &ItemRow,
    r: &RenditionRow,
    allowed: bool,
) -> Result<Standing> {
    require_pass(item, r)?;
    let old = stale(&mut *conn, item).await?;
    let mut now = Now::new(&mut *conn, state, item).await?;
    let found = standing(conn, &mut now, &old, r).await?;
    if found.stale && !allowed {
        return Err(AppError::conflict(
            STALE,
            "The transcript, or a line of its translation, was changed after this file was made. Make it again, or ask for the out-of-date one expressly.",
        ));
    }
    Ok(found)
}

pub async fn row(conn: &mut PgConnection, id: Uuid) -> Result<RenditionRow> {
    sqlx::query_as("SELECT * FROM renditions WHERE id = $1").bind(id).fetch_optional(conn).await?.ok_or_else(AppError::not_found)
}

pub async fn summaries(
    conn: &mut PgConnection,
    item: &ItemRow,
    now: &mut Now<'_>,
    warnings: &mut HashMap<Option<Uuid>, Vec<Value>>,
) -> Result<Vec<Value>> {
    let rows: Vec<RenditionRow> =
        sqlx::query_as("SELECT * FROM renditions WHERE item_id = $1 ORDER BY created_at DESC").bind(item.id).fetch_all(&mut *conn).await?;
    let stale = stale(&mut *conn, item).await?;
    let mut out = vec![];
    for r in &rows {
        let warnings = warnings.remove(&Some(r.id)).unwrap_or_default();
        let mut v = json!({"id": r.id, "kind": r.kind, "language": r.language, "status": r.status, "created_at": text(r.created_at), "warnings": warnings, "earlier": r.pass != Some(item.generation)});
        standing(&mut *conn, now, &stale, r).await?.write(&mut v);
        out.push(v);
    }
    Ok(out)
}

#[derive(FromRow)]
struct Line {
    segment_id: Uuid,
    machine_sealed: Option<Vec<u8>>,
    text_sealed: Option<Vec<u8>>,
    edited: bool,
    revision: i32,
    source_revision: i32,
    stale: bool,
}
impl Line {
    fn value(&self, key: &ItemKey, rendition: Uuid) -> Result<Value> {
        Ok(json!({"segment_id": self.segment_id, "text": self.current(key, rendition)?, "edited": self.edited, "revision": self.revision,
            "source_revision": self.source_revision, "stale": self.stale}))
    }
    fn current(&self, key: &ItemKey, rendition: Uuid) -> Result<String> {
        let row = line_row(rendition, self.segment_id);
        Ok(match key.open("rendition_segments", "text", &row, &self.text_sealed)? {
            Some(t) => t,
            None => key.open("rendition_segments", "machine", &row, &self.machine_sealed)?.unwrap_or_default(),
        })
    }
}

pub fn line_row(rendition: Uuid, segment: Uuid) -> String {
    format!("{rendition}:{segment}")
}

fn revision_row(rendition: Uuid, segment: Uuid, revision: i32) -> String {
    format!("{rendition}:{segment}:{revision}")
}
#[expect(clippy::too_many_arguments)]
async fn add_revision(
    conn: &mut PgConnection,
    key: &ItemKey,
    department: Uuid,
    line: (Uuid, Uuid),
    revision: i32,
    text: &str,
    author: Option<Uuid>,
    at: Option<OffsetDateTime>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO rendition_line_revisions (rendition_id, segment_id, revision, department_id, item_id, text_sealed, author_id, created_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,coalesce($8, now()))",
    )
    .bind(line.0)
    .bind(line.1)
    .bind(revision)
    .bind(department)
    .bind(key.item)
    .bind(key.seal("rendition_line_revisions", "text", revision_row(line.0, line.1, revision), text)?)
    .bind(author)
    .bind(at)
    .execute(conn)
    .await?;
    Ok(())
}

/// The parts of the transcript that the value of a rendition names.
pub fn cited(v: &Value) -> Vec<Uuid> {
    let list = |name: &str| v[name].as_array().into_iter().flatten();
    let entries = list("points").chain(list("entities")).flat_map(|e| e["segment_ids"].as_array().into_iter().flatten());
    list("segments").map(|l| &l["segment_id"]).chain(entries).filter_map(|id| id.as_str()?.parse().ok()).collect()
}

/// Replaces the text of a line and keeps what it said before. Returns the earlier text and the new revision number.
/// The caller holds the item. `line` is the segment and the revision that the person saw. `source_revision` is the source as the person saw it, so the line is up to date again.
pub async fn edit_line(
    conn: &mut PgConnection,
    key: &ItemKey,
    r: &RenditionRow,
    line: (Uuid, i32),
    source_revision: i32,
    text: &str,
    author: Uuid,
) -> Result<(String, i32)> {
    type Before = (Option<Vec<u8>>, Option<Vec<u8>>, bool, i32, Option<Uuid>, Option<OffsetDateTime>);
    let (segment, expected) = line;
    let before: Option<Before> = sqlx::query_as(
        "SELECT machine_sealed, text_sealed, edited, revision, edited_by, edited_at FROM rendition_segments WHERE rendition_id = $1 AND segment_id = $2",
    )
    .bind(r.id)
    .bind(segment)
    .fetch_optional(&mut *conn)
    .await?;
    let (machine_sealed, text_sealed, edited, mut revision, by, at) = before.ok_or_else(AppError::not_found)?;
    let line = Line { segment_id: segment, machine_sealed, text_sealed, edited, revision, source_revision, stale: false };
    let old = line.current(key, r.id)?;
    if edited && revision == 1 {
        // Corrected before revisions were kept.
        revision = 2;
        add_revision(&mut *conn, key, r.department_id, (r.id, segment), revision, &old, by, at).await?;
    }
    if revision != expected {
        return Err(AppError::conflict("revision_conflict", "Someone else changed this line. Reload it and try again."));
    }
    revision += 1;
    add_revision(&mut *conn, key, r.department_id, (r.id, segment), revision, text, Some(author), None).await?;
    sqlx::query(
        "UPDATE rendition_segments SET text_sealed = $3, edited = true, edited_by = $4, edited_at = now(), source_revision = $5, revision = $6
         WHERE rendition_id = $1 AND segment_id = $2",
    )
    .bind(r.id)
    .bind(segment)
    .bind(key.seal("rendition_segments", "text", line_row(r.id, segment), text)?)
    .bind(author)
    .bind(source_revision)
    .bind(revision)
    .execute(conn)
    .await?;
    Ok((old, revision))
}

/// Every text a line has had, the machine's first.
pub async fn line_history(conn: &mut PgConnection, key: &ItemKey, r: &RenditionRow, segment: Uuid) -> Result<Vec<Value>> {
    type First = (Option<Vec<u8>>, Option<Vec<u8>>, bool, i32, Option<Uuid>, Option<OffsetDateTime>, Option<OffsetDateTime>);
    let first: Option<First> = sqlx::query_as(
        "SELECT machine_sealed, text_sealed, edited, revision, edited_by, edited_at,
           (SELECT max(finished_at) FROM jobs WHERE target_id = $1 AND status = 'done') FROM rendition_segments WHERE rendition_id = $1 AND segment_id = $2",
    )
    .bind(r.id)
    .bind(segment)
    .fetch_optional(&mut *conn)
    .await?;
    let (machine, corrected, edited, revision, by, at, made) = first.ok_or_else(AppError::not_found)?;
    let rows: Vec<(i32, Vec<u8>, Option<Uuid>, OffsetDateTime)> = sqlx::query_as(
        "SELECT revision, text_sealed, author_id, created_at FROM rendition_line_revisions WHERE rendition_id = $1 AND segment_id = $2 ORDER BY revision",
    )
    .bind(r.id)
    .bind(segment)
    .fetch_all(&mut *conn)
    .await?;
    let people = People::load(conn, rows.iter().map(|r| r.2).chain([by])).await?;
    let mut out = vec![
        json!({"rev": 1, "text": key.open("rendition_segments", "machine", line_row(r.id, segment), &machine)?.unwrap_or_default(), "source": "machine",
        "author": null, "at": text(made.unwrap_or(r.created_at))}),
    ];
    if edited && revision == 1 {
        out.push(json!({"rev": 2, "text": key.open("rendition_segments", "text", line_row(r.id, segment), &corrected)?.unwrap_or_default(), "source": "human",
            "author": people.get(by), "at": text(at.unwrap_or(r.created_at))}));
    }
    for (revision, sealed, author, at) in rows {
        let body = key.open("rendition_line_revisions", "text", revision_row(r.id, segment, revision), &Some(sealed))?;
        out.push(json!({"rev": revision, "text": body, "source": "human", "author": people.get(author), "at": text(at)}));
    }
    Ok(out)
}

fn line_columns() -> String {
    format!(
        "l.segment_id, l.machine_sealed, l.text_sealed, l.edited, CASE WHEN l.edited THEN greatest(l.revision, 2) ELSE l.revision END AS revision,
         l.source_revision, {OLD} AS stale"
    )
}

/// The translated lines in the order of the source.
pub async fn lines(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Vec<Value>> {
    let sql = format!(
        "SELECT {} FROM rendition_segments l JOIN segments s ON s.id = l.segment_id WHERE l.rendition_id = $1 ORDER BY s.idx, s.id",
        line_columns()
    );
    let rows: Vec<Line> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id).fetch_all(conn).await?;
    rows.into_iter().map(|l| l.value(key, id)).collect()
}

/// The latest line of every segment of the present transcript in this language, whichever translation it stands in. What a
/// person wrote about the source as it is now goes before all that a machine made.
pub async fn latest_lines(conn: &mut PgConnection, key: &ItemKey, item: &ItemRow, language: &str) -> Result<Vec<Value>> {
    #[derive(FromRow)]
    struct Found {
        rendition_id: Uuid,
        #[sqlx(flatten)]
        line: Line,
    }
    let sql = format!(
        "SELECT * FROM (SELECT DISTINCT ON (l.segment_id) l.rendition_id, s.idx, {} FROM rendition_segments l
           JOIN renditions t ON t.id = l.rendition_id AND t.kind = 'translation' AND t.status = 'done' AND t.language = $2
           JOIN segments s ON s.id = l.segment_id AND s.generation = $3 AND s.merged_into IS NULL
           WHERE l.item_id = $1
           ORDER BY l.segment_id, (l.edited AND l.source_revision = s.revision) DESC, greatest(l.edited_at, t.created_at) DESC) x ORDER BY idx, segment_id",
        line_columns()
    );
    let rows: Vec<Found> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(item.id).bind(language).bind(item.generation).fetch_all(conn).await?;
    rows.into_iter()
        .map(|f| {
            let mut v = f.line.value(key, f.rendition_id)?;
            v["rendition_id"] = json!(f.rendition_id);
            Ok(v)
        })
        .collect()
}

/// The lines that people corrected, of one rendition or of all of the item, in a fixed order, each with the revision of its
/// source that it was held against.
pub async fn corrected(conn: &mut PgConnection, key: &ItemKey, rendition: Option<Uuid>) -> Result<Value> {
    let rows: Vec<(Uuid, Uuid, Option<Vec<u8>>, i32)> = sqlx::query_as(
        "SELECT rendition_id, segment_id, text_sealed, source_revision FROM rendition_segments
         WHERE item_id = $1 AND edited AND ($2::uuid IS NULL OR rendition_id = $2) ORDER BY rendition_id, segment_id",
    )
    .bind(key.item)
    .bind(rendition)
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|(r, s, sealed, source)| Ok(json!([r, s, key.open("rendition_segments", "text", line_row(*r, *s), sealed)?, source])))
        .collect()
}

/// Takes what people corrected in earlier translations into this new one, for every line whose source is still the same.
/// Returns how many, and the lines whose source has changed since, where the correction stays behind.
pub async fn carry(conn: &mut PgConnection, key: &ItemKey, r: &RenditionRow) -> Result<(usize, Vec<Uuid>)> {
    type Corrected = (Uuid, Uuid, Option<Vec<u8>>, Option<Uuid>, Option<OffsetDateTime>, bool);
    let rows: Vec<Corrected> = sqlx::query_as(
        "SELECT DISTINCT ON (l.segment_id) l.segment_id, l.rendition_id, l.text_sealed, l.edited_by, l.edited_at, l.source_revision = n.source_revision
         FROM rendition_segments l JOIN renditions t ON t.id = l.rendition_id AND t.kind = 'translation' AND t.status = 'done' AND t.language = $3
         JOIN rendition_segments n ON n.rendition_id = $1 AND n.segment_id = l.segment_id
         WHERE l.item_id = $2 AND l.rendition_id <> $1 AND l.edited
         ORDER BY l.segment_id, (l.source_revision = n.source_revision) DESC, l.edited_at DESC",
    )
    .bind(r.id)
    .bind(r.item_id)
    .bind(&r.language)
    .fetch_all(&mut *conn)
    .await?;
    let (mut kept, mut left) = (0, vec![]);
    for (segment, from, sealed, by, at, same) in rows {
        if !same {
            left.push(segment);
            continue;
        }
        let text = key.open("rendition_segments", "text", line_row(from, segment), &sealed)?.unwrap_or_default();
        add_revision(&mut *conn, key, r.department_id, (r.id, segment), 2, &text, by, at).await?;
        sqlx::query(
            "UPDATE rendition_segments SET text_sealed = $3, edited = true, edited_by = $4, edited_at = $5, revision = 2 WHERE rendition_id = $1 AND segment_id = $2",
        )
        .bind(r.id)
        .bind(segment)
        .bind(key.seal("rendition_segments", "text", line_row(r.id, segment), &text)?)
        .bind(by)
        .bind(at)
        .execute(&mut *conn)
        .await?;
        kept += 1;
    }
    Ok((kept, left))
}

/// What the audit log holds a mark of: a finished rendition with every text its lines have had. None before it is finished.
pub async fn record(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Option<Value>> {
    let r = row(&mut *conn, id).await?;
    if r.status != "done" {
        return Ok(None);
    }
    #[derive(FromRow)]
    struct Row {
        segment_id: Uuid,
        machine_sealed: Option<Vec<u8>>,
        text_sealed: Option<Vec<u8>>,
        edited: bool,
        edited_by: Option<Uuid>,
        edited_at: Option<OffsetDateTime>,
        revision: i32,
        source_revision: i32,
        model_call_id: Option<Uuid>,
    }
    let rows: Vec<Row> = sqlx::query_as("SELECT * FROM rendition_segments WHERE rendition_id = $1 ORDER BY segment_id")
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
    let mut lines = vec![];
    for l in rows {
        let place = line_row(id, l.segment_id);
        lines.push(json!([
            l.segment_id,
            key.open("rendition_segments", "machine", &place, &l.machine_sealed)?,
            key.open("rendition_segments", "text", &place, &l.text_sealed)?,
            l.edited,
            l.edited_by,
            l.edited_at.map(text),
            l.revision,
            l.source_revision,
            l.model_call_id
        ]));
    }
    let rows: Vec<(Uuid, i32, Vec<u8>, Option<Uuid>, OffsetDateTime)> = sqlx::query_as(
        "SELECT segment_id, revision, text_sealed, author_id, created_at FROM rendition_line_revisions WHERE rendition_id = $1 ORDER BY segment_id, revision",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let mut earlier = vec![];
    for (segment, revision, sealed, author, at) in rows {
        let body = key.open("rendition_line_revisions", "text", revision_row(id, segment, revision), &Some(sealed))?;
        earlier.push(json!([segment, revision, body, author, text(at)]));
    }
    let file: Option<String> = sqlx::query_scalar("SELECT sha256 FROM blobs WHERE id = $1").bind(r.blob_id).fetch_optional(conn).await?;
    let content: Option<Value> = r.content_sealed.as_ref().map(|c| key.open_json("renditions", "content", id, c)).transpose()?;
    Ok(Some(json!([
        r.id,
        r.item_id,
        r.kind,
        r.language,
        r.source_version,
        r.model,
        r.model_call_ids,
        text(r.created_at),
        content,
        file,
        lines,
        earlier
    ])))
}

/// The flat object of GET /renditions/{id}.
pub async fn value(conn: &mut PgConnection, state: &AppState, key: &ItemKey, item: &ItemRow, r: &RenditionRow) -> Result<Value> {
    let calls = super::model_calls(&mut *conn, &r.model_call_ids).await?;
    let stale = stale(&mut *conn, item).await?;
    let mut now = Now::new(&mut *conn, state, item).await?;
    let standing = standing(&mut *conn, &mut now, &stale, r).await?;
    let mut v = json!({
        "id": r.id, "item_id": r.item_id, "kind": r.kind, "language": r.language, "status": r.status,
        "created_at": text(r.created_at), "model": r.model, "earlier": r.pass != Some(item.generation),
        // One that is finished has no reason for not being so.
        "error": if r.status == "done" { Value::Null } else { error_value(&r.error_code, &r.error_message) },
        "model_calls": r.model_call_ids.iter().filter_map(|id| calls.get(id)).collect::<Vec<_>>(),
    });
    standing.write(&mut v);
    let content: Option<Value> = r.content_sealed.as_ref().map(|c| key.open_json("renditions", "content", r.id, c)).transpose()?;
    match r.kind.as_str() {
        "translation" => {
            let lines = lines(conn, key, r.id).await?;
            if let Some(differ) = content.as_ref().and_then(|c| c["numbers_differ"].as_array()) {
                // What a person has written since is no longer the machine's.
                let open = |id: &&Value| lines.iter().any(|l| l["segment_id"] == **id && l["edited"] == false);
                v["numbers_differ"] = differ.iter().filter(open).cloned().collect();
            }
            v["segments"] = lines.into();
            if let Some(left) = content.as_ref().map(|c| &c["corrections_left"]).filter(|l| l.is_array()) {
                v["corrections_left"] = left.clone();
            }
        }
        "translated_file" => {
            v["file"] = match r.blob_id {
                Some(id) => {
                    let h = blob::load(conn, state, id).await?;
                    json!({"name": h.name, "size": h.size, "sha256": h.sha256})
                }
                None => Value::Null,
            };
            v["warnings"] = super::warnings::of(conn, key, Some(r.id)).await?.into();
            if let Some(content) = content.filter(|c| c["not_written"].is_array()) {
                v["not_written"] = content["not_written"].clone();
            }
        }
        kind => {
            let content = content.unwrap_or_else(|| json!({"points": [], "entities": [], "gaps": []}));
            for name in ["discarded", "invented"] {
                v[name] = content[name].as_i64().unwrap_or(0).into();
            }
            for name in if kind == "summary" { &["points"][..] } else { &["entities", "gaps"][..] } {
                v[*name] = content[*name].clone();
            }
        }
    }
    Ok(v)
}
