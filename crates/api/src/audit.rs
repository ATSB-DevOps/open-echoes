//! Append-only, hash-chained audit log. One chain per department and one for the platform.
//!
//! body_hash covers everything except the position; entry_hash covers (seq, prev_hash, body_hash).
//! An extract can therefore show only the body_hash of entries about other items and still prove
//! that every full entry sits in the signed chain.
//!
//! Hashes alone cannot show that the end of a chain is gone. Three things outside the chain can: the mark
//! (how far the chain ever got), the numbered checkpoints, and a department's heads in the platform chain.

mod check;
mod heads;
pub mod outside;

pub use check::{Problem, Verification, newest_is_gone, verify, verify_and_store};
pub use heads::{compare, covers_nothing, heads};

use crate::crypto::{SigningKey, canonical, sha256_hex};
use crate::error::Result;
use crate::state::AppState;
use crate::util::{now_ms, text};
use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

pub const GENESIS: &str = "genesis";

/// What anybody needs to check a signature of this installation. The key is made once, so its row never changes.
pub async fn signing_key(conn: &mut PgConnection, state: &AppState) -> Result<Value> {
    let since: time::OffsetDateTime =
        sqlx::query_scalar("SELECT updated_at FROM settings WHERE key = 'signing_key'").fetch_one(conn).await?;
    Ok(serde_json::json!({"fingerprint": state.signing.fingerprint(), "public_key": state.signing.public_key(), "since": text(since)}))
}

pub struct Entry {
    pub department: Option<Uuid>,
    pub actor: String,
    pub action: String,
    pub object_type: Option<String>,
    pub object_id: Option<String>,
    pub detail: Value,
    pub request_id: Option<String>,
}

#[derive(FromRow, Clone, Debug)]
pub struct Row {
    pub seq: i64,
    pub department_id: Option<Uuid>,
    pub actor: String,
    pub action: String,
    pub object_type: Option<String>,
    pub object_id: Option<String>,
    pub detail: String,
    pub at_ms: i64,
    pub request_id: Option<String>,
    pub body_hash: String,
    pub prev_hash: String,
    pub entry_hash: String,
}

impl Row {
    pub fn compute_body_hash(&self) -> String {
        let text = |o: &Option<String>| o.clone().unwrap_or_default();
        sha256_hex(
            [
                self.department_id.map(|d| d.to_string()).unwrap_or_default(),
                self.actor.clone(),
                self.action.clone(),
                text(&self.object_type),
                text(&self.object_id),
                self.detail.clone(),
                self.at_ms.to_string(),
                text(&self.request_id),
            ]
            .join("\n")
            .as_bytes(),
        )
    }
}

pub fn chain_id(department: Option<Uuid>) -> Uuid {
    department.unwrap_or(Uuid::nil())
}
pub fn entry_hash(seq: i64, prev_hash: &str, body_hash: &str) -> String {
    sha256_hex(format!("{seq}\n{prev_hash}\n{body_hash}").as_bytes())
}
pub const ROW: &str =
    "seq, department_id, actor, action, object_type, object_id, detail, at_ms, request_id, body_hash, prev_hash, entry_hash";
/// The platform entry that repeats a department's checkpoint.
pub const ANCHOR: &str = "audit.sealed";
/// In that entry: how many checkpoints the platform's own chain had by then.
pub const PLATFORM_POINTS: &str = "platform_checkpoints";
/// The hash of the last of them.
pub const PLATFORM_HASH: &str = "platform_checkpoint_hash";

