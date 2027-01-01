//! Everything that a paper of Echoes says about an item, held against the audit log in both directions.
//!
//! Each record of an item (the item itself, its speakers, each certificate, each pass of the transcript with all its
//! revisions, each statement, each call of a model, each rendition) has a mark: a keyed hash of what a pack shows of it.
//! Whoever holds an item to change it makes the marks before and after, and the entry of the change carries both. So a row
//! that was altered, added or taken away outside Echoes has a mark that no entry names, and one that was altered between two
//! changes breaks the row of marks. The comparison itself is in `record`, and in both checkers in assets/.

use crate::authz::{Classification, ItemRow, Role};
use crate::content::{self, ItemKey, certificates, renditions, segments, statements, warnings};
use crate::crypto::{canonical, sha256_hex};
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::measures::raise::{self, Condition};
use crate::record::{self, Entry, Marks, Papers};
use crate::state::AppState;
use crate::util::{People, text, text_opt};
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// An item that this transaction changes, with the marks from before.
pub struct Watched {
    item: Uuid,
    key: ItemKey,
    /// Earlier passes never change.
    pass: i32,
    renditions: Vec<Uuid>,
    before: Marks,
}

/// Called with the row of the item held and before anything is changed. The transaction writes the marks when it commits.
pub async fn watch(tx: &mut Tx, row: &ItemRow) -> Result<()> {
    if row.wrapped_key.is_none() || tx.watched.iter().any(|w| w.item == row.id) {
        return Ok(());
    }
    let state = tx.state();
    let key = ItemKey::load(tx, &state, row).await?;
    let before = snapshot(tx, &state, &key, row, row.generation, &[]).await?;
    tx.watched.push(Watched { item: row.id, key, pass: row.generation, renditions: vec![], before });
    Ok(())
}
/// For an item that this transaction has just made.
pub fn watch_new(tx: &mut Tx, key: ItemKey) {
    tx.watched.push(Watched { item: key.item, key, pass: 0, renditions: vec![], before: Marks::new() });
}
/// Also watches a rendition of an item that is watched.
pub async fn watch_rendition(tx: &mut Tx, item: Uuid, id: Uuid) -> Result<()> {
    let Some(at) = tx.watched.iter().position(|w| w.item == item) else { return Ok(()) };
    let mut w = tx.watched.swap_remove(at);
    let mark = rendition_mark(tx, &w.key, id).await?;
    w.renditions.push(id);
    w.before.extend(mark);
    tx.watched.push(w);
    Ok(())
}

/// Writes the marks that changed into the last entry about each item. Called by the commit.
pub async fn settle(tx: &mut Tx) -> Result<()> {
    let state = tx.state();
    for w in std::mem::take(&mut tx.watched) {
        let row: Option<ItemRow> = sqlx::query_as("SELECT * FROM items WHERE id = $1").bind(w.item).fetch_optional(&mut **tx).await?;
        // Of an item that was disposed of nothing is left to describe.
        let Some(row) = row.filter(|r| r.wrapped_key.is_some()) else { continue };
        let after = snapshot(tx, &state, &w.key, &row, w.pass, &w.renditions).await?;
        let mut changed = Map::new();
        for name in w.before.keys().chain(after.keys()) {
            let (old, new) = (w.before.get(name), after.get(name));
            if old != new {
                changed.insert(name.clone(), json!([old, new]));
            }
        }
        if !changed.is_empty() {
            tx.record(row.department_id, w.item, changed);
        }
    }
    Ok(())
}

