//! The plaintext each kind of job needs, handed over with the claim. See CONTRACT section 7.1.

use super::JobRow;
use crate::authz::{Classification, ItemRow, Role};
use crate::content::{self, ItemKey, certificates, made_from::Now, readings, renditions, segments, statements, warnings};
use crate::crypto::{canonical, place, sha256_hex};
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::records;
use crate::state::AppState;
use crate::util::{People, TIMEZONE, now, text, text_opt};
use anyhow::anyhow;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

pub async fn item_row(conn: &mut PgConnection, id: Option<Uuid>) -> Result<ItemRow> {
    sqlx::query_as("SELECT * FROM items WHERE id = $1").bind(id).fetch_optional(conn).await?.ok_or_else(AppError::not_found)
}

async fn item_value(conn: &mut PgConnection, key: &ItemKey, row: &ItemRow) -> Result<Value> {
    let people = People::load(conn, [row.certified_by]).await?;
    Ok(json!({
        "id": row.id, "title": content::title(Some(key), row)?, "filename": content::filename(key, row)?, "mime": row.mime, "kind": row.kind,
        "classification": row.classification, "classification_label": Classification::labels(&row.classification), "sha256": row.sha256, "size": row.size, "duration_ms": row.duration_ms, "languages": row.languages_detected, "created_at": text(row.created_at),
        "certified_at": text_opt(row.certified_at), "certified_by": row.certified_by.map(|id| people.name(id)),
    }))
}

/// The one language of the source, when it has only one.
fn single_language(row: &ItemRow) -> Option<&String> {
    match &row.languages_detected[..] {
        [one] => Some(one),
        _ => None,
    }
}

pub(super) async fn build(tx: &mut Tx, state: &AppState, job: &JobRow, masks: Option<&crate::broker::masks::Findings>) -> Result<Value> {
    if job.kind == "report" {
        return crate::reports::context(tx, state, job).await;
    }
    if job.kind != "export" {
        let row = item_row(tx, job.item_id).await?;
        return work(tx, state, job, row).await;
    }
    let format = job.params["format"].as_str().unwrap_or("");
    // Such a paper says what the log knows, so it says whether the log is sound, too. Checked first: a long log takes a while.
    let audit_check = match (format, job.department_id) {
        ("section90a_pdf" | "disposal_certificate" | "evidence_pack", Some(department)) => {
            crate::evidence::audit_check(state, department).await?
        }
        _ => Value::Null,
    };
    // Held, so that the records and the log are of one moment.
    let row: ItemRow = sqlx::query_as("SELECT * FROM items WHERE id = $1 FOR UPDATE").bind(job.item_id).fetch_one(&mut **tx).await?;
    let mut context = if format == "disposal_certificate" {
        disposal(tx, state, job, &row).await?
    } else {
        paper(tx, state, job, &row, &audit_check, masks).await?
    };
    context["audit_check"] = audit_check;
    Now::new(tx, state, &row).await?.note(tx, job).await?;
    Ok(context)
}

/// A paper about an item. One that stands alone is not made of records that contradict the log. A pack is, and says so.
async fn paper(
    tx: &mut Tx,
    state: &AppState,
    job: &JobRow,
    row: &ItemRow,
    audit_check: &Value,
    masks: Option<&crate::broker::masks::Findings>,
) -> Result<Value> {
    row.require_live()?;
    let key = ItemKey::load(tx, state, row).await?;
    let rendition = job.params["rendition_id"].as_str().and_then(|s| s.parse().ok());
    let found = records::examine(tx, state, &key, row, &Value::Null, rendition).await?;
    let mut context = if job.params["format"] == "evidence_pack" {
        let (context, moment) = pack(tx, state, job, row, &key).await?;
        sqlx::query("UPDATE jobs SET snapshot = $2 WHERE id = $1")
            .bind(job.id)
            .bind(told(&moment, audit_check, &found))
            .execute(&mut **tx)
            .await?;
        context
    } else {
        if !found.problems.is_empty() {
            records::alarm(state, row, &found.problems).await?;
            return Err(records::differs(&found.problems));
        }
        if job.params["redacted"] == true {
            let locale = labels(tx, job.requested_by, Some(row.department_id)).await?;
            return crate::broker::masks::copy(
                masks.ok_or_else(AppError::not_found)?,
                tx,
                state,
                row,
                &job.params,
                job.requested_by.ok_or_else(AppError::not_found)?,
                locale["locale"] == "ms",
            )
            .await;
        }
        let item = item_value(tx, &key, row).await?;
        export(tx, state, job, row, &key, item).await?
    };
    context["record_check"] = found.value();
    Ok(context)
}

