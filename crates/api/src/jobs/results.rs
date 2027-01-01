//! Stores what a worker produced. Ids in a result are only accepted when they belong to the job.

use super::{JobRow, by_token, calls_of, contexts::item_row, enqueue_rendition, finish, worker_tx};
use crate::authz::ItemRow;
use crate::blob::{self, Owner};
use crate::content::segments::{Origin, Seg, Word};
use crate::content::statements::{self, Block, Content};
use crate::content::{ItemKey, capture, readings, renditions, warnings};
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::state::AppState;
use crate::{evidence, records, webhooks};
use anyhow::anyhow;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

fn bad(what: &str) -> AppError {
    AppError::bad("invalid_result", format!("The result is not valid: {what}."))
}

#[derive(Deserialize)]
struct InSegment {
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    speaker: Option<String>,
    language: Option<String>,
    text: String,
    #[serde(default)]
    words: Vec<Word>,
    locator: Option<String>,
    #[serde(default)]
    flags: Vec<String>,
    model_call_id: Option<Uuid>,
    second_model_call_id: Option<Uuid>,
}
#[derive(Deserialize)]
struct Ingest {
    segments: Vec<InSegment>,
    title: Option<String>,
    duration_ms: Option<i64>,
    playback_blob_id: Option<Uuid>,
    peaks: Option<Vec<f64>>,
    step_ms: Option<f64>,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    warnings: Value,
}

pub async fn accept(state: &AppState, token: &str, result: Value) -> Result<()> {
    let mut tx = worker_tx(state).await?;
    let job = by_token(&mut tx, token, false).await?;
    if job.kind == "export" && job.params["format"] == "evidence_pack" {
        drop(tx);
        return evidence_pack(state, token, &job, result).await;
    }
    let job = by_token(&mut tx, token, true).await?;
    match job.kind.as_str() {
        "describe_pictures" => crate::routes::pictures::save(&mut tx, state, &job, result).await?,
        "ingest_media" | "ingest_document" | "ingest_web" => ingest(&mut tx, state, &job, result).await?,
        "translate" | "summary" | "extraction" | "translate_file" => rendition(&mut tx, state, &job, result).await?,
        "statement_draft" => statement(&mut tx, state, &job, result).await?,
        "export" => export(&mut tx, &job, result).await?,
        "report" => {
            let blob = job_blob(&mut tx, &job, &result["blob_id"]).await?;
            crate::reports::finished(&mut tx, &job, blob).await?;
            finish(&mut tx, &job, Some(blob), &[blob]).await?;
        }
        _ => return Err(anyhow!("unknown job kind").into()),
    }
    tx.commit().await
}

/// The item of the job, held until commit like every change by a person holds it.
async fn held_item(tx: &mut Tx, id: Option<Uuid>) -> Result<ItemRow> {
    records::hold(tx, id.ok_or_else(|| anyhow!("job has no item"))?).await
}

async fn job_blob(conn: &mut PgConnection, job: &JobRow, id: &Value) -> Result<Uuid> {
    let id: Uuid = id.as_str().and_then(|s| s.parse().ok()).ok_or_else(|| bad("a file id is missing"))?;
    let own: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM blobs WHERE id = $1 AND job_id = $2 AND deleted_at IS NULL)")
        .bind(id)
        .bind(job.id)
        .fetch_one(conn)
        .await?;
    if own { Ok(id) } else { Err(bad("a file does not belong to this job")) }
}

fn require_calls<'a>(known: &HashMap<Uuid, String>, used: impl IntoIterator<Item = &'a Uuid>) -> Result<()> {
    match used.into_iter().all(|id| known.contains_key(id)) {
        true => Ok(()),
        false => Err(bad("a model call does not belong to this job")),
    }
}