async fn snapshot(conn: &mut PgConnection, state: &AppState, key: &ItemKey, row: &ItemRow, pass: i32, others: &[Uuid]) -> Result<Marks> {
    let papers = Papers {
        item: facts(&mut *conn, state, key, row, &Value::Null).await?,
        history: history(&mut *conn, key, row, pass).await?,
        statements: statements(&mut *conn, state, key, row).await?,
        warnings: warnings::all(&mut *conn, key).await?,
        calls: Value::Null,
    };
    let mut marks = record::marks(&|t| key.record_mac(t), &papers);
    for id in others {
        marks.extend(rendition_mark(&mut *conn, key, *id).await?);
    }
    Ok(marks)
}
/// One that is not finished has none: until then only the queue writes to it.
async fn rendition_mark(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Marks> {
    Ok(renditions::record(conn, key, id)
        .await?
        .map(|v| record::mark(&|t| key.record_mac(t), format!("rendition:{id}"), &v))
        .into_iter()
        .collect())
}
/// The mark of a call of a model, which is entered without holding the item.
pub async fn call_mark(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Marks> {
    let papers = Papers { calls: json!({"calls": calls(conn, key.item, Some(id)).await?}), ..Papers::default() };
    Ok(record::marks(&|t| key.record_mac(t), &papers))
}
/// Holds the item and watches it, where the caller has only looked at it so far.
pub async fn hold(tx: &mut Tx, item: Uuid) -> Result<ItemRow> {
    let row: ItemRow = sqlx::query_as("SELECT * FROM items WHERE id = $1 FOR UPDATE").bind(item).fetch_one(&mut **tx).await?;
    watch(tx, &row).await?;
    Ok(row)
}

/// The records of an item at one moment, and what the log says to them.
pub struct Examined {
    pub papers: Papers,
    /// In the form of the certificate that holds now, or in the newest.
    pub transcript: String,
    /// The last entry of the log at that moment.
    pub seq: i64,
    pub problems: Vec<String>,
    pub not_checked: Vec<String>,
}
impl Examined {
    /// What the manifest of a pack says about it.
    pub fn value(&self) -> Value {
        json!({"seq": self.seq, "problems": self.problems, "not_checked": self.not_checked})
    }
}

/// Reads everything about an item and holds it against the log. The caller holds the item, or an entry could come between
/// the rows and the log.
pub async fn examine(
    conn: &mut PgConnection,
    state: &AppState,
    key: &ItemKey,
    row: &ItemRow,
    labels: &Value,
    rendition: Option<Uuid>,
) -> Result<Examined> {
    let item = facts(&mut *conn, state, key, row, labels).await?;
    let history = history(&mut *conn, key, row, 0).await?;
    let statements = statements(&mut *conn, state, key, row).await?;
    let warnings = warnings::all(&mut *conn, key).await?;
    // A broker call publishes the codes and their audit commitment together.
    sqlx::query("SELECT pg_advisory_xact_lock(24,hashtext($1::text))").bind(row.id).execute(&mut *conn).await?;
    let (calls, log, seq) = calls_and_log(&mut *conn, row).await?;
    let papers = Papers { item, history, statements, warnings, calls: calls_value(calls) };
    let format = certificates::format(&mut *conn, row.id).await?;
    let transcript = certificates::transcript(&mut *conn, key, row.generation, format).await?;
    let shown = match rendition {
        Some(id) => Some((format!("rendition:{id}"), rendition_mark(&mut *conn, key, id).await?.pop_first().map(|m| m.1))),
        None => None,
    };
    let signed = |message: &str, signature: &str| state.signing.verify(message.as_bytes(), signature);
    let record::Found { mut problems, not_checked } = record::reconcile(&|t| key.record_mac(t), &papers, &log, &transcript, &signed, shown);
    let actual = crate::broker::masks::fingerprint(conn, row.id).await?;
    let empty = crate::crypto::sha256_hex(b"");
    if log.iter().rev().find(|e| e.action == "masks.changed").and_then(|e| e.detail["fingerprint"].as_str()).unwrap_or(&empty) != actual {
        problems.push("The masking list differs from the audit record.".into());
    }
    let original: Option<(String, i64)> =
        sqlx::query_as("SELECT sha256, size FROM blobs WHERE id = $1").bind(row.original_blob_id).fetch_optional(conn).await?;
    if original != Some((row.sha256.clone(), row.size)) {
        problems.push("The original file is not the one that the record of the item names.".into());
    }
    // An item stays in the case that it was added to, and papers print the name of that case.
    let added = log.iter().find(|e| e.action == "item.created").map_or(&Value::Null, |e| &e.detail["workspace_id"]);
    if !added.is_null() && *added != json!(row.workspace_id) {
        problems.push("The item is not in the case that the audit log names.".into());
    }
    Ok(Examined { papers, transcript, seq, problems, not_checked })
}

/// Refuses to go on with an item whose records contradict the log, and raises the alarm. Whoever certifies, signs, locks or
/// destroys something must not do it on the word of a database that somebody else has written in.
pub async fn require_sound(tx: &mut Tx, state: &AppState, row: &ItemRow) -> Result<()> {
    let key = ItemKey::load(tx, state, row).await?;
    let found = examine(tx, state, &key, row, &Value::Null, None).await?;
    if found.problems.is_empty() {
        return Ok(());
    }
    alarm(state, row, &found.problems).await?;
    Err(differs(&found.problems))
}
pub fn differs(problems: &[String]) -> AppError {
    AppError::conflict(record::DIFFERS, format!("The records of this item contradict the audit log. {}", problems.join(" ")))
}
/// In a transaction of its own, because that of the caller may end without a commit.
pub async fn alarm(state: &AppState, row: &ItemRow, problems: &[String]) -> Result<()> {
    let ids = json!({"item_id": row.id, "department_id": row.department_id});
    state.system_event("error", "evidence", record::DIFFERS, ids, problems.join(" "));
    let mut tx = Tx::system(state).await?;
    let condition = Condition {
        kind: record::DIFFERS,
        name: format!("record:{}", row.id),
        department: Some(row.department_id),
        critical: true,
        message: format!(
            "The records of the item {} contradict the audit log. Somebody may have changed the database. Keep the system as it is and call your security team.",
            row.id
        ),
    };
    raise::raise(&mut tx, state, &condition).await?;
    tx.commit().await
}

/// Both in one statement, because calls are entered without holding the item: a call is either in both or in neither.
async fn calls_and_log(conn: &mut PgConnection, item: &ItemRow) -> Result<(Vec<Value>, Vec<Entry>, i64)> {
    type Found = (Vec<Value>, Vec<Value>, i64);
    let (calls, entries, seq): Found = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT ARRAY({CALLS} WHERE item_id = $2 ORDER BY created_at, id),
           ARRAY(SELECT jsonb_build_object('actor', actor, 'action', action, 'detail', detail) FROM audit_log
             WHERE chain = $1 AND object_type = 'item' AND object_id = $2::text ORDER BY seq),
           (SELECT coalesce(max(seq), 0) FROM audit_log WHERE chain = $1)"
    )))
    .bind(item.department_id)
    .bind(item.id)
    .fetch_one(conn)
    .await?;
    let field = |e: &Value, name: &str| e[name].as_str().unwrap_or("").to_owned();
    let entries = entries
        .iter()
        .map(|e| {
            Ok(Entry {
                actor: field(e, "actor"),
                action: field(e, "action"),
                detail: serde_json::from_str(e["detail"].as_str().unwrap_or(""))?,
            })
        })
        .collect::<Result<_>>()?;
    Ok((calls.into_iter().map(with_time).collect(), entries, seq))
}

