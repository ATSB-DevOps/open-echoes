//! Whoever says something about a thing that others can change names the state of it that he saw. When that is no longer the
//! present one, nothing is saved: his word must not stand for what he never read. See CONTRACT section 39.

use super::ItemKey;
use crate::error::{AppError, Result};
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub fn changed(what: &str) -> AppError {
    AppError::conflict("seen_changed", format!("{what} Reload the page, look at it again, and then save."))
}

/// The revision of each place of the transcript as the person had it before him. A place that was not there is left out.
pub type Places = HashMap<Uuid, i32>;

/// Everything cited stands as the person saw it. `before` are the places that were cited already: of those, one that is no
/// longer in the transcript may stay, when he saw that it is not.
pub async fn places(conn: &mut PgConnection, item: Uuid, seen: &Places, cited: &HashSet<Uuid>, before: &HashSet<Uuid>) -> Result<()> {
    let ids: Vec<Uuid> = cited.iter().copied().collect();
    let rows: Vec<(Uuid, i32, bool)> = sqlx::query_as(
        "SELECT s.id, s.revision, s.generation = i.generation AND s.merged_into IS NULL FROM segments s JOIN items i ON i.id = s.item_id
         WHERE s.item_id = $1 AND s.id = ANY($2)",
    )
    .bind(item)
    .bind(&ids)
    .fetch_all(conn)
    .await?;
    let same = |(id, revision, current): &(Uuid, i32, bool)| match current {
        true => seen.get(id) == Some(revision),
        false => !seen.contains_key(id) && before.contains(id),
    };
    // One of another item is none that anybody could have seen here.
    if rows.len() != ids.len() {
        return Err(AppError::not_found());
    }
    if rows.iter().all(same) {
        return Ok(());
    }
    Err(changed("A part of the transcript that this refers to was changed after you opened it."))
}

/// The number of each speaker label. It rises when the label gets another name or role, and with every new pass, where the
/// same label can be somebody else.
pub async fn speakers(conn: &mut PgConnection, item: Uuid) -> Result<HashMap<String, i32>> {
    let rows: Vec<(String, i32)> = sqlx::query_as(
        "SELECT s.label, i.generation + (SELECT count(*) FROM speaker_changes c WHERE c.item_id = s.item_id AND c.label = s.label)::int
         FROM speakers s JOIN items i ON i.id = s.item_id WHERE s.item_id = $1",
    )
    .bind(item)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().collect())
}
pub fn speaker_changed() -> AppError {
    changed("This speaker was given another name or role, or the recording was read again, after you opened it.")
}

pub async fn signatures(conn: &mut PgConnection, statement: Uuid, version: i32, expected: i64) -> Result<()> {
    let now: i64 = sqlx::query_scalar("SELECT count(*) FROM signatures WHERE statement_id = $1 AND version = $2")
        .bind(statement)
        .bind(version)
        .fetch_one(conn)
        .await?;
    if now == expected { Ok(()) } else { Err(changed("This statement was signed after you opened it.")) }
}

/// The warnings about the item itself whose answers can be read now.
pub async fn answered_warnings(conn: &mut PgConnection, key: &ItemKey) -> Result<HashSet<Uuid>> {
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM item_warnings WHERE item_id = $1 AND rendition_id IS NULL AND acknowledged_at IS NOT NULL")
            .bind(key.item)
            .fetch_all(conn)
            .await?;
    Ok(ids.into_iter().collect())
}

/// Another value as soon as anything in the item is not what it was. For whoever decides about all of it.
pub async fn state(conn: &mut PgConnection, item: Uuid) -> Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT encode(sha256(convert_to(jsonb_build_array(i.status, i.generation, i.transcript_version, i.classification, i.legal_hold,
             extract(epoch FROM i.retention_until), encode(i.title_sealed, 'hex'),
             i.restricted, (SELECT jsonb_agg(user_id ORDER BY user_id) FROM item_acl WHERE item_id = i.id),
             (SELECT jsonb_agg(jsonb_build_array(id, status) ORDER BY id) FROM renditions WHERE item_id = i.id),
             (SELECT count(*) FROM rendition_line_revisions WHERE item_id = i.id),
             (SELECT jsonb_agg(jsonb_build_array(id, status, version) ORDER BY id) FROM statements WHERE item_id = i.id),
             (SELECT count(*) FROM signatures WHERE item_id = i.id),
             (SELECT count(*) FROM certifications WHERE item_id = i.id),
             (SELECT jsonb_agg(jsonb_build_array(id, acknowledged_at IS NOT NULL) ORDER BY id) FROM item_warnings WHERE item_id = i.id)
           )::text, 'UTF8')), 'hex') FROM items i WHERE i.id = $1",
    )
    .bind(item)
    .fetch_one(conn)
    .await?)
}