/// Labels are stored in clear and outlive disposal, so only made-up ones may come in.
fn is_label(label: &str) -> bool {
    let number = label.strip_prefix("Speaker ").or_else(|| label.strip_prefix("Channel "));
    number.is_some_and(|n| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0'))
}
/// Flags of a newer worker are kept. They are stored in clear, so what is not a name becomes "unknown".
fn flags(sent: Vec<String>) -> Vec<String> {
    const MOST: usize = 20;
    let mut out: Vec<String> = vec![];
    for f in sent {
        let f = if warnings::is_name(&f) { f } else { "unknown".into() };
        if !out.contains(&f) {
            out.push(f);
        }
    }
    if out.len() > MOST {
        out.truncate(MOST - 1);
        out.push("more_flags".into());
    }
    out
}
fn check_segment(s: &mut InSegment, item: &ItemRow) -> Result<()> {
    let backwards = |a: Option<i64>, b: Option<i64>| a.zip(b).is_some_and(|(a, b)| b < a);
    // In a subtitle file the times are the author's, mistakes included.
    if !matches!(item.kind.as_str(), "audio" | "video") && backwards(s.start_ms, s.end_ms) {
        s.end_ms = s.start_ms;
    }
    let times = s.words.iter().map(|w| (w.s, w.e)).chain([(s.start_ms, s.end_ms)]);
    for (a, b) in times {
        if a < Some(0) && a.is_some() || b < Some(0) && b.is_some() || backwards(a, b) {
            return Err(bad("a time is negative or ends before it starts"));
        }
    }
    if s.speaker.as_deref().is_some_and(|l| !is_label(l)) {
        return Err(bad("a speaker label is not of the form Speaker 1 or Channel 1"));
    }
    if let Some(problem) = readings::problem(&s.words) {
        return Err(bad(problem));
    }
    Ok(())
}

async fn ingest(tx: &mut Tx, state: &AppState, job: &JobRow, result: Value) -> Result<()> {
    let r: Ingest = serde_json::from_value(result).map_err(|_| bad("fields are missing"))?;
    let calls = calls_of(tx, job.id).await?;
    require_calls(&calls, r.segments.iter().flat_map(|s| [&s.model_call_id, &s.second_model_call_id]).flatten())?;
    let item = held_item(tx, job.item_id).await?;
    item.require_live()?;
    let key = ItemKey::load(tx, state, &item).await?;
    let playback = match r.playback_blob_id {
        Some(id) => Some(job_blob(tx, job, &json!(id)).await?),
        None => None,
    };
    let generation = item.generation + 1;
    let mut found = warnings::read(&r.warnings);
    if let (Some(measured), Some((report, _))) = (r.duration_ms, capture::load(tx, state, item.id).await?)
        && let Some(reported) = report.length_differs(measured)?
    {
        let params = json!({"reported_ms": reported, "measured_ms": measured, "pauses_known": report.pauses_known()});
        found.push(warnings::found("recording_length_differs", params));
    }
    let warnings = warnings::replace(tx, job, item.id, None, &found).await?;
    let mut incoming = r.segments;
    for s in &mut incoming {
        check_segment(s, &item)?;
    }
    if r.duration_ms.is_some_and(|d| d < 0) {
        return Err(bad("the length is negative"));
    }
    let list: Vec<(Seg, Option<Uuid>, Option<Uuid>)> = incoming
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let seg = Seg {
                id: Uuid::new_v4(),
                idx: i as i32,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                speaker: s.speaker,
                language: s.language.map(|x| x.chars().take(12).collect()),
                text: s.text,
                words: s.words,
                locator: s.locator.map(|x| x.chars().take(200).collect()),
                revision: 1,
                edited: false,
                flags: flags(s.flags),
            };
            (seg, s.model_call_id, s.second_model_call_id)
        })
        .collect();
    for part in list.chunks(500) {
        insert_many(tx, &key, item.department_id, generation, part).await?;
    }
    let mut languages: Vec<String> = r.languages.into_iter().filter(|l| crate::util::check_language(l).is_ok()).collect();
    for (seg, _, _) in &list {
        languages.extend(seg.language.iter().filter(|l| !l.is_empty()).cloned());
    }
    let mut seen = HashSet::new();
    languages.retain(|l| seen.insert(l.clone()));
    // Labels of a new pass can mean other voices, so names given to the old ones do not carry over.
    let gone = sqlx::query("DELETE FROM speakers WHERE item_id = $1").bind(item.id).execute(&mut **tx).await?.rows_affected();
    let labels: HashSet<&String> = list.iter().filter_map(|(s, _, _)| s.speaker.as_ref()).collect();
    let speakers = gone > 0 || !labels.is_empty();
    for label in labels {
        sqlx::query("INSERT INTO speakers (item_id, department_id, label) VALUES ($1, $2, $3)")
            .bind(item.id)
            .bind(item.department_id)
            .bind(label)
            .execute(&mut **tx)
            .await?;
    }
    let waveform = match r.peaks {
        Some(peaks) => Some(key.seal_json("items", "waveform", item.id, &json!({"peaks": peaks, "step_ms": r.step_ms.unwrap_or(0.0)}))?),
        None => None,
    };
    // A page's own title replaces the address that stood in for it.
    let title = match r.title.filter(|t| item.kind == "web" && !t.trim().is_empty()) {
        Some(t) => Some(key.seal("items", "title", item.id, &t.trim().chars().take(300).collect::<String>())?),
        None => None,
    };
    if let (Some(old), true) = (item.playback_blob_id, playback.is_some()) {
        blob::destroy(tx, old).await?;
    }
    sqlx::query(
        "UPDATE items SET status = 'needs_review', generation = $2, transcript_version = transcript_version + 1, text_version = text_version + 1,
           words_version = words_version + 1, speakers_version = speakers_version + $8, languages_detected = $3,
           duration_ms = coalesce($4, duration_ms), playback_blob_id = coalesce($5, playback_blob_id), waveform_sealed = coalesce($6, waveform_sealed),
           title_sealed = coalesce($7, title_sealed), ready_at = now(), last_edited_by = NULL, error_code = NULL, error_message = NULL WHERE id = $1",
    )
    .bind(item.id)
    .bind(generation)
    .bind(&languages)
    .bind(r.duration_ms)
    .bind(playback)
    .bind(waveform)
    .bind(title)
    .bind(speakers as i32)
    .execute(&mut **tx)
    .await?;
    crate::content::search::refresh(tx, &key, None).await?;
    finish(tx, job, None, &playback.into_iter().collect::<Vec<_>>()).await?;
    tx.audit(
        Some(item.department_id),
        "item.processed",
        ("item", item.id),
        json!({"job_id": job.id, "generation": generation, "segments": list.len(), "model_calls": calls.len(), "warnings": warnings}),
    );
    tx.emit(LiveEvent::Item { id: item.id, by: None });
    webhooks::queue(tx, item.department_id, "item.needs_review", json!({"item_id": item.id, "status": "needs_review"})).await?;
    let item = item_row(tx, Some(item.id)).await?;
    if job.kind != "ingest_media" && crate::settings::department(tx, item.department_id).await?.describe_pictures {
        crate::routes::pictures::automatic(tx, &item, job.requested_by).await?;
    }
    if list.is_empty() {
        return Ok(());
    }
    for language in item.options["translate_to"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if languages.len() != 1 || languages[0] != language {
            enqueue_rendition(tx, &item, "translation", language, job.requested_by, false).await?;
        }
    }
    Ok(())
}