const CALLS: &str = "SELECT jsonb_build_object('id', id, 'purpose', purpose, 'provider', provider, 'host', host, 'model', model, 'prompt_id', prompt_id,
    'prompt_version', prompt_version, 'prompt_sha256', prompt_sha256, 'input_sha256', input_sha256, 'request_sha256', request_sha256, 'output_sha256', output_sha256,
    'input_tokens', input_tokens, 'output_tokens', output_tokens, 'audio_ms', audio_ms, 'latency_ms', latency_ms, 'attempts', attempts, 'status', status,
    'error_code', error_code, 'policy_decision', policy_decision, 'policy_reason', policy_reason, 'classification', classification,
    'masking', masking, 'requested_by', requested_by, 'job_id', job_id, 'created_ms', floor(extract(epoch FROM created_at) * 1000)::bigint) FROM model_call_log";
/// The database would write a time in the zone of its settings.
fn with_time(mut call: Value) -> Value {
    if let Some(ms) = call.as_object_mut().and_then(|c| c.remove("created_ms")).and_then(|v| v.as_i64()) {
        call["created_at"] = crate::util::ms_to_text(ms).into();
    }
    call
}
async fn calls(conn: &mut PgConnection, item: Uuid, one: Option<Uuid>) -> Result<Vec<Value>> {
    let rows: Vec<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{CALLS} WHERE item_id = $1 AND ($2::uuid IS NULL OR id = $2) ORDER BY created_at, id"
    )))
    .bind(item)
    .bind(one)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(with_time).collect())
}
fn calls_value(rows: Vec<Value>) -> Value {
    let used: Vec<&str> = rows.iter().filter_map(|r| r["prompt_id"].as_str()).collect();
    let prompts: Vec<Value> = crate::broker::prompts::ALL
        .iter()
        .filter(|p| used.contains(&p.id))
        .map(|p| json!({"id": p.id, "version": p.version, "sha256": p.sha256(), "text": p.text}))
        .collect();
    json!({"calls": rows, "current_prompts": prompts})
}