async fn work(tx: &mut Tx, state: &AppState, job: &JobRow, row: ItemRow) -> Result<Value> {
    row.require_live()?;
    let key = ItemKey::load(tx, state, &row).await?;
    let item = item_value(tx, &key, &row).await?;
    let source = row.original_blob_id;
    Ok(match job.kind.as_str() {
        "ingest_media" => json!({
            "item": item, "source_blob_id": source, "language_hints": row.language_hints,
            "options": {"diarize": row.options["diarize"].as_bool().unwrap_or(true), "second_opinion": row.options["second_opinion"].as_bool().unwrap_or(false)}
        }),
        "describe_pictures" => {
            let places = if let Some(id) = job.params["picture"].as_str() {
                if job.params["source_sha256"] != json!(row.sha256) {
                    return Err(AppError::not_found());
                }
                let id = Uuid::parse_str(id).map_err(|_| AppError::not_found())?;
                let sealed: Vec<u8> = sqlx::query_scalar("SELECT detail_sealed FROM pictures WHERE id=$1 AND item_id=$2")
                    .bind(id)
                    .bind(row.id)
                    .fetch_one(&mut **tx)
                    .await?;
                let detail: Value = key.open_json("pictures", "detail", id, &sealed)?;
                detail["places"].clone()
            } else {
                Value::Null
            };
            // Include OCR of scans, but never a person's later corrections or any surrounding words.
            let mut counts = std::collections::HashMap::<String, usize>::new();
            if row.mime == "application/pdf" || row.kind == "web" {
                let parts:Vec<(Uuid,String,Vec<u8>)>=sqlx::query_as("SELECT s.id,s.locator,r.text_sealed FROM segments s JOIN segment_revisions r ON r.segment_id=s.id AND r.revision=1 WHERE s.item_id=$1 AND s.generation=$2 AND s.locator LIKE 'page%/%'")
                .bind(row.id).bind(row.generation).fetch_all(&mut **tx).await?;
                for (id, locator, bytes) in parts {
                    let page = locator.split('/').next().unwrap_or_default();
                    let text = key.open("segment_revisions", "text", segments::revision_row(id, 1), &Some(bytes))?.unwrap_or_default();
                    *counts.entry(page.to_owned()).or_default() += text.chars().filter(|c| c.is_alphanumeric()).count();
                }
            }
            let settings = crate::settings::department(tx, row.department_id).await?;
            json!({"item":{"filename":item["filename"],"mime":row.mime,"sha256":row.sha256},
                "source_blob_id":source,"language":settings.picture_language,"index":job.params["index"],"places":places,"page_counts":counts,"clean_sha256":job.params["clean_sha256"]})
        }
        "ingest_document" => json!({"item": item, "source_blob_id": source}),
        "ingest_web" => json!({
            "item": item, "source_blob_id": source, "url": key.open("items", "url", row.id, &row.url_sealed)?, "content_type": row.mime
        }),
        "translate" | "summary" | "extraction" | "translate_file" => {
            let target = job.target_id.ok_or_else(|| anyhow!("job has no rendition"))?;
            let rendition = renditions::row(tx, target).await?;
            let segments = segments::load(tx, &key, row.generation).await?;
            // Remembered so that the finished rendition knows which transcript it was made from.
            let revisions: serde_json::Map<String, Value> = segments.iter().map(|s| (s.id.to_string(), s.revision.into())).collect();
            sqlx::query("UPDATE jobs SET source_version = $2, snapshot = $3 WHERE id = $1")
                .bind(job.id)
                .bind(row.text_version)
                .bind(json!({"revisions": revisions}))
                .execute(&mut **tx)
                .await?;
            sqlx::query("UPDATE renditions SET pass = $2 WHERE id = $1").bind(target).bind(row.generation).execute(&mut **tx).await?;
            Now::new(tx, state, &row).await?.note(tx, job).await?;
            let segments = readings::for_model(segments)?;
            match job.kind.as_str() {
                "translate" => {
                    json!({"target_language": rendition.language, "source_language": single_language(&row), "segments": segments})
                }
                "translate_file" => {
                    let translations = renditions::latest_lines(tx, &key, &row, &rendition.language).await?;
                    json!({"item": item, "source_blob_id": source, "target_language": rendition.language, "source_language": single_language(&row),
                        "segments": segments, "translations": translations, "warnings": warnings::of(tx, &key, None).await?})
                }
                _ => json!({"language": rendition.language, "segments": segments}),
            }
        }
        "statement_draft" => {
            let statement = statements::row(tx, job.target_id.ok_or_else(|| anyhow!("job has no statement"))?, false).await?;
            json!({"language": statement.language, "style": statement.template["style"], "segments": readings::for_model(segments::load(tx, &key, row.generation).await?)?})
        }
        _ => return Err(anyhow!("unknown job kind").into()),
    })
}