/// Inserts segments with their first revision in two statements.
async fn insert_many(
    tx: &mut Tx,
    key: &ItemKey,
    department: Uuid,
    generation: i32,
    part: &[(Seg, Option<Uuid>, Option<Uuid>)],
) -> Result<()> {
    let col = |f: &dyn Fn(&Seg) -> Option<String>| part.iter().map(|(s, _, _)| f(s)).collect::<Vec<_>>();
    let ids: Vec<Uuid> = part.iter().map(|(s, _, _)| s.id).collect();
    sqlx::query(
        "INSERT INTO segments (id, department_id, item_id, generation, idx, start_ms, end_ms, speaker, language, locator, flags, word_count, disputed_words, machine_words, machine_disputed)
         SELECT id, $1, $2, $3, idx, start_ms, end_ms, speaker, language, locator, coalesce(string_to_array(nullif(flags, ''), ','), '{}'), words, disputed, words, disputed
         FROM unnest($4::uuid[], $5::int[], $6::bigint[], $7::bigint[], $8::text[], $9::text[], $10::text[], $11::text[], $12::int[], $13::int[])
           AS t(id, idx, start_ms, end_ms, speaker, language, locator, flags, words, disputed)",
    )
    .bind(department)
    .bind(key.item)
    .bind(generation)
    .bind(&ids)
    .bind(part.iter().map(|(s, _, _)| s.idx).collect::<Vec<_>>())
    .bind(part.iter().map(|(s, _, _)| s.start_ms).collect::<Vec<_>>())
    .bind(part.iter().map(|(s, _, _)| s.end_ms).collect::<Vec<_>>())
    .bind(col(&|s| s.speaker.clone()))
    .bind(col(&|s| s.language.clone()))
    .bind(col(&|s| s.locator.clone()))
    .bind(col(&|s| Some(s.flags.join(","))))
    .bind(part.iter().map(|(s, _, _)| s.text.split_whitespace().count() as i32).collect::<Vec<_>>())
    .bind(part.iter().map(|(s, _, _)| s.words.iter().filter(|w| w.d).count() as i32).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await?;
    let (mut texts, mut words) = (vec![], vec![]);
    for (s, _, _) in part {
        let row = format!("{}:1", s.id);
        texts.push(key.seal("segment_revisions", "text", &row, &s.text)?);
        words.push(key.seal_json("segment_revisions", "words", &row, &s.words)?);
    }
    let origin = Origin { action: "created", ..Default::default() };
    sqlx::query(
        "INSERT INTO segment_revisions (segment_id, revision, department_id, item_id, text_sealed, words_sealed, speaker, source, action, model_call_id, second_model_call_id)
         SELECT id, 1, $1, $2, body, words, speaker, 'machine', $3, call, second
         FROM unnest($4::uuid[], $5::bytea[], $6::bytea[], $7::text[], $8::uuid[], $9::uuid[]) AS t(id, body, words, speaker, call, second)",
    )
    .bind(department)
    .bind(key.item)
    .bind(origin.action)
    .bind(&ids)
    .bind(texts)
    .bind(words)
    .bind(col(&|s| s.speaker.clone()))
    .bind(part.iter().map(|p| p.1).collect::<Vec<_>>())
    .bind(part.iter().map(|p| p.2).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn item_segments(conn: &mut PgConnection, item: Uuid) -> Result<HashSet<Uuid>> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM segments WHERE item_id = $1").bind(item).fetch_all(conn).await?;
    Ok(ids.into_iter().collect())
}
fn uuids(v: &Value) -> Vec<Uuid> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str()?.parse().ok()).collect()
}
fn call_ids(v: &Value) -> Vec<Uuid> {
    let mut ids = uuids(&v["model_call_ids"]);
    ids.extend(v["model_call_id"].as_str().and_then(|s| s.parse::<Uuid>().ok()));
    ids
}