/// Every statement with the exact text that its lock signed.
async fn statements(conn: &mut PgConnection, state: &AppState, key: &ItemKey, item: &ItemRow) -> Result<Value> {
    let rows: Vec<statements::StatementRow> =
        sqlx::query_as("SELECT * FROM statements WHERE item_id = $1 ORDER BY created_at, id").bind(item.id).fetch_all(&mut *conn).await?;
    let mut out = vec![];
    for s in rows {
        let v = statements::value(&mut *conn, state, key, item, Role::Viewer, &s, None).await?;
        let mut sent_back = v["sent_back"].clone();
        for r in sent_back.as_array_mut().into_iter().flatten() {
            let version = r["version"].as_i64().unwrap_or(0) as i32;
            r["content"] = canonical(&serde_json::to_value(statements::content(&mut *conn, key, s.id, version).await?.0)?).into();
        }
        let (created_by, locked_by): (Uuid, Option<Uuid>) =
            sqlx::query_as("SELECT created_by, locked_by FROM statements WHERE id = $1").bind(s.id).fetch_one(&mut *conn).await?;
        let people = People::load(&mut *conn, [Some(created_by), locked_by]).await?;
        let mut versions = statements::versions(&mut *conn, key, s.id).await?;
        for one in versions.iter_mut().filter_map(Value::as_object_mut) {
            // Told in full above.
            one.remove("sent_back");
        }
        versions.reverse();
        out.push(json!({"readbacks": statements::readbacks(&mut *conn, key, s.id).await?, "interpreter_dropped": v["interpreter_dropped"],
            "speaker_confirmations": statements::confirmations(&mut *conn, key, s.id).await?, "marks_removed": v["marks_removed"],
            "speaker_named": v["speaker_named"], "signatures": v["signatures"], "signed_without_handover": v["signed_without_handover"],
            "sent_back": sent_back, "id": s.id, "status": s.status, "version": s.version, "content_sha256": v["content_sha256"], "sha256": s.sha256,
            "language": s.language, "template": s.template, "supplementary_to": s.supplementary_to, "created_at": text(s.created_at),
            "created_by": people.get(Some(created_by)), "last_edited_by": v["last_edited_by"], "returned_reason": v["returned_reason"],
            "locked_at": v["locked_at"], "locked_by": people.get(locked_by), "lock_valid": v["lock_valid"], "versions": versions,
            "lock_signature": s.lock_signature, "document": statements::signed_document(key, &s)?}));
    }
    Ok(
        json!({"about": "document is the exact text whose SHA-256 is sha256. lock_signature is Ed25519 over echoes-statement-v2, id, sha256 joined by line feeds. versions lists every version with the SHA-256 of its content. sent_back holds every version that was sent back after it had been read back or signed, with the signatures it had, who sent it back, when and why. Those signatures do not count any more. content is that version's text, whose SHA-256 is content_sha256. readbacks holds every read-back of every version; the audit log holds the SHA-256 of record as record_sha256. interpreter_dropped names earlier versions that were read back through an interpreter when the present one was not. speaker_confirmations says who stood for a part although nobody knows who said the words behind it, speaker_named who gave such words a speaker afterwards, and marks_removed which parts lost that mark by being removed or rewritten. signatures are those of the present version. handed_over says whether the signature was made on a device that had been handed over: in the officer's own session (false) only the officer says who signed, and null means that it was not written down. signed_without_handover lists those of a witness or an interpreter. other_unlocked in document names the other statements of the item that were not locked at that moment.", "statements": out}),
    )
}

