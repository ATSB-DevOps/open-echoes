//! What went wrong with a source without stopping the job. See CONTRACT section 15, "Warnings about the source".

use super::ItemKey;
use crate::crypto::canonical;
use crate::db::Tx;
use crate::error::Result;
use crate::jobs::JobRow;
use crate::util::{People, text_opt};
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use time::OffsetDateTime;
use uuid::Uuid;

/// Always serious, whatever the worker says.
const SERIOUS: [&str; 38] = [
    "recording_interrupted",
    "earlier_interruption_reported",
    "recording_length_differs",
    "media_incomplete",
    "media_damaged",
    "text_layer_unreliable",
    "no_words_found",
    "page_images_not_read",
    "formula_results_missing",
    "embedded_content_skipped",
    "encoding_guessed",
    "other_audio_tracks",
    "second_model_heard_more",
    "join_uncertain",
    "form_not_read",
    "pictures_not_read",
    "text_layer_from_scan",
    "speech_without_words",
    "faint_words_unsure",
    "hidden_content",
    "tracked_changes",
    "struck_out",
    "corrections_not_written",
    "corrections_outdated",
    "words_stretched",
    "text_not_read",
    "cues_damaged",
    "drawings_not_read",
    "file_repaired",
    "numbers_differ",
    "page_styles_not_read",
    "marks_not_decided",
    "looks_not_decided",
    "cells_not_decided",
    "formulas_not_judged",
    "lines_not_translated",
    "ticks_to_compare",
    "tables_unsure",
];
const MAX_WARNINGS: usize = 100;
const MAX_LIST: usize = 200;

#[derive(Debug, PartialEq)]
pub struct Warning {
    code: String,
    serious: bool,
    params: Value,
}

pub fn is_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 60 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Numbers, flags and lists of numbers pass. Text could be content, so it does not.
fn clean(v: &Value, depth: u8, cut: &mut bool) -> Option<Value> {
    match v {
        Value::Number(_) | Value::Bool(_) | Value::Null => Some(v.clone()),
        Value::Array(list) if depth < 2 => {
            *cut |= list.len() > MAX_LIST;
            Some(list.iter().take(MAX_LIST).filter_map(|x| clean(x, depth + 1, cut)).collect())
        }
        _ => {
            *cut = true;
            None
        }
    }
}
/// "sheet3", "sheet3/rows4-9", "sheet3/columns2" or "slide7", counted from 1. The name of a sheet would be content.
fn is_place(s: &str) -> bool {
    let number = |s: &str| (1..=7).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let (page, part) = s.split_once('/').map_or((s, None), |(a, b)| (a, Some(b)));
    let part_ok = part.is_none_or(|p| {
        let range = p.strip_prefix("rows").or_else(|| p.strip_prefix("columns"));
        range.is_some_and(|r| r.split_once('-').map_or(number(r), |(a, b)| number(a) && number(b)))
    });
    match page.strip_prefix("sheet") {
        Some(n) => number(n) && part_ok,
        None => page.strip_prefix("slide").is_some_and(number) && part.is_none(),
    }
}
fn places(v: &Value, cut: &mut bool) -> Option<Value> {
    let list = v.as_array()?;
    let kept: Vec<Value> = list.iter().filter(|p| p.as_str().is_some_and(is_place)).take(MAX_LIST).cloned().collect();
    *cut |= kept.len() < list.len();
    Some(kept.into())
}
fn params(v: &Value) -> Value {
    let (mut out, mut cut) = (Map::new(), false);
    for (name, value) in v.as_object().into_iter().flatten().take(20) {
        let charset = name == "charset"
            && value.as_str().is_some_and(|s| s.len() <= 40 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)));
        let kept = match name.as_str() {
            _ if charset => Some(value.clone()),
            "places" => places(value, &mut cut),
            _ => clean(value, 0, &mut cut),
        };
        match kept {
            Some(kept) if is_name(name) => {
                out.insert(name.clone(), kept);
            }
            _ => cut = true,
        }
    }
    if cut {
        out.insert("shortened".into(), true.into());
    }
    out.into()
}

/// What Echoes itself found while it took over the result of a job.
pub fn found(code: &str, params: Value) -> Warning {
    Warning { code: code.into(), serious: true, params }
}

