//! What happened to a statement besides its text: who named an unknown speaker under it, marks that went, a read-back
//! through an interpreter that the present version no longer has, signatures without a handover. See CONTRACT sections 31
//! and 32.

use super::statements::{self, Content, StatementRow};
use super::unnamed::{MarkRemoved, Unnamed};
use super::{ItemKey, segments};
use crate::authz::ItemRow;
use crate::db::Tx;
use crate::error::Result;
use crate::util::{People, text};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use time::OffsetDateTime;
use uuid::Uuid;

/// The words of these places as the transcript has them now.
pub async fn spoken(conn: &mut PgConnection, key: &ItemKey, places: impl IntoIterator<Item = Uuid>) -> Result<HashMap<Uuid, String>> {
    let mut out = HashMap::new();
    for id in places {
        out.insert(id, segments::one(&mut *conn, key, id).await?.text);
    }
    Ok(out)
}

/// The blocks that lost their mark in earlier saves, as they were until then.
pub async fn unmarked(conn: &mut PgConnection, key: &ItemKey, id: Uuid, removed: &[MarkRemoved]) -> Result<Vec<statements::Block>> {
    let mut versions: HashMap<i32, Content> = HashMap::new();
    let mut out = vec![];
    for r in removed {
        let version = r.version - 1;
        if let Entry::Vacant(e) = versions.entry(version) {
            e.insert(statements::content(&mut *conn, key, id, version).await?.0);
        }
        out.extend(versions[&version].blocks.iter().find(|b| b.id == r.block_id).cloned());
    }
    Ok(out)
}

/// Before words of an unknown speaker get a speaker: the statements of the item that are not locked and rest on them, each
/// with the blocks that do.
pub async fn resting_on(conn: &mut PgConnection, key: &ItemKey, item: &ItemRow, segment: Uuid) -> Result<Vec<(StatementRow, Vec<String>)>> {
    let rows: Vec<StatementRow> =
        sqlx::query_as("SELECT * FROM statements WHERE item_id = $1 AND status <> 'locked' ORDER BY created_at, id")
            .bind(item.id)
            .fetch_all(&mut *conn)
            .await?;
    let mut out = vec![];
    for s in rows {
        let unnamed = Unnamed::load(&mut *conn, item, &s).await?;
        let content = statements::content(&mut *conn, key, s.id, s.version).await?.0;
        let blocks: Vec<String> = content.blocks.iter().filter(|b| unnamed.segments(b).contains(&segment)).map(|b| b.id.clone()).collect();
        // Whoever changes the name again has decided about the same words.
        let blocks = if blocks.is_empty() { named_before(&mut *conn, s.id, segment).await? } else { blocks };
        if !blocks.is_empty() {
            out.push((s, blocks));
        }
    }
    Ok(out)
}
async fn named_before(conn: &mut PgConnection, statement: Uuid, segment: Uuid) -> Result<Vec<String>> {
    let blocks: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT block_ids FROM statement_speaker_namings WHERE statement_id = $1 AND segment_id = $2 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(statement)
    .bind(segment)
    .fetch_optional(conn)
    .await?;
    Ok(blocks.unwrap_or_default())
}

/// Records that a person named the speaker of words that these statements rest on. That settles their marks as confirming
/// them would, so the person has worked on them.
pub async fn named(
    tx: &mut Tx,
    item: &ItemRow,
    segment: Uuid,
    speaker: &str,
    by: Uuid,
    under: &[(StatementRow, Vec<String>)],
) -> Result<()> {
    for (s, blocks) in under {
        sqlx::query(
            "INSERT INTO statement_speaker_namings (id, department_id, item_id, statement_id, version, segment_id, block_ids, speaker, named_by)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(Uuid::new_v4())
        .bind(item.department_id)
        .bind(item.id)
        .bind(s.id)
        .bind(s.version)
        .bind(segment)
        .bind(blocks)
        .bind(speaker)
        .bind(by)
        .execute(&mut **tx)
        .await?;
        let detail = json!({"statement_id": s.id, "version": s.version, "segment_id": segment, "block_ids": blocks, "speaker": speaker});
        tx.audit(Some(item.department_id), "statement.speaker_named", ("item", item.id), detail);
        tx.emit(crate::db::LiveEvent::Statement { id: s.id });
    }
    Ok(())
}
pub async fn namings(conn: &mut PgConnection, id: Uuid) -> Result<Vec<Value>> {
    type Row = (i32, Uuid, Vec<String>, String, Uuid, OffsetDateTime);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT version, segment_id, block_ids, speaker, named_by, created_at FROM statement_speaker_namings WHERE statement_id = $1 ORDER BY created_at, id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let people = People::load(conn, rows.iter().map(|r| Some(r.4))).await?;
    let one = |(version, segment, blocks, speaker, by, at): Row| json!({"segment_id": segment, "block_ids": blocks, "speaker": speaker, "version": version, "by": people.get(Some(by)), "at": text(at)});
    Ok(rows.into_iter().map(one).collect())
}

pub async fn marks(conn: &mut PgConnection, removed: &[MarkRemoved]) -> Result<Vec<Value>> {
    let people = People::load(conn, removed.iter().map(|r| Some(r.by))).await?;
    let one = |r: &MarkRemoved| {
        let mut v = serde_json::to_value(r)?;
        v["by"] = people.get(Some(r.by));
        Ok(v)
    };
    removed.iter().map(one).collect()
}

/// The earlier versions that were read back through an interpreter, when the present one was read back without one.
pub async fn interpreter_dropped(conn: &mut PgConnection, s: &StatementRow, readback: &Value) -> Result<Vec<i32>> {
    if readback["method"].as_str().is_none_or(|m| m == "interpreter") {
        return Ok(vec![]);
    }
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT version FROM readbacks WHERE statement_id = $1 AND version < $2 AND method = 'interpreter' ORDER BY version",
    )
    .bind(s.id)
    .bind(s.version)
    .fetch_all(conn)
    .await?)
}

/// The signatures of a witness or an interpreter that were not made on a device handed over to them, or of which nobody
/// wrote that down: those of the versions that were sent back, oldest first, then those of the present one. The server has
/// refused such signatures since it asks for the handover.
pub fn signed_without_handover(version: i32, signatures: &[Value], sent_back: &[Value]) -> Vec<Value> {
    let before = sent_back.iter().flat_map(|b| b["signatures"].as_array().into_iter().flatten().map(|s| (b["version"].clone(), s)));
    before
        .chain(signatures.iter().map(|s| (version.into(), s)))
        .filter(|(_, s)| s["signer_role"] != "officer" && s["handed_over"] != true)
        .map(|(version, s)| json!({"version": version, "signature_id": s["id"], "signer_role": s["signer_role"], "signer_name": s["signer_name"], "handed_over": s["handed_over"]}))
        .collect()
}

/// The other statements of the item that are not locked. A fresh one may have been written to be rid of what is on the
/// others, so the lock names them.
pub async fn other_unlocked(conn: &mut PgConnection, s: &StatementRow) -> Result<Vec<Value>> {
    let rows: Vec<(Uuid, String, i32, Value, String)> = sqlx::query_as(
        "SELECT id, status, version, template, language FROM statements WHERE item_id = $1 AND id <> $2 AND status <> 'locked' ORDER BY created_at, id",
    )
    .bind(s.item_id)
    .bind(s.id)
    .fetch_all(conn)
    .await?;
    let one = |(id, status, version, template, language): (Uuid, String, i32, Value, String)| json!({"id": id, "status": status, "version": version, "template_name": template["name"], "language": language});
    Ok(rows.into_iter().map(one).collect())
}