/// Keeps only entries that cite at least one segment of this item, with the citations that exist, and counts the others.
fn cited(list: &Value, known: &HashSet<Uuid>, fields: &[&str]) -> (Vec<Value>, usize) {
    let sent = list.as_array().map_or(0, Vec::len);
    let kept: Vec<Value> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let ids: Vec<Uuid> = uuids(&entry["segment_ids"]).into_iter().filter(|id| known.contains(id)).collect();
            if ids.is_empty() {
                return None;
            }
            let mut out = json!({"segment_ids": ids});
            for f in fields {
                if let Some(text) = entry[*f].as_str() {
                    out[*f] = text.into();
                }
            }
            Some(out)
        })
        .collect();
    let dropped = sent - kept.len();
    (kept, dropped)
}

/// What the worker says when the models found nothing that belongs into the answer.
const NOTHING_RELEVANT: &str = "nothing_relevant";
/// Nothing to keep is no success, unless the worker says that there was nothing to find. Ends the attempt, and says so.
async fn unusable(tx: &mut Tx, job: &JobRow, result: &Value, kept: usize, dropped: usize) -> Result<bool> {
    let (code, message) = match (kept, dropped) {
        (1.., _) => return Ok(false),
        (_, 0) if result["empty_reason"] == NOTHING_RELEVANT => return Ok(false),
        (_, 0) => ("model_empty", "The model gave an empty answer. Try again."),
        _ => ("invalid_citations", "The model did not say where its points come from, so nothing was kept."),
    };
    super::fail(tx, job, code, message, true).await?;
    Ok(true)
}
/// How much of the answer was not kept because it named no place in the source, and how many places were named that do not exist.
struct Doubts {
    discarded: usize,
    invented: u64,
}
impl Doubts {
    fn new(result: &Value, dropped: usize) -> Self {
        Self { discarded: dropped + result["rejected"].as_u64().unwrap_or(0) as usize, invented: result["invented"].as_u64().unwrap_or(0) }
    }
    fn write(&self, to: &mut Value) {
        for (name, n) in [("discarded", self.discarded as u64), ("invented", self.invented)] {
            if n > 0 {
                to[name] = n.into();
            }
        }
    }
    /// With the job.
    async fn note(&self, tx: &mut Tx, job: &JobRow) -> Result<()> {
        let mut found = json!({});
        self.write(&mut found);
        if found != json!({}) {
            sqlx::query("UPDATE jobs SET params = params || $2 WHERE id = $1").bind(job.id).bind(found).execute(&mut **tx).await?;
        }
        Ok(())
    }
}
fn gaps(v: &Value) -> Vec<Value> {
    v["gaps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| Some(json!({"question": g["question"].as_str()?, "why": g["why"].as_str().unwrap_or("")})))
        .collect()
}

async fn rendition(tx: &mut Tx, state: &AppState, job: &JobRow, result: Value) -> Result<()> {
    let item = held_item(tx, job.item_id).await?;
    let r = renditions::row(tx, job.target_id.ok_or_else(|| anyhow!("job has no rendition"))?).await?;
    records::watch_rendition(tx, item.id, r.id).await?;
    item.require_live()?;
    let key = ItemKey::load(tx, state, &item).await?;
    let known = item_segments(tx, item.id).await?;
    let calls = calls_of(tx, job.id).await?;
    let mut used = call_ids(&result);
    let (mut content, mut file) = (None, None);
    let mut doubts = Doubts::new(&result, 0);
    // Lines to look at. Without a word from the worker nothing is said about them.
    let mut marked = serde_json::Map::new();
    for name in ["numbers_differ", "not_written"] {
        if result[name].is_array() {
            marked.insert(name.into(), json!(uuids(&result[name]).into_iter().filter(|id| known.contains(id)).collect::<Vec<_>>()));
        }
    }
    // Checked before anything is stored, so that an attempt that is ended leaves nothing behind.
    let kept = match r.kind.as_str() {
        "translation" => {
            let ours = |l: &Value| l["segment_id"].as_str().and_then(|s| s.parse().ok()).is_some_and(|id| known.contains(&id));
            let lines = result["segments"].as_array().map_or(1, |l| l.iter().filter(|l| ours(l)).count());
            if lines == 0 && !has_words(tx, &item).await? { 1 } else { lines }
        }
        "translated_file" => {
            file = Some(job_blob(tx, job, &result["blob_id"]).await?);
            1
        }
        kind => {
            let (list, fields) = if kind == "summary" { ("points", &["text"][..]) } else { ("entities", &["type", "text"][..]) };
            let (found, dropped) = cited(&result[list], &known, fields);
            doubts.discarded += dropped;
            let gaps = if kind == "summary" { vec![] } else { gaps(&result) };
            let kept = found.len() + gaps.len();
            content = Some(json!({list: found, "gaps": gaps, "discarded": doubts.discarded, "invented": doubts.invented}));
            kept
        }
    };
    require_calls(&calls, &used)?;
    if unusable(tx, job, &result, kept, doubts.discarded).await? {
        return Ok(());
    }
    doubts.note(tx, job).await?;
    let mut corrections = None;
    if r.kind == "translation" {
        used.extend(translation(tx, &key, job, r.id, &known, &result).await?);
        let (kept, left) = renditions::carry(tx, &key, &r).await?;
        corrections = (kept + left.len() > 0).then_some((kept, left.len()));
        if !left.is_empty() {
            marked.insert("corrections_left".into(), json!(left));
        }
    }
    if content.is_none() && !marked.is_empty() {
        content = Some(marked.into());
    }
    if file.is_some() && used.is_empty() {
        used.extend(calls.keys());
    }
    used.sort();
    used.dedup();
    require_calls(&calls, &used)?;
    sqlx::query(
        "UPDATE renditions SET status = 'done', content_sealed = $2, blob_id = $3, model = $4, model_call_ids = $5, error_code = NULL, error_message = NULL,
           source_version = coalesce((SELECT source_version FROM jobs WHERE id = $6), source_version) WHERE id = $1",
    )
    .bind(r.id)
    .bind(content.map(|c| key.seal_json("renditions", "content", r.id, &c)).transpose()?)
    .bind(file)
    .bind(used.first().and_then(|id| calls.get(id)))
    .bind(&used)
    .bind(job.id)
    .execute(&mut **tx)
    .await?;
    finish(tx, job, None, &file.into_iter().collect::<Vec<_>>()).await?;
    let mut detail = json!({"rendition_id": r.id, "kind": r.kind, "language": r.language, "job_id": job.id, "model_calls": used.len()});
    doubts.write(&mut detail);
    if let Some((kept, left)) = corrections {
        detail["corrections"] = json!({"kept": kept, "left": left});
    }
    if file.is_some() {
        detail["warnings"] = warnings::replace(tx, job, item.id, Some(r.id), &warnings::read(&result["warnings"])).await?;
    }
    tx.audit(Some(item.department_id), "rendition.created", ("item", item.id), detail);
    tx.emit(LiveEvent::Item { id: item.id, by: None });
    Ok(())
}

async fn has_words(conn: &mut PgConnection, item: &ItemRow) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM segments WHERE item_id = $1 AND generation = $2 AND merged_into IS NULL AND word_count > 0)";
    Ok(sqlx::query_scalar(sql).bind(item.id).bind(item.generation).fetch_one(conn).await?)
}