async fn facts(conn: &mut PgConnection, state: &AppState, key: &ItemKey, item: &ItemRow, labels: &Value) -> Result<Value> {
    let people = People::load(&mut *conn, [Some(item.created_by), item.certified_by, item.last_edited_by]).await?;
    let (capture, document) = content::capture::load(&mut *conn, state, item.id).await?.map(|(c, text)| (c.value(), text)).unzip();
    // Commit to the complete append-only history without publishing rejected opinions.
    let history: Option<String> = sqlx::query_scalar(
        "SELECT encode(sha256(convert_to(string_agg(line, ',' ORDER BY line COLLATE \"C\"), 'UTF8')), 'hex') FROM (
            SELECT jsonb_build_array('set',id,department_id,item_id,extract(epoch from finished_at),tiny)::text AS line FROM picture_sets s WHERE item_id=$1
            UNION ALL SELECT jsonb_build_array('picture',id,department_id,item_id,set_id,idx,blob_id,encode(detail_sealed,'hex'))::text FROM pictures p WHERE item_id=$1
            UNION ALL SELECT jsonb_build_array('revision',r.id,r.department_id,r.picture_id,r.revision,r.author,extract(epoch from r.made_at),encode(r.detail_sealed,'hex'))::text
              FROM picture_revisions r JOIN pictures p ON p.id=r.picture_id WHERE p.item_id=$1
        ) rows"
    ).bind(item.id).fetch_one(&mut *conn).await?;
    let mut facts = json!({
        "id": item.id, "title": content::title(Some(key), item)?, "filename": content::filename(key, item)?, "kind": item.kind, "mime": item.mime,
        "size": item.size, "sha256": item.sha256, "duration_ms": item.duration_ms, "classification": item.classification, "classification_label": Classification::labels(&item.classification), "status": item.status,
        "uploaded_at": text(item.created_at), "uploaded_by": people.get(Some(item.created_by)), "certified_at": text_opt(item.certified_at),
        "certified_by": people.get(item.certified_by), "certification_note": key.open("items", "certify_note", item.id, &item.certify_note_sealed)?,
        "last_edited_by": people.get(item.last_edited_by), "legal_hold": item.legal_hold, "retention_until": text_opt(item.retention_until), "languages": item.languages_detected,
        "generation": item.generation, "transcript_version": item.transcript_version, "certifications": certificates::all(&mut *conn, key).await?,
        // The text whose SHA-256 the log holds.
        "capture": capture, "capture_document": document,
        "speaker_changes": speaker_changes(&mut *conn, key).await?, "speakers": content::speakers(conn, key).await?, "organisation": labels["organisation"], "department": labels["department"],
        // With this a checker can make the marks that the log names. It opens nothing.
        "record_key": key.record_key(),
    });
    if let Some(history) = history {
        facts["picture_history"] = history.into();
    }
    Ok(facts)
}

/// Every name and role that people gave to the speakers, oldest first.
async fn speaker_changes(conn: &mut PgConnection, key: &ItemKey) -> Result<Vec<Value>> {
    type Row = (Uuid, i32, String, Option<Vec<u8>>, Option<String>, Uuid, OffsetDateTime);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, generation, label, name_sealed, role, author_id, created_at FROM speaker_changes WHERE item_id = $1 ORDER BY n",
    )
    .bind(key.item)
    .fetch_all(&mut *conn)
    .await?;
    let people = People::load(conn, rows.iter().map(|r| Some(r.5))).await?;
    rows.into_iter()
        .map(|(id, pass, label, name, role, by, at)| {
            Ok(json!({"pass": pass, "label": label, "name": key.open("speaker_changes", "name", id, &name)?, "role": role, "by": people.get(Some(by)), "at": text(at)}))
        })
        .collect()
}

