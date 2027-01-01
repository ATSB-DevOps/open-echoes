//! Checking a chain: every hash, every checkpoint, and that nothing is missing at the end.

use super::{
    ANCHOR, Checkpoint, GENESIS, PLATFORM_HASH, PLATFORM_POINTS, ROW, Row, chain_id, checkpoints, entry_hash, last_checkpoint, mark,
};
use crate::crypto::SigningKey;
use crate::db::Tx;
use crate::error::Result;
use crate::measures::raise;
use crate::state::AppState;
use crate::util::{ms_to_text, now_ms};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;

/// Entries read at once. Each batch is a query of its own, so no chain is too long for the statement timeout.
pub const BATCH: i64 = 2000;
/// The platform's chain gets its first checkpoint within minutes. If it is older and has none, it has lost them.
const FIRST_CHECKPOINT_MS: i64 = 3_600_000;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    EntryChanged,
    Shortened,
    NoCheckpoint,
    CheckpointMissing,
}
impl Problem {
    pub fn words(self) -> &'static str {
        match self {
            Self::EntryChanged => "an entry or a checkpoint was changed or removed",
            Self::Shortened => "entries at the end are missing",
            Self::NoCheckpoint => "it has no signed checkpoint",
            Self::CheckpointMissing => "a signed checkpoint is missing",
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Verification {
    pub valid: bool,
    pub problem: Option<Problem>,
    pub entries: i64,
    pub broken_at: Option<i64>,
    pub checkpoints: i64,
    pub last_checkpoint_at: Option<String>,
}

/// What the platform chain says about the checkpoints of a chain. It is written with them, and whoever changes it breaks
/// the platform chain. So a chain whose checkpoints were taken away, mark and all, is told from one that never had any.
#[derive(Default)]
struct Anchors {
    /// Every position that was signed, with the hash of its entry. Two for one position mean that one was replaced.
    heads: HashMap<i64, Vec<String>>,
    /// The most checkpoints there ever were.
    number: i64,
    /// Checkpoints by number, with their hashes. One that was taken away and signed again under its number has another hash.
    hashes: Vec<(i64, String)>,
}
/// The checkpoint that an entry in the platform chain names: how many there were, and the hash of the last one.
fn named(detail: &Value, department: Option<Uuid>) -> (Option<i64>, Option<String>) {
    let (number, hash) = if department.is_some() { ("number", "checkpoint_hash") } else { (PLATFORM_POINTS, PLATFORM_HASH) };
    (detail[number].as_i64(), detail[hash].as_str().map(str::to_owned))
}
async fn anchors(conn: &mut PgConnection, department: Option<Uuid>) -> Result<Anchors> {
    let details: Vec<String> =
        sqlx::query_scalar("SELECT detail FROM audit_log WHERE chain = $1 AND action = $2 AND ($3::text IS NULL OR object_id = $3)")
            .bind(chain_id(None))
            .bind(ANCHOR)
            .bind(department.map(|d| d.to_string()))
            .fetch_all(conn)
            .await?;
    let mut out = Anchors::default();
    for d in details {
        let d: Value = serde_json::from_str(&d).unwrap_or_default();
        let (Some(number), hash) = named(&d, department) else { continue };
        out.number = out.number.max(number);
        out.hashes.extend(hash.map(|h| (number, h)));
        if let Some(seq) = d["seq"].as_i64().filter(|_| department.is_some()) {
            out.heads.entry(seq).or_default().push(d["entry_hash"].as_str().unwrap_or("").to_owned());
        }
    }
    Ok(out)
}

/// Whether the newest checkpoint is gone that the platform chain names. Signing would put another one in its place, so this
/// is asked before. A chain that nobody has signed yet has lost nothing.
pub async fn newest_is_gone(conn: &mut PgConnection, department: Option<Uuid>) -> Result<bool> {
    let detail: Option<String> = sqlx::query_scalar(
        "SELECT detail FROM audit_log WHERE chain = $1 AND action = $2 AND ($3::text IS NULL OR object_id = $3) ORDER BY seq DESC LIMIT 1",
    )
    .bind(chain_id(None))
    .bind(ANCHOR)
    .bind(department.map(|d| d.to_string()))
    .fetch_optional(&mut *conn)
    .await?;
    let detail: Value = detail.and_then(|d| serde_json::from_str(&d).ok()).unwrap_or_default();
    let (Some(number), hash) = named(&detail, department) else { return Ok(false) };
    let last = last_checkpoint(conn, chain_id(department)).await?;
    let there = last.as_ref().and_then(|l| l.number).unwrap_or(0);
    Ok(there < number || there == number && last.zip(hash).is_some_and(|(l, h)| l.hash() != h))
}

/// Walks a chain. The transaction must see the platform chain too.
pub async fn verify(conn: &mut PgConnection, key: &SigningKey, department: Option<Uuid>) -> Result<Verification> {
    let chain = chain_id(department);
    // Read before the entries: what is written meanwhile only makes the chain longer.
    let mark = mark(conn, chain).await?;
    let anchors = anchors(conn, department).await?;
    let points = checkpoints(conn, chain).await?;
    let mut result = Verification {
        valid: true,
        problem: None,
        entries: 0,
        broken_at: None,
        checkpoints: points.len() as i64,
        last_checkpoint_at: points.last().map(|p| ms_to_text(p.at_ms)),
    };
    let mut fail = |problem: Problem, at: Option<i64>| {
        // The first finding stays: a changed entry says more than what follows from it.
        if result.valid {
            (result.valid, result.problem, result.broken_at) = (false, Some(problem), at);
        }
    };
    // Positions whose hash is known from outside the chain.
    let mut known = anchors.heads;
    if let Some(m) = mark.as_ref().filter(|m| m.problem.is_none()) {
        known.entry(m.entries).or_default().push(m.head_hash.clone());
    }

    let sql = format!("SELECT {ROW} FROM audit_log WHERE chain = $1 AND seq > $2 ORDER BY seq LIMIT {BATCH}");
    let (mut last, mut prev, mut entries, mut started) = (0i64, GENESIS.to_owned(), 0i64, None);
    let mut next_point = points.iter().peekable();
    'chain: loop {
        let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql.clone())).bind(chain).bind(last).fetch_all(&mut *conn).await?;
        let full = rows.len() as i64 == BATCH;
        for row in rows {
            entries += 1;
            started.get_or_insert(row.at_ms);
            let body = row.compute_body_hash();
            if row.seq != last + 1
                || row.prev_hash != prev
                || body != row.body_hash
                || entry_hash(row.seq, &row.prev_hash, &body) != row.entry_hash
            {
                fail(Problem::EntryChanged, Some(last + 1));
                break 'chain;
            }
            while let Some(point) = next_point.next_if(|p| p.seq <= row.seq) {
                let counted = point.entries.is_none_or(|n| n == point.seq);
                if point.entry_hash != row.entry_hash || !counted || !key.verify(point.message().as_bytes(), &point.signature) {
                    fail(Problem::EntryChanged, Some(point.seq));
                }
            }
            if known.get(&row.seq).is_some_and(|hashes| hashes.iter().any(|h| *h != row.entry_hash)) {
                fail(Problem::EntryChanged, Some(row.seq));
            }
            (last, prev) = (row.seq, row.entry_hash);
        }
        if !full {
            break;
        }
    }
    if next_point.next().is_some() || known.keys().any(|seq| *seq > last) || mark.as_ref().is_none_or(|m| m.problem.is_some()) && last > 0 {
        fail(Problem::Shortened, Some(last + 1));
    }
    let highest = mark.as_ref().map_or(0, |m| m.checkpoints).max(anchors.number);
    let mut before: Option<&Checkpoint> = None;
    let mut consecutive = true;
    for (i, point) in points.iter().enumerate() {
        consecutive &= match point.number {
            None => before.is_none_or(|b| b.number.is_none()),
            Some(n) => {
                n == i as i64 + 1 && *point.prev_hash.as_ref().unwrap_or(&String::new()) == before.map_or(GENESIS.into(), |b| b.hash())
            }
        };
        before = Some(point);
    }
    let hash = |number: i64| points.get(usize::try_from(number - 1).ok()?).map(Checkpoint::hash);
    if !consecutive || (points.len() as i64) < highest || anchors.hashes.iter().any(|(n, h)| hash(*n).is_none_or(|own| own != *h)) {
        fail(Problem::CheckpointMissing, None);
    }
    // A department's chain without any trace of a checkpoint is one that nobody has signed yet, as after a restore. For the
    // platform's own chain there is no other chain that would remember.
    if department.is_none() && points.is_empty() && started.is_some_and(|at| at < now_ms() - FIRST_CHECKPOINT_MS) {
        fail(Problem::NoCheckpoint, None);
    }
    result.entries = entries;
    Ok(result)
}

