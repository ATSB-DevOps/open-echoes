//! What a certificate covers, who worked on it, and the certificates themselves.

use super::{ItemKey, readings, segments, speakers};
use crate::authz::ItemRow;
use crate::crypto::{canonical, sha256_hex};
use crate::error::Result;
use crate::util::{People, text, text_opt};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use time::OffsetDateTime;
use uuid::Uuid;

/// The form of the text that new certificates cover.
pub const FORMAT: i16 = 2;

/// The transcript as a certificate sees it: one list per segment, in order, holding segment id, revision, start, end,
/// speaker label, speaker name, role and text. Form 2 adds what is in dispute and the other readings; form 1 is what
/// certificates from before that cover. Canonical JSON, so the same transcript always has the same hash.
pub async fn transcript(conn: &mut PgConnection, key: &ItemKey, generation: i32, format: i16) -> Result<String> {
    let names: HashMap<String, Value> =
        speakers(&mut *conn, key).await?.into_iter().map(|s| (s["label"].as_str().unwrap_or("").to_owned(), s)).collect();
    let lines: Vec<Value> = segments::load(conn, key, generation)
        .await?
        .into_iter()
        .map(|s| {
            let who = s.speaker.as_ref().and_then(|l| names.get(l));
            let mut line =
                json!([s.id, s.revision, s.start_ms, s.end_ms, s.speaker, who.map(|w| &w["name"]), who.map(|w| &w["role"]), s.text]);
            if let (true, Some(line)) = (format > 1, line.as_array_mut()) {
                let marks = readings::list(&s.words).into_iter();
                line.push(marks.map(|r| json!([r.at, r.count, r.text, r.disputed, r.alt, r.alt_from])).collect());
            }
            line
        })
        .collect();
    Ok(canonical(&if format > 1 { json!({"format": format!("echoes-transcript-v{format}"), "segments": lines}) } else { lines.into() }))
}
/// The form that the certificate which holds now was made in, or else the newest.
pub async fn format(conn: &mut PgConnection, item: Uuid) -> Result<i16> {
    let kept: Option<i16> = sqlx::query_scalar(
        "SELECT coalesce(transcript_format, 1::smallint) FROM certifications WHERE item_id = $1 AND reopened_at IS NULL",
    )
    .bind(item)
    .fetch_optional(conn)
    .await?;
    Ok(kept.unwrap_or(FORMAT))
}

/// Words on which the models disagree and that no person has settled, in the text as it is now. Read from the sealed
/// words themselves, not from the figures kept for dashboards.
pub async fn open_marks(conn: &mut PgConnection, key: &ItemKey, generation: i32) -> Result<i64> {
    Ok(segments::load(conn, key, generation).await?.iter().map(segments::Seg::open_marks).sum())
}

/// Whether this person changed anything in the current pass: text, speakers, their names, or a translated line.
pub async fn worked_on(conn: &mut PgConnection, item: &ItemRow, user: Uuid) -> Result<bool> {
    // last_edited_by covers speaker names from before their changes were kept.
    if item.last_edited_by == Some(user) {
        return Ok(true);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM segment_revisions r JOIN segments s ON s.id = r.segment_id WHERE s.item_id = $1 AND s.generation = $2 AND r.author_id = $3)
             OR EXISTS (SELECT 1 FROM speaker_changes WHERE item_id = $1 AND generation = $2 AND author_id = $3)
             OR EXISTS (SELECT 1 FROM rendition_line_revisions r JOIN segments s ON s.id = r.segment_id WHERE s.item_id = $1 AND s.generation = $2 AND r.author_id = $3)
             OR EXISTS (SELECT 1 FROM rendition_segments r JOIN segments s ON s.id = r.segment_id WHERE s.item_id = $1 AND s.generation = $2 AND r.edited_by = $3)",
    )
    .bind(item.id)
    .bind(item.generation)
    .bind(user)
    .fetch_one(conn)
    .await?)
}

pub struct Certificate<'a> {
    pub by: Uuid,
    pub note: Option<&'a str>,
    pub self_certified: bool,
    pub open_marks: i64,
}
/// Adds a certificate over the transcript as it is now and returns the transcript's hash. The caller holds the item.
pub async fn issue(conn: &mut PgConnection, key: &ItemKey, item: &ItemRow, c: Certificate<'_>) -> Result<String> {
    let sha = sha256_hex(transcript(&mut *conn, key, item.generation, FORMAT).await?.as_bytes());
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO certifications (id, department_id, item_id, generation, transcript_version, transcript_sha256, self_certified, note_sealed, certified_by, open_marks, transcript_format)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(id)
    .bind(item.department_id)
    .bind(item.id)
    .bind(item.generation)
    .bind(item.transcript_version)
    .bind(&sha)
    .bind(c.self_certified)
    .bind(c.note.map(|n| key.seal("certifications", "note", id, n)).transpose()?)
    .bind(c.by)
    .bind(c.open_marks as i32)
    .bind(FORMAT)
    .execute(conn)
    .await?;
    Ok(sha)
}
/// Closes the open certificate. It stays on record with who took it back and why.
pub async fn close(conn: &mut PgConnection, item: Uuid, by: Uuid, reason: &str) -> Result<()> {
    sqlx::query(
        "UPDATE certifications SET reopened_by = $2, reopened_at = now(), reopen_reason = $3 WHERE item_id = $1 AND reopened_at IS NULL",
    )
    .bind(item)
    .bind(by)
    .bind(reason)
    .execute(conn)
    .await?;
    Ok(())
}

/// The certificate that holds now, as exports, packs and the history of a segment name it.
pub async fn current(conn: &mut PgConnection, key: &ItemKey) -> Result<Value> {
    Ok(all(conn, key).await?.into_iter().rfind(|c| c["reopened_at"].is_null()).unwrap_or_default())
}

/// Every certificate of an item, oldest first, also those that were taken back.
pub async fn all(conn: &mut PgConnection, key: &ItemKey) -> Result<Vec<Value>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        generation: i32,
        transcript_version: i32,
        transcript_sha256: Option<String>,
        transcript_format: Option<i16>,
        self_certified: bool,
        note_sealed: Option<Vec<u8>>,
        open_marks: Option<i32>,
        certified_by: Uuid,
        certified_at: OffsetDateTime,
        reopened_by: Option<Uuid>,
        reopened_at: Option<OffsetDateTime>,
        reopen_reason: Option<String>,
    }
    let rows: Vec<Row> = sqlx::query_as("SELECT * FROM certifications WHERE item_id = $1 ORDER BY certified_at, id")
        .bind(key.item)
        .fetch_all(&mut *conn)
        .await?;
    let people = People::load(conn, rows.iter().flat_map(|r| [Some(r.certified_by), r.reopened_by])).await?;
    rows.into_iter()
        .map(|r| {
            // A row that somebody copied has a note that does not open. That is said about the row and does not stop the evidence.
            let note = key.open("certifications", "note", r.id, &r.note_sealed).unwrap_or_else(|_| Some("[cannot be opened]".into()));
            Ok(json!({"id": r.id, "pass": r.generation, "transcript_version": r.transcript_version, "transcript_sha256": r.transcript_sha256,
                "transcript_format": r.transcript_format.unwrap_or(1),
                "self_certified": r.self_certified, "note": note,
                "open_marks": r.open_marks, "certified_by": people.get(Some(r.certified_by)),
                "certified_at": text(r.certified_at), "reopened_by": people.get(r.reopened_by), "reopened_at": text_opt(r.reopened_at), "reopen_reason": r.reopen_reason}))
        })
        .collect()
}