async fn translation(
    tx: &mut Tx,
    key: &ItemKey,
    job: &JobRow,
    rendition: Uuid,
    known: &HashSet<Uuid>,
    result: &Value,
) -> Result<Vec<Uuid>> {
    #[derive(Deserialize)]
    struct Line {
        segment_id: Uuid,
        text: String,
        model_call_id: Option<Uuid>,
    }
    let lines: Vec<Line> = serde_json::from_value(result["segments"].clone()).map_err(|_| bad("segments are missing"))?;
    // The revisions that the worker was given. A line whose source changed meanwhile shows as out of date.
    let given = job.snapshot.as_ref().map(|s| &s["revisions"]).cloned().unwrap_or_default();
    let revision = |id: Uuid| given[id.to_string()].as_i64().unwrap_or(0) as i32;
    let lines: Vec<Line> = lines.into_iter().filter(|l| known.contains(&l.segment_id)).collect();
    for part in lines.chunks(500) {
        let mut sealed = vec![];
        for l in part {
            sealed.push(key.seal("rendition_segments", "machine", renditions::line_row(rendition, l.segment_id), &l.text)?);
        }
        sqlx::query(
            "INSERT INTO rendition_segments (rendition_id, segment_id, department_id, item_id, machine_sealed, source_revision, model_call_id)
             SELECT $1, t.id, $2, $3, t.body, t.revision, t.call
             FROM unnest($4::uuid[], $5::int[], $6::bytea[], $7::uuid[]) AS t(id, revision, body, call) ON CONFLICT DO NOTHING",
        )
        .bind(rendition)
        .bind(job.department_id)
        .bind(key.item)
        .bind(part.iter().map(|l| l.segment_id).collect::<Vec<_>>())
        .bind(part.iter().map(|l| revision(l.segment_id)).collect::<Vec<_>>())
        .bind(sealed)
        .bind(part.iter().map(|l| l.model_call_id).collect::<Vec<_>>())
        .execute(&mut **tx)
        .await?;
    }
    Ok(lines.iter().filter_map(|l| l.model_call_id).collect())
}