/// Verifies one chain and remembers the result for dashboards, health and alerts.
pub async fn verify_and_store(state: &AppState, department: Option<Uuid>) -> Result<Verification> {
    let mut tx = Tx::system(state).await?;
    let result = verify(&mut tx, &state.signing, department).await?;
    let key = format!("chain:{}", chain_id(department));
    let before: Option<Value> = sqlx::query_scalar("SELECT value FROM settings WHERE key = $1").bind(&key).fetch_optional(&mut *tx).await?;
    let value = json!({"valid": result.valid, "problem": result.problem, "entries": result.entries, "broken_at": result.broken_at, "checked_at": ms_to_text(now_ms())});
    sqlx::query("INSERT INTO settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = $2, updated_at = now()")
        .bind(&key)
        .bind(&value)
        .execute(&mut *tx)
        .await?;
    if !result.valid {
        raise::raise(&mut tx, state, &raise::chain_broken(department, &value)).await?;
    }
    // Said once for each finding, not every hour.
    let same = before.is_some_and(|b| b["valid"] == false && b["problem"] == value["problem"] && b["broken_at"] == value["broken_at"]);
    if !result.valid && !same {
        let detail =
            json!({"department_id": department, "problem": result.problem, "broken_at": result.broken_at, "entries": result.entries});
        tx.audit(None, "audit.check_failed", ("audit_log", chain_id(department)), detail);
    }
    tx.commit().await?;
    Ok(result)
}