/// Every revision of every segment from this pass on, also of segments merged away.
async fn history(conn: &mut PgConnection, key: &ItemKey, item: &ItemRow, from: i32) -> Result<Value> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        generation: i32,
        idx: i32,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        locator: Option<String>,
        derived_from: Option<Uuid>,
        merged_into: Option<Uuid>,
        revision: i32,
        speaker: Option<String>,
        language: Option<String>,
        flags: Vec<String>,
        edited: bool,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, generation, idx, start_ms, end_ms, locator, derived_from, merged_into, revision, speaker, language, flags, edited
         FROM segments WHERE item_id = $1 AND generation >= $2 ORDER BY generation, idx, id",
    )
    .bind(item.id)
    .bind(from)
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut words = segments::words_of(&mut *conn, key, &ids).await?;
    let mut revisions = segments::revisions_of(conn, key, &ids).await?;
    let one = |r: Row| {
        json!({"segment_id": r.id, "pass": r.generation, "idx": r.idx, "start_ms": r.start_ms, "end_ms": r.end_ms, "locator": r.locator,
            "derived_from": r.derived_from, "merged_into": r.merged_into, "revision": r.revision, "speaker": r.speaker, "language": r.language,
            "flags": r.flags, "edited": r.edited, "words_sha256": words.remove(&r.id),
            "revisions": revisions.remove(&r.id).unwrap_or_default()})
    };
    let segments: Vec<Value> = rows.into_iter().map(one).collect();
    Ok(json!({"item_id": item.id, "current_pass": item.generation, "segments": segments}))
}

/// The signed certificate of a disposal, and in what it differs from the log and from its signature. None when neither the
/// table nor the log knows of a disposal.
pub async fn disposal(conn: &mut PgConnection, state: &AppState, row: &ItemRow) -> Result<Option<(Value, String, Vec<String>)>> {
    let kept: Option<(String, String)> =
        sqlx::query_as("SELECT certificate, signature FROM disposals WHERE item_id = $1").bind(row.id).fetch_optional(&mut *conn).await?;
    let log: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT action, actor, detail FROM audit_log WHERE chain = $1 AND object_type = 'item' AND object_id = $2
           AND action IN ('item.created', 'item.stored', 'item.disposed') ORDER BY seq",
    )
    .bind(row.department_id)
    .bind(row.id.to_string())
    .fetch_all(conn)
    .await?;
    let mut entries = vec![];
    for (action, actor, detail) in log {
        entries.push(Entry { action, actor, detail: serde_json::from_str(&detail)? });
    }
    let logged = entries.iter().rfind(|e| e.action == "item.disposed");
    let Some((document, signature)) = kept else {
        return Ok(logged
            .map(|_| (Value::Null, String::new(), vec!["The certificate of the disposal is missing. The audit log names it.".into()])));
    };
    let certificate: Value = serde_json::from_str(&document).unwrap_or_default();
    let original = entries.iter().rfind(|e| e.action != "item.disposed").map_or(&Value::Null, |e| &e.detail["sha256"]);
    let mut problems = vec![];
    let mut differ = |wrong: bool, what: &str| {
        if wrong {
            problems.push(what.to_owned());
        }
    };
    differ(!state.signing.verify(document.as_bytes(), &signature), "The signature of the certificate of the disposal is wrong.");
    differ(
        certificate["item_id"] != json!(row.id) || certificate["department_id"] != json!(row.department_id),
        "The certificate of the disposal is about another item.",
    );
    match logged {
        None => differ(true, "The audit log does not hold the disposal."),
        Some(e) => {
            let by = &certificate["disposal"]["disposed_by_id"];
            differ(
                e.detail["certificate_sha256"] != json!(sha256_hex(document.as_bytes()))
                    || e.detail["sha256"] != certificate["sha256"]
                    || e.detail["reason"] != certificate["disposal"]["reason"]
                    || by.as_str().is_some_and(|by| by != e.by()),
                "The certificate of the disposal is not the one that the audit log names.",
            );
        }
    }
    // What the item still says beside the certificate. A certificate from before a field was in it says nothing about it.
    let kept = [
        (certificate.get("sha256"), json!(row.sha256)),
        (certificate.get("size"), json!(row.size)),
        (certificate.get("kind"), json!(row.kind)),
        (certificate.get("classification"), json!(row.classification)),
        (certificate.get("created_at"), json!(text(row.created_at))),
        (certificate["disposal"].get("retention_until"), json!(text_opt(row.retention_until))),
    ];
    differ(
        *original != certificate["sha256"] || row.status != "disposed" || kept.iter().any(|(told, now)| told.is_some_and(|t| t != now)),
        "The item is not the one that the certificate of the disposal describes.",
    );
    Ok(Some((certificate, signature, problems)))
}