fn lock_key(chain: Uuid) -> i64 {
    let b = chain.as_bytes();
    i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// How far a chain ever got.
#[derive(FromRow, Clone, Debug)]
pub struct Mark {
    pub entries: i64,
    pub head_hash: String,
    pub checkpoints: i64,
    pub problem: Option<String>,
}
pub async fn mark(conn: &mut PgConnection, chain: Uuid) -> Result<Option<Mark>> {
    Ok(sqlx::query_as("SELECT entries, head_hash, checkpoints, problem FROM audit_marks WHERE chain = $1")
        .bind(chain)
        .fetch_optional(conn)
        .await?)
}
/// Locks a chain until the transaction ends and returns the position and hash of its last entry.
async fn lock_head(conn: &mut PgConnection, chain: Uuid) -> Result<Option<(i64, String)>> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(lock_key(chain)).execute(&mut *conn).await?;
    Ok(sqlx::query_as("SELECT seq, entry_hash FROM audit_log WHERE chain = $1 ORDER BY seq DESC LIMIT 1")
        .bind(chain)
        .fetch_optional(conn)
        .await?)
}

/// Appends one entry. The caller's transaction must be able to see the chain.
pub async fn append(conn: &mut PgConnection, entry: &Entry) -> Result<()> {
    let chain = chain_id(entry.department);
    let (last, prev_hash) = lock_head(conn, chain).await?.unwrap_or((0, GENESIS.into()));
    let known = mark(conn, chain).await?;
    // Writing goes on, but the gap stays on record: later entries must not make the chain look whole again.
    let whole = match &known {
        Some(m) => m.entries == last && m.head_hash == prev_hash,
        None => last == 0,
    };
    let mut row = Row {
        seq: last + 1,
        department_id: entry.department,
        actor: entry.actor.clone(),
        action: entry.action.clone(),
        object_type: entry.object_type.clone(),
        object_id: entry.object_id.clone(),
        detail: canonical(&entry.detail),
        at_ms: now_ms(),
        request_id: entry.request_id.clone(),
        body_hash: String::new(),
        prev_hash,
        entry_hash: String::new(),
    };
    row.body_hash = row.compute_body_hash();
    row.entry_hash = entry_hash(row.seq, &row.prev_hash, &row.body_hash);
    sqlx::query(
        "INSERT INTO audit_log (chain, seq, department_id, actor, action, object_type, object_id, detail, at_ms,
           request_id, body_hash, prev_hash, entry_hash) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
    )
    .bind(chain)
    .bind(row.seq)
    .bind(row.department_id)
    .bind(&row.actor)
    .bind(&row.action)
    .bind(&row.object_type)
    .bind(&row.object_id)
    .bind(&row.detail)
    .bind(row.at_ms)
    .bind(&row.request_id)
    .bind(&row.body_hash)
    .bind(&row.prev_hash)
    .bind(&row.entry_hash)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO audit_marks AS m (chain, department_id, entries, head_hash, problem) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (chain) DO UPDATE SET entries = greatest(m.entries, $3), head_hash = $4, problem = coalesce(m.problem, $5)",
    )
    .bind(chain)
    .bind(row.department_id)
    .bind(row.seq)
    .bind(&row.entry_hash)
    .bind((!whole).then_some("shortened"))
    .execute(conn)
    .await?;
    Ok(())
}

#[derive(FromRow, Clone, Debug, Serialize)]
pub struct Checkpoint {
    pub chain: Uuid,
    pub seq: i64,
    pub entry_hash: String,
    pub at_ms: i64,
    pub signature: String,
    pub key_fingerprint: String,
    /// Its place among the checkpoints of the chain, from 1. Null in checkpoints from before they were numbered.
    pub number: Option<i64>,
    pub entries: Option<i64>,
    /// Hash of the checkpoint before it.
    pub prev_hash: Option<String>,
}
const POINT: &str = "chain, seq, entry_hash, at_ms, signature, key_fingerprint, number, entries, prev_hash";