/// What the papers of a pack say about themselves: the moment, and what the checks of the logs and of the records found. When the
/// checks for the manifest find something else, the pack is made again, or the sheet in it would say what no longer holds.
pub fn told(moment: &Value, audit_check: &Value, records: &records::Examined) -> Value {
    let found = ["department", "platform"].map(|log| ["valid", "problem", "broken_at"].map(|f| audit_check[log][f].clone()));
    json!({"moment": moment, "logs": found, "records": [records.problems, records.not_checked]})
}

/// What an evidence pack is made from, and the moment it stands for: enough to tell later whether anything has changed.
pub async fn pack(tx: &mut Tx, state: &AppState, job: &JobRow, row: &ItemRow, key: &ItemKey) -> Result<(Value, Value)> {
    let item = item_value(tx, key, row).await?;
    let mut context = export(tx, state, job, row, key, item).await?;
    let pictures = crate::routes::pictures::current(tx, key, true).await?;
    if !pictures["set_id"].is_null() {
        context["pictures"] = pictures.clone();
    }
    // A long picture run can add calls throughout rendering. The paper counts finished work.
    // The full register in the pack still includes the calls made while that run was in progress.
    let mut picture_status = json!({"described":!pictures["set_id"].is_null(),"running":pictures["running"]});
    if pictures["running"] == true {
        let active: Uuid = sqlx::query_scalar(
            "SELECT id FROM jobs WHERE item_id=$1 AND kind='describe_pictures' AND status IN ('queued','running')
                ORDER BY (status='running') DESC, created_at,id LIMIT 1",
        )
        .bind(row.id)
        .fetch_one(&mut **tx)
        .await?;
        let mut evidence = calls_except(tx, row.id, Some(active)).await?;
        evidence["checkpoint_at"] = context["evidence"]["checkpoint_at"].clone();
        context["evidence"] = evidence;
        picture_status["excluded_from_call_count"] = json!(active);
    }
    let mut compared = context.clone();
    for name in ["generated_at", "generated_by", "locale", "app_version"] {
        compared[name] = Value::Null;
    }
    // Other work goes on and may be signed meanwhile.
    compared["evidence"]["checkpoint_at"] = Value::Null;
    let certificate: Option<Uuid> = sqlx::query_scalar("SELECT id FROM certifications WHERE item_id = $1 AND reopened_at IS NULL")
        .bind(row.id)
        .fetch_optional(&mut **tx)
        .await?;
    let format = certificates::format(tx, row.id).await?;
    let transcript = certificates::transcript(tx, key, row.generation, format).await?;
    let moment = json!({"pictures":picture_status,"pass": row.generation, "transcript_version": row.transcript_version, "transcript_sha256": sha256_hex(transcript.as_bytes()), "transcript_format": format,
        "status": row.status, "certification_id": certificate, "model_calls": context["evidence"]["model_calls"],
        "state_sha256": sha256_hex(canonical(&compared).as_bytes())});
    Ok((context, moment))
}