/// Reads what a worker reported. A warning that cannot be understood still has to reach the reviewer,
/// so it becomes a serious "unknown" one instead of being dropped.
pub fn read(list: &Value) -> Vec<Warning> {
    let mut out: Vec<Warning> = vec![];
    for w in list.as_array().into_iter().flatten() {
        // A bare code is what workers sent before warnings had a structure.
        let code = w.as_str().or(w["code"].as_str()).filter(|c| is_name(c));
        let warning = match code {
            Some(code) => Warning {
                code: code.into(),
                serious: SERIOUS.contains(&code) || w["serious"].as_bool().unwrap_or(false),
                params: params(&w["params"]),
            },
            None => Warning { code: "unknown".into(), serious: true, params: json!({}) },
        };
        if !out.contains(&warning) {
            out.push(warning);
        }
    }
    if out.len() > MAX_WARNINGS {
        // Serious ones first, so that a long list never hides one.
        out.sort_by_key(|w| !w.serious);
        // The last one stands for those that are left out.
        let left = out.split_off(MAX_WARNINGS - 1);
        let serious = left.iter().any(|w| w.serious);
        out.push(Warning { code: "more_warnings".into(), serious, params: json!({"count": left.len()}) });
    }
    out
}

/// A serious warning about the file itself, which no worker found. It has no job, and a new pass leaves it and its
/// acknowledgement alone. The log says that it was raised, so that it cannot go away in silence.
pub async fn of_source(tx: &mut Tx, department: Uuid, item: Uuid, code: &str, params: &Value) -> Result<()> {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO item_warnings (id, department_id, item_id, idx, code, serious, params) VALUES ($1,$2,$3,0,$4,true,$5)")
        .bind(id)
        .bind(department)
        .bind(item)
        .bind(code)
        .bind(params)
        .execute(&mut **tx)
        .await?;
    let entry = json!({"warning_id": id, "code": code, "serious": true, "params": params});
    tx.audit(Some(department), "item.warning_raised", ("item", item), entry);
    Ok(())
}

/// Replaces what earlier jobs said about the item, or about one of its translated files. Returns what goes into the
/// audit log, where the earlier ones stay.
pub async fn replace(tx: &mut Tx, job: &JobRow, item: Uuid, rendition: Option<Uuid>, list: &[Warning]) -> Result<Value> {
    sqlx::query("DELETE FROM item_warnings WHERE item_id = $1 AND rendition_id IS NOT DISTINCT FROM $2 AND job_id IS NOT NULL")
        .bind(item)
        .bind(rendition)
        .execute(&mut **tx)
        .await?;
    let mut entry = vec![];
    for (idx, w) in list.iter().enumerate() {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO item_warnings (id, department_id, item_id, rendition_id, job_id, idx, code, serious, params) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(id)
        .bind(job.department_id)
        .bind(item)
        .bind(rendition)
        .bind(job.id)
        .bind(idx as i32)
        .bind(&w.code)
        .bind(w.serious)
        .bind(&w.params)
        .execute(&mut **tx)
        .await?;
        entry.push(json!({"warning_id": id, "code": w.code, "serious": w.serious, "params": w.params}));
    }
    Ok(entry.into())
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    rendition_id: Option<Uuid>,
    code: String,
    serious: bool,
    params: Value,
    acknowledged_by: Option<Uuid>,
    acknowledged_at: Option<OffsetDateTime>,
    note_sealed: Option<Vec<u8>>,
}
async fn rows(conn: &mut PgConnection, key: &ItemKey) -> Result<Vec<(Option<Uuid>, Value)>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, rendition_id, code, serious, params, acknowledged_by, acknowledged_at, note_sealed FROM item_warnings
         WHERE item_id = $1 ORDER BY serious DESC, created_at, idx",
    )
    .bind(key.item)
    .fetch_all(&mut *conn)
    .await?;
    let people = People::load(conn, rows.iter().map(|r| r.acknowledged_by)).await?;
    rows.into_iter()
        .map(|r| {
            let note = key.open("item_warnings", "note", r.id, &r.note_sealed)?;
            let v = json!({"id": r.id, "code": r.code, "serious": r.serious, "params": r.params,
                "acknowledged_by": people.get(r.acknowledged_by), "acknowledged_at": text_opt(r.acknowledged_at), "note": note});
            Ok((r.rendition_id, v))
        })
        .collect()
}
/// The text of an acknowledgement whose hash the log holds. The note may repeat content, and the salt keeps it from being
/// guessed: it is random to everybody without the key of the item.
pub fn record(key: &ItemKey, warning: &Value, note: &Value, at: &Value, by: &Value) -> String {
    let salt = key.digest(&format!("salt:warning:{}", warning.as_str().unwrap_or("")));
    canonical(&json!({"salt": salt, "warning_id": warning, "note": note, "at": at, "by": by}))
}
/// The warnings about the item itself (None) and about each of its translated files.
pub async fn by_subject(conn: &mut PgConnection, key: &ItemKey) -> Result<HashMap<Option<Uuid>, Vec<Value>>> {
    let mut out: HashMap<_, Vec<Value>> = HashMap::new();
    for (rendition, v) in rows(conn, key).await? {
        out.entry(rendition).or_default().push(v);
    }
    Ok(out)
}
pub async fn of(conn: &mut PgConnection, key: &ItemKey, rendition: Option<Uuid>) -> Result<Vec<Value>> {
    Ok(by_subject(conn, key).await?.remove(&rendition).unwrap_or_default())
}
/// For the evidence pack: every warning, each with the translated file it is about, if any.
pub async fn all(conn: &mut PgConnection, key: &ItemKey) -> Result<Value> {
    let list = rows(conn, key).await?.into_iter().map(|(rendition, mut v)| {
        v["rendition_id"] = json!(rendition);
        if !v["acknowledged_at"].is_null() {
            v["record"] = record(key, &v["id"], &v["note"], &v["acknowledged_at"], &v["acknowledged_by"]["id"]).into();
        }
        v
    });
    Ok(json!({"item_id": key.item, "warnings": list.collect::<Vec<_>>()}))
}