/// Check also items whose sets have all been taken away. Disposed keys no longer open any evidence.
pub async fn check_pictures(state: &AppState) -> Result<Vec<Uuid>> {
    let mut tx = Tx::system(state).await?;
    let ids:Vec<Uuid>=sqlx::query_scalar("SELECT id FROM items i WHERE wrapped_key IS NOT NULL AND
 (EXISTS (SELECT FROM picture_sets s WHERE s.item_id=i.id) OR EXISTS (SELECT FROM audit_log a WHERE a.object_type='item' AND a.object_id=i.id::text AND a.action='pictures.completed'))").fetch_all(&mut *tx).await?;
    drop(tx);
    let mut broken = vec![];
    for id in ids {
        let mut tx = Tx::system(state).await?;
        let row: ItemRow = sqlx::query_as("SELECT * FROM items WHERE id=$1 FOR SHARE").bind(id).fetch_one(&mut *tx).await?;
        if row.wrapped_key.is_none() {
            continue;
        }
        let key = ItemKey::load(&mut tx, state, &row).await?;
        let found = examine(&mut tx, state, &key, &row, &Value::Null, None).await?;
        if !found.problems.is_empty() {
            broken.push(id);
            continue;
        }
        let copies: Vec<(Uuid, Uuid, Vec<u8>)> =
            sqlx::query_as("SELECT DISTINCT ON(blob_id) id,blob_id,detail_sealed FROM pictures WHERE item_id=$1 AND blob_id IS NOT NULL")
                .bind(id)
                .fetch_all(&mut *tx)
                .await?;
        for (picture, blob, sealed) in copies {
            let detail: Value = key.open_json("pictures", "detail", picture, &sealed)?;
            let handle = crate::blob::load(&mut tx, state, blob).await?;
            if handle.sha256 != detail["clean_sha256"]
                || !handle.bytes(state, 16 * 1024 * 1024).await.is_ok_and(|bytes| sha256_hex(&bytes) == handle.sha256)
            {
                broken.push(id);
                break;
            }
        }
    }
    Ok(broken)
}

/// Include missing lists as well as added rows. The sealed history is still comparable after disposal.
pub async fn check_masks(state: &AppState) -> Result<Vec<Uuid>> {
    let mut tx = Tx::system(state).await?;
    let items:Vec<Uuid>=sqlx::query_scalar("SELECT DISTINCT item_id FROM item_masks UNION SELECT id FROM items i WHERE EXISTS (SELECT FROM audit_log a WHERE a.object_type='item' AND a.object_id=i.id::text AND a.action='masks.changed')").fetch_all(&mut *tx).await?;
    drop(tx);
    let mut broken = vec![];
    for item in items {
        let mut tx = Tx::system(state).await?;
        sqlx::query("SELECT pg_advisory_xact_lock(24,hashtext($1::text))").bind(item).execute(&mut *tx).await?;
        let expected:Option<String>=sqlx::query_scalar("SELECT detail::jsonb->>'fingerprint' FROM audit_log WHERE object_type='item' AND object_id=$1 AND action='masks.changed' ORDER BY seq DESC LIMIT 1").bind(item.to_string()).fetch_optional(&mut *tx).await?;
        if Some(crate::broker::masks::fingerprint(&mut tx, item).await?) != expected {
            broken.push(item);
        }
    }
    Ok(broken)
}