async fn statement(tx: &mut Tx, state: &AppState, job: &JobRow, result: Value) -> Result<()> {
    let item = held_item(tx, job.item_id).await?;
    let s = statements::row(tx, job.target_id.ok_or_else(|| anyhow!("job has no statement"))?, true).await?;
    item.require_live()?;
    let key = ItemKey::load(tx, state, &item).await?;
    let known = item_segments(tx, item.id).await?;
    let calls = calls_of(tx, job.id).await?;
    let used = call_ids(&result);
    require_calls(&calls, &used)?;
    let (mut content, _, _): (Content, _, _) = statements::content(tx, &key, s.id, s.version).await?;
    if s.status != "draft" || !content.blocks.is_empty() {
        return Err(AppError::conflict("version_conflict", "The statement was changed while the draft was being written."));
    }
    let qa = s.template["style"] == "qa";
    let (blocks, dropped) = cited(&result["blocks"], &known, &["type", "question", "answer", "text"]);
    let doubts = Doubts::new(&result, dropped);
    if unusable(tx, job, &result, blocks.len(), doubts.discarded).await? {
        return Ok(());
    }
    doubts.note(tx, job).await?;
    content.blocks = blocks
        .into_iter()
        .map(|b| {
            let text = |k: &str| b[k].as_str().map(str::to_owned);
            let is_qa = b["type"].as_str().map_or(qa, |t| t == "qa");
            Block {
                id: Uuid::new_v4().to_string(),
                kind: if is_qa { "qa" } else { "para" }.into(),
                question: text("question").filter(|_| is_qa),
                answer: if is_qa { text("answer").or_else(|| Some(String::new())) } else { None },
                text: if is_qa { None } else { text("text").or_else(|| Some(String::new())) },
                segment_ids: uuids(&b["segment_ids"]),
                origin: "ai".into(),
                speaker_confirmed: None,
            }
        })
        .collect();
    content.gaps = gaps(&result);
    statements::add_version(tx, &key, &s, s.version + 1, &content, None, None, &used).await?;
    finish(tx, job, None, &[]).await?;
    let mut detail = json!({"statement_id": s.id, "version": s.version + 1, "blocks": content.blocks.len(), "job_id": job.id});
    doubts.write(&mut detail);
    tx.audit(Some(item.department_id), "statement.drafted", ("item", item.id), detail);
    tx.emit(LiveEvent::Statement { id: s.id });
    Ok(())
}