impl Checkpoint {
    /// The exact bytes that are signed.
    pub fn message(&self) -> String {
        match (self.number, self.entries, &self.prev_hash) {
            (Some(number), Some(entries), Some(prev)) => format!(
                "echoes-checkpoint-v2\n{}\n{number}\n{}\n{}\n{entries}\n{prev}\n{}",
                self.chain, self.seq, self.entry_hash, self.at_ms
            ),
            _ => format!("echoes-checkpoint-v1\n{}\n{}\n{}\n{}", self.chain, self.seq, self.entry_hash, self.at_ms),
        }
    }
    /// What the next checkpoint repeats.
    pub fn hash(&self) -> String {
        sha256_hex(format!("{}\n{}", self.message(), self.signature).as_bytes())
    }
}
pub async fn checkpoints(conn: &mut PgConnection, chain: Uuid) -> Result<Vec<Checkpoint>> {
    let sql = format!("SELECT {POINT} FROM audit_checkpoints WHERE chain = $1 ORDER BY seq, at_ms");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(chain).fetch_all(conn).await?)
}
/// The last checkpoint before an entry.
pub async fn checkpoint_before(conn: &mut PgConnection, chain: Uuid, seq: i64) -> Result<Option<Checkpoint>> {
    let sql = format!("SELECT {POINT} FROM audit_checkpoints WHERE chain = $1 AND seq < $2 ORDER BY seq DESC, at_ms DESC LIMIT 1");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(chain).bind(seq).fetch_optional(conn).await?)
}
pub async fn last_checkpoint(conn: &mut PgConnection, chain: Uuid) -> Result<Option<Checkpoint>> {
    let sql = format!("SELECT {POINT} FROM audit_checkpoints WHERE chain = $1 ORDER BY seq DESC, at_ms DESC LIMIT 1");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(chain).fetch_optional(conn).await?)
}

/// Signs the head of a chain; the flag says whether a checkpoint was added. When the head is already signed, that one
/// is returned. Use Tx::checkpoint, which also writes the head of a department into the platform chain.
pub async fn checkpoint(conn: &mut PgConnection, key: &SigningKey, department: Option<Uuid>) -> Result<Option<(Checkpoint, bool)>> {
    let chain = chain_id(department);
    let Some((seq, entry_hash)) = lock_head(conn, chain).await? else {
        return Ok(None);
    };
    let last = last_checkpoint(conn, chain).await?;
    if let Some(last) = last.as_ref().filter(|l| l.seq == seq && l.entry_hash == entry_hash) {
        return Ok(Some((last.clone(), false)));
    }
    let entries: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE chain = $1").bind(chain).fetch_one(&mut *conn).await?;
    // The number comes from the mark, never from the checkpoints that are left, so a removed one leaves a gap.
    let number: i64 = sqlx::query_scalar(
        "INSERT INTO audit_marks AS m (chain, department_id, entries, head_hash, checkpoints, problem) VALUES ($1,$2,$3,$4,1,'shortened')
         ON CONFLICT (chain) DO UPDATE SET checkpoints = m.checkpoints + 1 RETURNING checkpoints",
    )
    .bind(chain)
    .bind(department)
    .bind(seq)
    .bind(&entry_hash)
    .fetch_one(&mut *conn)
    .await?;
    let mut point = Checkpoint {
        chain,
        seq,
        entry_hash,
        at_ms: now_ms(),
        signature: String::new(),
        key_fingerprint: key.fingerprint(),
        number: Some(number),
        entries: Some(entries),
        prev_hash: Some(last.map_or(GENESIS.into(), |l| l.hash())),
    };
    point.signature = key.sign(point.message().as_bytes());
    sqlx::query(
        "INSERT INTO audit_checkpoints (id, chain, department_id, seq, entry_hash, at_ms, signature, key_fingerprint, number, entries, prev_hash)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(Uuid::new_v4())
    .bind(chain)
    .bind(department)
    .bind(point.seq)
    .bind(&point.entry_hash)
    .bind(point.at_ms)
    .bind(&point.signature)
    .bind(&point.key_fingerprint)
    .bind(point.number)
    .bind(point.entries)
    .bind(&point.prev_hash)
    .execute(conn)
    .await?;
    Ok(Some((point, true)))
}

/// Every chain by name, the platform's first.
pub async fn all_chains(conn: &mut PgConnection) -> Result<Vec<(Option<Uuid>, String)>> {
    let mut list = vec![(None, "Platform".to_owned())];
    let rows: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, name FROM departments ORDER BY name").fetch_all(conn).await?;
    list.extend(rows.into_iter().map(|(id, name)| (Some(id), name)));
    Ok(list)
}