/// A statement as a page has it, without what is about the reader or the moment. Nothing in the log stands for that, and the
/// calls of models are in evidence and in model-calls.json.
fn printed(mut statement: Value) -> Value {
    if let Some(v) = statement.as_object_mut() {
        v.retain(|name, _| !["my_role", "worked_on_by_me", "lockers", "drafting", "model_calls"].contains(&name.as_str()));
    }
    statement
}

async fn export(tx: &mut Tx, state: &AppState, job: &JobRow, row: &ItemRow, key: &ItemKey, mut item: Value) -> Result<Value> {
    let format = job.params["format"].as_str().unwrap_or("").to_owned();
    let id = |name: &str| job.params[name].as_str().and_then(|s| s.parse::<Uuid>().ok());
    let mut context = labels(tx, job.requested_by, Some(row.department_id)).await?;
    let mut set = |name: &str, value: Value| context[name] = value;
    set("format", format.clone().into());
    item["capture"] = content::capture::of(tx, state, row.id).await?;
    set("item", item);
    let (name, parent): (Vec<u8>, _) = (
        sqlx::query_scalar("SELECT name_sealed FROM workspaces WHERE id = $1").bind(row.workspace_id).fetch_one(&mut **tx).await?,
        crate::keys::department(tx, state, row.department_id).await?,
    );
    set("workspace", parent.open_str(place("workspaces", "name", &row.workspace_id.to_string(), None), &name)?.into());
    set("segments", serde_json::to_value(segments::load(tx, key, row.generation).await?)?);
    set("speakers", content::speakers(tx, key).await?.into());
    set("warnings", warnings::of(tx, key, None).await?.into());
    let certificate = certificates::current(tx, key).await?;
    if !certificate.is_null() {
        set("certification", json!({"open_marks": certificate["open_marks"], "note": certificate["note"]}));
    }
    if let Some(rendition) = id("rendition_id") {
        let r = renditions::row(tx, rendition).await?;
        renditions::require_current(tx, row, &r, job.params["allow_stale"] == true).await?;
        let mut v = renditions::value(tx, state, key, row, &r).await?;
        // For the page. The paper says it with stale.
        if let Some(v) = v.as_object_mut() {
            v.retain(|name, _| !["outdated", "differs", "earlier"].contains(&name.as_str()));
        }
        let cited = renditions::cited(&v);
        set("segments", serde_json::to_value(segments::beside(tx, key, row.generation, &cited).await?)?);
        set("rendition", v);
    }
    if let Some(statement) = id("statement_id") {
        let s = statements::row(tx, statement, false).await?;
        set("statement", printed(statements::value(tx, state, key, row, Role::Viewer, &s, None).await?));
    }
    if format == "evidence_pack" {
        let rows: Vec<statements::StatementRow> =
            sqlx::query_as("SELECT * FROM statements WHERE item_id = $1 ORDER BY created_at, id").bind(row.id).fetch_all(&mut **tx).await?;
        let mut all = vec![];
        for s in &rows {
            all.push(printed(statements::value(tx, state, key, row, Role::Viewer, s, None).await?));
        }
        set("statements", all.into());
    }
    if matches!(format.as_str(), "evidence_pack" | "section90a_pdf") {
        let mut evidence = calls(tx, row.id).await?;
        let checkpoint: Option<i64> = sqlx::query_scalar("SELECT max(at_ms) FROM audit_checkpoints WHERE chain = $1")
            .bind(row.department_id)
            .fetch_one(&mut **tx)
            .await?;
        evidence["checkpoint_at"] = checkpoint.map(crate::util::ms_to_text).into();
        set("evidence", evidence);
    }
    Ok(context)
}