async fn export(tx: &mut Tx, job: &JobRow, result: Value) -> Result<()> {
    let blob = job_blob(tx, job, &result["blob_id"]).await?;
    exported(tx, job, blob, None).await
}

async fn exported(tx: &mut Tx, job: &JobRow, blob: Uuid, checks: Option<Value>) -> Result<()> {
    finish(tx, job, Some(blob), &[blob]).await?;
    let (sha, size): (String, i64) = sqlx::query_as("SELECT sha256, size FROM blobs WHERE id = $1").bind(blob).fetch_one(&mut **tx).await?;
    let item = job.item_id.ok_or_else(|| anyhow!("export without an item"))?;
    let mut detail = json!({"job_id": job.id, "format": job.params["format"], "sha256": sha, "size": size});
    for (name, found) in checks.as_ref().and_then(Value::as_object).into_iter().flatten() {
        detail[name] = found.clone();
    }
    tx.audit(job.department_id, "export.created", ("item", item), detail);
    if let Some(d) = job.department_id {
        webhooks::queue(tx, d, "export.ready", json!({"item_id": item, "job_id": job.id, "status": "done"})).await?;
    }
    Ok(())
}

/// Ends the task with it.
struct Lease(tokio::task::JoinHandle<()>);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.abort();
    }
}
/// Large files take longer to put together than a lease lasts.
fn keep_lease(state: &AppState, job: Uuid) -> Lease {
    let state = state.clone();
    Lease(tokio::spawn(async move {
        loop {
            if let Err(e) = super::extend(&state, job).await {
                tracing::warn!(%job, cause = ?e.source, "could not extend a lease");
            }
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
    }))
}

/// Assembles the pack outside a transaction, because reading and writing the files can take a while.
async fn evidence_pack(state: &AppState, token: &str, job: &JobRow, result: Value) -> Result<()> {
    let mut tx = worker_tx(state).await?;
    let mut members = vec![];
    for m in result["members"].as_array().into_iter().flatten() {
        let path = m["path"].as_str().unwrap_or("").to_owned();
        let safe = !path.is_empty()
            && path.len() < 120
            && path.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            && !path.starts_with('.');
        let same = |name: &str| name.eq_ignore_ascii_case(&path);
        if !safe
            || same("pictures.json")
            || evidence::OWN_FILES.iter().any(|n| same(n))
            || members.iter().any(|(n, _): &(String, _)| same(n))
        {
            return Err(bad("a file name is not allowed"));
        }
        let id = job_blob(&mut tx, job, &m["blob_id"]).await?;
        members.push((path, blob::load(&mut tx, state, id).await?));
    }
    drop(tx);
    let lease = keep_lease(state, job.id);
    let made = evidence::assemble(state, job, members).await;
    drop(lease);
    let (pack, checks) = match made {
        Err(e) if e.code == "item_changed" => {
            // Not the worker's fault: the job waits to be handed out again with the item as it is then.
            let mut tx = worker_tx(state).await?;
            let job = by_token(&mut tx, token, true).await?;
            super::fail(&mut tx, &job, e.code, &e.message, true).await?;
            return tx.commit().await;
        }
        other => other?,
    };
    let mut tx = worker_tx(state).await?;
    let job = by_token(&mut tx, token, true).await?;
    let owner = Owner { department: job.department_id, item: job.item_id, job: Some(job.id) };
    let name = format!("evidence-{}.zip", job.item_id.map(|i| i.to_string()).unwrap_or_default());
    blob::insert(&mut tx, state, owner, &pack, "export", &name, "application/zip").await?;
    sqlx::query("UPDATE jobs SET params = params || $2::jsonb WHERE id = $1").bind(job.id).bind(&checks).execute(&mut *tx).await?;
    exported(&mut tx, &job, pack.id, Some(checks)).await?;
    tx.commit().await?;
    Ok(())
}
