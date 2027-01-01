//! Statements and their versions.

use super::ItemKey;
use super::returns::{self, Note};
use super::signers::Signers;
use super::signoff::{self, Work};
use super::traces;
use super::unnamed::{Confirmed, MarkRemoved, Unnamed};
use crate::authz::{Access, ItemRow, Role};
use crate::crypto::{canonical, sha256_hex};
use crate::error::{AppError, Result};
use crate::jobs;
use crate::state::AppState;
use crate::util::{People, text, text_opt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{FromRow, PgConnection};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(FromRow, Clone)]
pub struct StatementRow {
    pub id: Uuid,
    pub department_id: Uuid,
    pub item_id: Uuid,
    pub template: Value,
    pub language: String,
    pub status: String,
    pub version: i32,
    pub returned_reason_sealed: Option<Vec<u8>>,
    pub supplementary_to: Option<Uuid>,
    pub last_edited_by: Option<Uuid>,
    pub created_at: OffsetDateTime,
    pub locked_at: Option<OffsetDateTime>,
    pub sha256: Option<String>,
    pub lock_signature: Option<String>,
    pub lock_document_sealed: Option<Vec<u8>>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Block {
    pub id: String,
    /// "qa" or "para"
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub segment_ids: Vec<Uuid>,
    /// Set by the server: "ai" while the wording is the model's, else "human".
    #[serde(default)]
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_confirmed: Option<Confirmed>,
}
/// A block as a client may send it. What the server says about it, in the same object, is not read back.
#[derive(Deserialize, JsonSchema)]
pub struct BlockInput {
    pub id: String,
    /// "qa" or "para"
    #[serde(rename = "type")]
    pub kind: String,
    pub question: Option<String>,
    pub answer: Option<String>,
    pub text: Option<String>,
    #[serde(default)]
    pub segment_ids: Vec<Uuid>,
}
impl From<BlockInput> for Block {
    fn from(b: BlockInput) -> Self {
        let BlockInput { id, kind, question, answer, text, segment_ids } = b;
        Self { id, kind, question, answer, text, segment_ids, origin: "human".into(), speaker_confirmed: None }
    }
}
impl Block {
    /// The words of the block, without where they came from.
    pub fn wording(&self) -> (&str, &Option<String>, &Option<String>, &Option<String>) {
        (&self.kind, &self.question, &self.answer, &self.text)
    }
    /// The field that read-back corrections change.
    pub fn answer_mut(&mut self) -> &mut Option<String> {
        if self.kind == "qa" { &mut self.answer } else { &mut self.text }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Content {
    pub header: Map<String, Value>,
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub gaps: Vec<Value>,
    /// Marks of section 28 that went, one entry for each. Left out when there are none, so that the hashes of earlier versions
    /// stay what they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks_removed: Vec<MarkRemoved>,
}

pub async fn row(conn: &mut PgConnection, id: Uuid, lock: bool) -> Result<StatementRow> {
    let sql = if lock { "SELECT * FROM statements WHERE id = $1 FOR UPDATE" } else { "SELECT * FROM statements WHERE id = $1" };
    sqlx::query_as(sql).bind(id).fetch_optional(conn).await?.ok_or_else(AppError::not_found)
}

pub async fn summaries(conn: &mut PgConnection, key: &ItemKey) -> Result<Vec<Value>> {
    type Row = (Uuid, String, String, Value, i32, OffsetDateTime, Option<Uuid>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, status, language, template, version, created_at, supplementary_to FROM statements WHERE item_id = $1 ORDER BY created_at DESC",
    )
    .bind(key.item)
    .fetch_all(&mut *conn)
    .await?;
    let all = Signers::load(&mut *conn, &rows.iter().map(|r| r.0).collect::<Vec<_>>()).await?;
    let mut out = vec![];
    for (id, status, language, template, version, at, parent) in rows {
        let signers = all.get(&id);
        out.push(json!({"id": id, "status": status, "language": language, "template_name": template["name"], "version": version,
                "created_at": text(at), "supplementary_to": parent, "signatures_done": signers.map_or(0, Signers::done),
                "signatures_needed": signers.map_or(0, |s| s.needed.len()),
            "sent_back": returns::count(&mut *conn, key, id).await?}));
    }
    Ok(out)
}

pub(super) fn version_row(id: Uuid, version: i32) -> String {
    format!("{id}:{version}")
}
pub async fn content(conn: &mut PgConnection, key: &ItemKey, id: Uuid, version: i32) -> Result<(Content, String, Vec<Uuid>)> {
    let (sealed, calls): (Vec<u8>, Vec<Uuid>) =
        sqlx::query_as("SELECT content_sealed, model_call_ids FROM statement_versions WHERE statement_id = $1 AND version = $2")
            .bind(id)
            .bind(version)
            .fetch_one(conn)
            .await?;
    // The hash of what is there, not the one that is kept beside it: those two have to be the same.
    let content: Value = key.open_json("statement_versions", "content", version_row(id, version), &sealed)?;
    let sha = sha256_hex(canonical(&content).as_bytes());
    Ok((serde_json::from_value(content)?, sha, calls))
}

/// The blocks as the machine wrote them.
pub async fn drafted(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Vec<Block>> {
    let versions: Vec<i32> =
        sqlx::query_scalar("SELECT version FROM statement_versions WHERE statement_id = $1 AND source = 'machine' ORDER BY version")
            .bind(id)
            .fetch_all(&mut *conn)
            .await?;
    let mut blocks = vec![];
    for version in versions {
        blocks.extend(content(&mut *conn, key, id, version).await?.0.blocks);
    }
    Ok(blocks)
}

/// Adds a version. `author` None means the model wrote it.
#[expect(clippy::too_many_arguments)]
pub async fn add_version(
    conn: &mut PgConnection,
    key: &ItemKey,
    s: &StatementRow,
    version: i32,
    content: &Content,
    author: Option<Uuid>,
    reason: Option<&str>,
    calls: &[Uuid],
) -> Result<()> {
    let row = version_row(s.id, version);
    sqlx::query(
        "INSERT INTO statement_versions (statement_id, version, department_id, item_id, content_sealed, sha256, source, author_id, reason_sealed, model_call_ids)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
    )
    .bind(s.id)
    .bind(version)
    .bind(s.department_id)
    .bind(s.item_id)
    .bind(key.seal_json("statement_versions", "content", &row, content)?)
    .bind(sha256_hex(canonical(&serde_json::to_value(content)?).as_bytes()))
    .bind(if author.is_some() { "human" } else { "machine" })
    .bind(author)
    .bind(reason.map(|r| key.seal("statement_versions", "reason", &row, r)).transpose()?)
    .bind(calls)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE statements SET version = $2, last_edited_by = coalesce($3, last_edited_by) WHERE id = $1")
        .bind(s.id)
        .bind(version)
        .bind(author)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn versions(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Vec<Value>> {
    type Row = (i32, OffsetDateTime, Option<Uuid>, Option<Vec<u8>>, String, String);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT version, created_at, author_id, reason_sealed, sha256, source FROM statement_versions WHERE statement_id = $1 ORDER BY version DESC",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let people = People::load(&mut *conn, rows.iter().map(|r| r.2)).await?;
    let sent_back = returns::list(conn, key, id).await?;
    rows.into_iter()
        .map(|(version, at, author, reason, sha, source)| {
            let reason = key.open("statement_versions", "reason", version_row(id, version), &reason)?.map(|r| Note::read(r).shown());
            let sent_back = sent_back.iter().find(|r| r["version"] == version);
            let author = match author {
                Some(_) => people.get(author),
                None => json!({"id": Uuid::nil(), "name": "AI draft"}),
            };
            Ok(json!({"version": version, "at": text(at), "author": author, "reason": reason, "sha256": sha, "source": source, "sent_back": sent_back}))
        })
        .collect()
}

/// How the present version was read back. One that went back to draft has to be read back again, so what was does not count.
pub async fn readback(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Value> {
    let version: Option<i32> =
        sqlx::query_scalar("SELECT version FROM statements WHERE id = $1 AND status IN ('read_back', 'signed', 'locked')")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    match version {
        Some(version) => readback_of(conn, key, id, version).await,
        None => Ok(Value::Null),
    }
}
#[derive(FromRow)]
struct ReadbackRow {
    id: Uuid,
    version: i32,
    language: String,
    method: String,
    detail_sealed: Vec<u8>,
    recorded_by: Uuid,
    created_at: OffsetDateTime,
}
impl ReadbackRow {
    fn shown(&self, key: &ItemKey, people: &People) -> Result<Value> {
        let detail: Value = key.open_json("readbacks", "detail", self.id, &self.detail_sealed)?;
        Ok(
            json!({"language": self.language, "method": self.method, "interpreter_name": detail["interpreter_name"], "corrections": detail["corrections"],
            // Rows from before this was written down exist only because the person had confirmed.
            "confirmed": detail["confirmed"].as_bool().unwrap_or(true), "at": text(self.created_at), "by": people.get(Some(self.recorded_by))}),
        )
    }
}
/// How a version was last read back.
pub(super) async fn readback_of(conn: &mut PgConnection, key: &ItemKey, id: Uuid, version: i32) -> Result<Value> {
    let row: Option<ReadbackRow> = sqlx::query_as(
        "SELECT id, version, language, method, detail_sealed, recorded_by, created_at FROM readbacks WHERE statement_id = $1 AND version = $2
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(id)
    .bind(version)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else { return Ok(Value::Null) };
    row.shown(key, &People::load(conn, [Some(row.recorded_by)]).await?)
}

/// The text of a read-back whose hash the log holds. The salt is random to everybody without the key of the item.
pub fn readback_record(key: &ItemKey, statement: Uuid, r: &Value) -> String {
    let salt = key.digest(&format!("salt:readback:{}", r["id"].as_str().unwrap_or("")));
    canonical(
        &json!({"salt": salt, "id": r["id"], "statement_id": statement, "version": r["version"], "language": r["language"], "method": r["method"],
        "interpreter_name": r["interpreter_name"], "corrections": r["corrections"], "confirmed": r["confirmed"], "at": r["at"], "by": r["by"]["id"]}),
    )
}
/// Every read-back of every version, oldest first, for the evidence pack.
pub async fn readbacks(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Vec<Value>> {
    let rows: Vec<ReadbackRow> = sqlx::query_as(
        "SELECT id, version, language, method, detail_sealed, recorded_by, created_at FROM readbacks WHERE statement_id = $1 ORDER BY created_at, id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let people = People::load(conn, rows.iter().map(|r| Some(r.recorded_by))).await?;
    let one = |r: ReadbackRow| {
        let mut v = r.shown(key, &people)?;
        (v["id"], v["version"]) = (json!(r.id), json!(r.version));
        v["record"] = readback_record(key, id, &v).into();
        Ok(v)
    };
    rows.into_iter().map(one).collect()
}

/// Every time somebody stood for a part whose speaker is not known, with the version in which it began to count.
pub async fn confirmations(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Vec<Value>> {
    let versions: Vec<i32> = sqlx::query_scalar("SELECT version FROM statement_versions WHERE statement_id = $1 ORDER BY version")
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
    let mut found: Vec<(i32, String, Confirmed)> = vec![];
    for version in versions {
        for b in content(&mut *conn, key, id, version).await?.0.blocks {
            if let Some(c) = b.speaker_confirmed
                && !found.iter().any(|(v, _, old)| *v < version && *old == c)
            {
                found.push((version, b.id, c));
            }
        }
    }
    let people = People::load(conn, found.iter().map(|f| Some(f.2.by))).await?;
    let one = |(version, block, c): (i32, String, Confirmed)| json!({"version": version, "block_id": block, "by": people.get(Some(c.by)), "at": c.at, "how": c.how});
    Ok(found.into_iter().map(one).collect())
}

pub(super) async fn signatures(conn: &mut PgConnection, key: &ItemKey, id: Uuid, version: i32) -> Result<Vec<Value>> {
    type Row = (Uuid, String, String, Vec<u8>, OffsetDateTime, Uuid, Option<bool>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, signer_role, method, detail_sealed, created_at, recorded_by, handed_over FROM signatures
         WHERE statement_id = $1 AND version = $2 ORDER BY created_at, id",
    )
    .bind(id)
    .bind(version)
    .fetch_all(&mut *conn)
    .await?;
    let people = People::load(conn, rows.iter().map(|r| Some(r.5))).await?;
    rows.into_iter()
        .map(|(row, role, method, detail, at, by, handed_over)| {
            let d: Value = key.open_json("signatures", "detail", row, &detail)?;
            Ok(json!({"id": row, "signer_name": d["signer_name"], "signer_role": role, "method": method,
                "image_png_base64": d["image_png_base64"], "consent_text": d["consent_text"], "signed_at": text(at), "recorded_by": people.get(Some(by)), "handed_over": handed_over}))
        })
        .collect()
}

/// The blocks with what a reader has to know about them. speaker_unknown is worked out anew each time and never kept.
async fn blocks(conn: &mut PgConnection, item: &ItemRow, s: &StatementRow, content: &Content) -> Result<Vec<Value>> {
    let unnamed = Unnamed::load(&mut *conn, item, s).await?;
    let people = People::load(conn, content.blocks.iter().map(|b| b.speaker_confirmed.as_ref().map(|c| c.by))).await?;
    let one = |b: &Block| {
        let mut v = serde_json::to_value(b)?;
        if let Some(fields) = v.as_object_mut() {
            fields.remove("speaker_confirmed");
        }
        if unnamed.open(b) {
            v["speaker_unknown"] = true.into();
        } else if let Some(c) = &b.speaker_confirmed {
            v["speaker_confirmed"] = json!({"by": people.get(Some(c.by)), "at": c.at, "how": c.how});
        }
        Ok(v)
    };
    content.blocks.iter().map(one).collect()
}

/// Whether this person wrote or corrected any version, or said who spoke the words that it rests on.
pub async fn worked_on(conn: &mut PgConnection, id: Uuid, user: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM statement_versions WHERE statement_id = $1 AND author_id = $2)
             OR EXISTS (SELECT 1 FROM statement_speaker_namings WHERE statement_id = $1 AND named_by = $2)",
    )
    .bind(id)
    .bind(user)
    .fetch_one(conn)
    .await?)
}

/// The whole object of GET /statements/{id}. `reader` is None when no person is asking.
pub async fn value(
    conn: &mut PgConnection,
    state: &AppState,
    key: &ItemKey,
    item: &ItemRow,
    role: Role,
    s: &StatementRow,
    reader: Option<&Access>,
) -> Result<Value> {
    let (worked, lockers) = match reader {
        Some(access) => (
            worked_on(&mut *conn, s.id, access.user_id).await?,
            signoff::shown(&mut *conn, access, role, item, Work::Statement(s.id), s.status != "locked").await?,
        ),
        None => (false, Value::Null),
    };
    let (content, content_sha, calls) = content(&mut *conn, key, s.id, s.version).await?;
    let people = People::load(&mut *conn, [s.last_edited_by]).await?;
    let known = super::model_calls(&mut *conn, &calls).await?;
    let blocks = blocks(&mut *conn, item, s, &content).await?;
    let readback = readback(&mut *conn, key, s.id).await?;
    let dropped = traces::interpreter_dropped(&mut *conn, s, &readback).await?;
    let signatures = signatures(&mut *conn, key, s.id, s.version).await?;
    let sent_back = returns::list(&mut *conn, key, s.id).await?;
    let document = signed_document(key, s)?;
    let locked: Value = document.as_deref().map(serde_json::from_str).transpose()?.unwrap_or_default();
    let mut v = json!({
        "id": s.id, "item_id": s.item_id, "item_title": super::title(Some(key), item)?, "classification": item.classification,
        "language": s.language, "my_role": role, "status": s.status, "template": s.template, "header": content.header, "blocks": blocks,
        "version": s.version, "readback": readback, "signed_without_handover": traces::signed_without_handover(s.version, &signatures, &sent_back),
        "signatures": signatures, "sent_back": sent_back,
        "gaps": content.gaps, "supplementary_to": s.supplementary_to, "drafting": jobs::drafting(&mut *conn, state, s.id).await?,
        "locked_at": text_opt(s.locked_at), "sha256": s.sha256, "content_sha256": content_sha,
        "returned_reason": key.open("statements", "returned_reason", s.id, &s.returned_reason_sealed)?,
        "last_edited_by": people.get(s.last_edited_by), "model_calls": calls.iter().filter_map(|c| known.get(c)).collect::<Vec<_>>(),
        "worked_on_by_me": worked, "lockers": lockers, "interpreter_dropped": dropped,
        "marks_removed": traces::marks(&mut *conn, &content.marks_removed).await?, "speaker_named": traces::namings(&mut *conn, s.id).await?,
        "other_unlocked": traces::other_unlocked(&mut *conn, s).await?, "other_unlocked_at_lock": locked["other_unlocked"],
    });
    v["lock_valid"] = lock_valid(state, s, document.as_deref(), &locked, &v);
    Ok(v)
}

/// The form of the document that is signed now, and those before. A lock is checked in the form it was made in.
pub const LOCK_FORMAT: &str = "echoes-statement-v4";
pub const LOCK_FORMAT_3: &str = "echoes-statement-v3";
const LOCK_FORMAT_2: &str = "echoes-statement-v2";

/// The list with people given by their ids.
fn by_id(list: &Value) -> Value {
    let mut list = list.clone();
    for x in list.as_array_mut().into_iter().flatten() {
        x["by"] = x["by"]["id"].clone();
    }
    list
}
/// What the lock signs: the text, who it was read to and how, and every signature by the hash of its image.
/// People are given by their ids, because a name can change later. The other statements are those of the moment of the lock.
pub fn lock_document(
    format: &str,
    v: &Value,
    other_unlocked: &Value,
    department: Uuid,
    locked_by: Uuid,
    locked_at: OffsetDateTime,
) -> Value {
    let (latest, traces) = (format == LOCK_FORMAT, format != LOCK_FORMAT_2);
    let signed = |list: &Value| -> Vec<Value> {
        list.as_array()
            .into_iter()
            .flatten()
            .map(|s| {
                let image = s["image_png_base64"].as_str().unwrap_or("");
                let mut v = json!({"id": s["id"], "signer_name": s["signer_name"], "signer_role": s["signer_role"], "method": s["method"],
                "consent_text": s["consent_text"], "signed_at": s["signed_at"], "image_base64_sha256": sha256_hex(image.as_bytes()),
                "recorded_by": s["recorded_by"]["id"]});
                // False: the officer's session was not handed over, so the officer's word is all that says who signed. Null: it
                // was not written down, and the earlier forms leave it out then.
                if latest || s["handed_over"].is_boolean() {
                    v["handed_over"] = s["handed_over"].clone();
                }
                v
            })
            .collect()
    };
    let mut blocks = v["blocks"].clone();
    for b in blocks.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        b.remove("speaker_unknown");
        if let Some(c) = b.get_mut("speaker_confirmed") {
            c["by"] = c["by"]["id"].clone();
        }
    }
    let read = |r: &Value| {
        let mut r = r.clone();
        if r.is_object() {
            r["by"] = r["by"]["id"].clone();
        }
        r
    };
    let mut document = json!({"format": format, "id": v["id"], "item_id": v["item_id"], "department_id": department, "language": v["language"],
        "version": v["version"], "content_sha256": v["content_sha256"], "template": v["template"], "header": v["header"], "blocks": blocks,
        "readback": read(&v["readback"]), "supplementary_to": v["supplementary_to"], "signatures": signed(&v["signatures"]), "locked_by": locked_by, "locked_at": text(locked_at)});
    let sent_back: Vec<Value> = v["sent_back"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| traces || r["code"].is_string())
        .map(|r| {
            let mut one = json!({"version": r["version"], "content_sha256": r["content_sha256"], "by": r["by"]["id"], "at": r["at"], "code": r["code"],
                "signer": r["signer"], "reason": r["reason"], "signatures": signed(&r["signatures"])});
            if traces {
                one["readback"] = read(&r["readback"]);
            }
            one
        })
        .collect();
    if traces {
        document["sent_back"] = sent_back.into();
        document["interpreter_dropped"] = v["interpreter_dropped"].clone();
        document["marks_removed"] = by_id(&v["marks_removed"]);
        document["speaker_named"] = by_id(&v["speaker_named"]);
    } else if !sent_back.is_empty() {
        document["sent_back"] = sent_back.into();
    }
    if latest {
        document["signed_without_handover"] = v["signed_without_handover"].clone();
        document["other_unlocked"] = other_unlocked.clone();
    }
    document
}
/// The first line has not changed with the form of the document, so that every checker still knows it.
pub fn lock_message(id: impl std::fmt::Display, sha256: &str) -> String {
    format!("echoes-statement-v2\n{id}\n{sha256}")
}
/// The exact text that was signed when the statement was locked.
pub fn signed_document(key: &ItemKey, s: &StatementRow) -> Result<Option<String>> {
    key.open("statements", "lock_document", s.id, &s.lock_document_sealed)
}

/// Whether the statement still says what was locked: null before that, and for locks from before the signed text was kept.
fn lock_valid(state: &AppState, s: &StatementRow, document: Option<&str>, kept: &Value, v: &Value) -> Value {
    let (Some(document), Some(sha), Some(signature)) = (document, &s.sha256, &s.lock_signature) else {
        return Value::Null;
    };
    let id = |field: &str| kept[field].as_str().and_then(|x| x.parse::<Uuid>().ok()).unwrap_or_default();
    let format = [LOCK_FORMAT, LOCK_FORMAT_3].into_iter().find(|f| kept["format"] == *f).unwrap_or(LOCK_FORMAT_2);
    // The other statements have gone on since. What was said about them is held by the hash alone.
    let now = s.locked_at.map(|at| canonical(&lock_document(format, v, &kept["other_unlocked"], id("department_id"), id("locked_by"), at)));
    (sha256_hex(document.as_bytes()) == *sha
        && state.signing.verify(lock_message(s.id, sha).as_bytes(), signature)
        && now.as_deref() == Some(document)
        && s.department_id == id("department_id"))
    .into()
}