/// How many calls and revisions the item has, and which models ran where.
pub async fn calls(conn: &mut PgConnection, item: Uuid) -> Result<Value> {
    calls_except(conn, item, None).await
}
async fn calls_except(conn: &mut PgConnection, item: Uuid, skip: Option<Uuid>) -> Result<Value> {
    // The hosts as each call has it, null where it has none. The one in the settings can be another by now.
    let (calls, models, hosts): (i64, Vec<String>, Vec<Option<String>>) = sqlx::query_as(
        "SELECT count(*), coalesce(array_agg(DISTINCT model), '{}'), coalesce(array_agg(DISTINCT nullif(host, '')), '{}')
         FROM model_call_log WHERE item_id = $1 AND status <> 'refused' AND ($2::uuid IS NULL OR job_id IS DISTINCT FROM $2)",
    )
    .bind(item)
    .bind(skip)
    .fetch_one(&mut *conn)
    .await?;
    let revisions: i64 = sqlx::query_scalar("SELECT count(*) FROM segment_revisions WHERE item_id = $1").bind(item).fetch_one(conn).await?;
    Ok(json!({"model_calls": calls, "revisions": revisions, "model_names": models, "hosts": hosts}))
}

/// All of it from the signed certificate, which has been held against the log and against what the item still says.
async fn disposal(tx: &mut Tx, state: &AppState, job: &JobRow, row: &ItemRow) -> Result<Value> {
    let (certificate, _, problems) = records::disposal(tx, state, row).await?.ok_or_else(AppError::not_found)?;
    if !problems.is_empty() {
        records::alarm(state, row, &problems).await?;
        return Err(records::differs(&problems));
    }
    let mut context = labels(tx, job.requested_by, Some(row.department_id)).await?;
    context["format"] = "disposal_certificate".into();
    context["item"] = json!({"id": certificate["item_id"], "kind": certificate["kind"], "classification": certificate["classification"],
        "classification_label": Classification::labels(certificate["classification"].as_str().unwrap_or("")), "sha256": certificate["sha256"],
        "size": certificate["size"], "created_at": certificate["created_at"]});
    context["segments"] = json!([]);
    context["speakers"] = json!([]);
    context["disposal"] = certificate["disposal"].clone();
    context["disposal"]["files_removed"] = crate::blob::removed(tx, state, row.department_id, row.id).await?.into();
    Ok(context)
}

/// The fields every printed document needs.
pub async fn labels(conn: &mut PgConnection, by: Option<Uuid>, department: Option<Uuid>) -> Result<Value> {
    let person: Option<(String, String)> =
        sqlx::query_as("SELECT display_name, locale FROM users WHERE id = $1").bind(by).fetch_optional(&mut *conn).await?;
    let (name, locale) = person.unwrap_or_else(|| ("Echoes".into(), "en".into()));
    let department: Option<String> =
        sqlx::query_scalar("SELECT name FROM departments WHERE id = $1").bind(department).fetch_optional(&mut *conn).await?;
    Ok(json!({"locale": locale, "timezone": TIMEZONE, "organisation": crate::auth::organisation(conn).await?, "department": department,
        "generated_at": text(now()), "generated_by": name, "app_version": env!("CARGO_PKG_VERSION")}))
}