/// Serious warnings about the items themselves that nobody has acknowledged.
pub async fn open(conn: &mut PgConnection, items: &[Uuid]) -> Result<HashMap<Uuid, i64>> {
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT item_id, count(*) FROM item_warnings WHERE item_id = ANY($1) AND rendition_id IS NULL AND serious AND acknowledged_at IS NULL GROUP BY 1",
    )
    .bind(items)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numbers_get_through_and_nothing_is_lost() {
        let list = read(&json!([
            {"code": "media_incomplete", "serious": false, "params": {"expected_ms": 120000, "decoded_ms": 74000, "said": "secret words"}},
            {"code": "second_model_heard_more", "params": {"ranges": [[1, 2], [3, "x"]]}},
            {"code": "encoding_guessed", "serious": true, "params": {"charset": "windows-1252"}},
            {"code": "encoding_guessed", "serious": true, "params": {"charset": "words of a person"}},
            "table_headers_kept", "table_headers_kept", {"code": "Free text!"}, 7,
        ]));
        let v: Vec<_> = list.iter().map(|w| (w.code.as_str(), w.serious, w.params.clone())).collect();
        assert_eq!(v[0], ("media_incomplete", true, json!({"expected_ms": 120000, "decoded_ms": 74000, "shortened": true})));
        assert_eq!(v[1], ("second_model_heard_more", true, json!({"ranges": [[1, 2], [3]], "shortened": true})));
        assert_eq!(v[2].2, json!({"charset": "windows-1252"}));
        assert_eq!(v[3].2, json!({"shortened": true}));
        assert_eq!(v[4], ("table_headers_kept", false, json!({})));
        assert_eq!(v[5], ("unknown", true, json!({})));
        assert_eq!(v.len(), 6);
        let v = read(
            &json!([{"code": "hidden_content", "params": {"places": ["sheet3", "sheet3/rows4-9", "sheet12/columns2", "slide7", "Bribes!B7", "slide7/rows1", "sheet1/rows"]}},
            {"code": "tracked_changes", "serious": false, "params": {"count": 3}}, {"code": "layout_text_not_read", "params": {"count": 1}}]),
        );
        assert_eq!(v[0].params, json!({"places": ["sheet3", "sheet3/rows4-9", "sheet12/columns2", "slide7"], "shortened": true}));
        assert_eq!(v.iter().map(|w| w.serious).collect::<Vec<_>>(), [true, true, false]);
        for code in [
            "struck_out",
            "corrections_not_written",
            "corrections_outdated",
            "words_stretched",
            "text_not_read",
            "cues_damaged",
            "drawings_not_read",
            "file_repaired",
            "numbers_differ",
            "page_styles_not_read",
            "marks_not_decided",
            "looks_not_decided",
            "cells_not_decided",
            "formulas_not_judged",
            "lines_not_translated",
            "ticks_to_compare",
            "tables_unsure",
        ] {
            assert!(read(&json!([{"code": code, "serious": false}]))[0].serious, "{code}");
        }
        let many: Value = (0..150).map(|i| json!({"code": format!("c{i}"), "serious": i == 149})).collect();
        let many = read(&many);
        assert_eq!((many.len(), many[0].serious), (MAX_WARNINGS, true));
        assert_eq!(many[99], Warning { code: "more_warnings".into(), serious: false, params: json!({"count": 51}) });
        let serious: Value = (0..101).map(|i| json!({"code": format!("c{i}"), "serious": true})).collect();
        assert_eq!(read(&serious)[99], Warning { code: "more_warnings".into(), serious: true, params: json!({"count": 2}) });
        assert_eq!(read(&json!((0..100).map(|i| format!("c{i}")).collect::<Vec<_>>()))[99].code, "c99");
    }
}
