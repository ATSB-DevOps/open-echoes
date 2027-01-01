//! Private, disposable hints. A positive answer always needs the original text.
use super::{ItemKey, segments::revision_row};
use crate::{authz::ItemRow, crypto::place, error::Result, jobs, state::AppState};
use sqlx::PgConnection;
use std::{
    collections::HashSet,
    sync::atomic::{AtomicU64, Ordering},
};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

pub static FAILURES: AtomicU64 = AtomicU64::new(0);
pub static DAMAGED: AtomicU64 = AtomicU64::new(0);

pub fn normalize(s: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s
        .chars()
        .filter(|c| !matches!(c, '\u{ad}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}'))
        .nfkc()
        .flat_map(char::to_lowercase)
    {
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false
        }
        out.push(match c {
            '‘' | '’' | '‚' | '‛' => '\'',
            '“' | '”' | '„' | '‟' => '"',
            '‐'..='―' | '−' => '-',
            _ => c,
        });
    }
    out
}
const MAX: usize = 256 * 1024;
fn pieces(chars: &[char]) -> impl Iterator<Item = u64> + '_ {
    chars.windows(2).chain(chars.windows(3)).map(|p| {
        // Format 1 packs 21 bits per scalar, then mixes with the SplitMix64 finalizer.
        let mut h = p.iter().fold(1u64, |x, c| (x << 21) | u64::from(*c));
        h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
        h ^ (h >> 31)
    })
}
fn probes(h: u64, len: usize) -> impl Iterator<Item = (usize, u8)> {
    (0..7).map(move |i| {
        let bit = ((h as u32 as usize) + i * ((h >> 32) as usize | 1)) % (len * 8);
        (bit / 8, 1 << (bit % 8))
    })
}
fn add(bits: &mut [u8], h: u64) {
    for (i, b) in probes(h, bits.len()) {
        bits[i] |= b
    }
}
#[derive(Default)]
struct Builder {
    unique: HashSet<u64>,
    bits: Vec<u8>,
}
impl Builder {
    fn line(&mut self, s: &str) {
        for h in pieces(&normalize(s).chars().collect::<Vec<_>>()) {
            if self.bits.is_empty() {
                self.unique.insert(h);
                if self.unique.len() >= MAX * 8 / 10 {
                    self.fill()
                }
            } else {
                add(&mut self.bits, h)
            }
        }
    }
    fn fill(&mut self) {
        self.bits.resize((self.unique.len() * 10).div_ceil(2048).max(1) * 256, 0);
        for h in self.unique.drain() {
            add(&mut self.bits, h)
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.bits.is_empty() {
            self.fill()
        }
        self.bits
    }
}

pub type Line = (Uuid, Option<i64>, String);
pub async fn lines(conn: &mut PgConnection, key: &ItemKey, generation: i32) -> Result<Vec<Line>> {
    let rows: Vec<(Uuid, Option<i64>, i32, Vec<u8>)> = sqlx::query_as(
        "SELECT s.id, s.start_ms, s.revision, r.text_sealed FROM segments s
         JOIN segment_revisions r ON r.segment_id = s.id AND r.revision = s.revision
         WHERE s.item_id = $1 AND s.generation = $2 AND s.merged_into IS NULL ORDER BY s.idx, s.id",
    )
    .bind(key.item)
    .bind(generation)
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(id, start, r, data)| {
            Ok((id, start, key.key.open_str(place("segment_revisions", "text", &revision_row(id, r), Some(key.item)), &data)?))
        })
        .collect()
}
fn label(g: i32, v: i32) -> String {
    format!("1:{g}:{v}")
}
pub fn open(key: &ItemKey, g: i32, v: i32, data: &[u8]) -> Option<Vec<u8>> {
    let bits = key
        .key
        .open(place("search_summaries", "filter", &label(g, v), Some(key.item)), data)
        .ok()
        .filter(|b| !b.is_empty() && b.len() <= MAX && b.len() % 256 == 0);
    if bits.is_none() {
        DAMAGED.fetch_add(1, Ordering::Relaxed);
    }
    bits
}
/// Called while holding the item, after the version has advanced. Only a one-version
/// transcript edit can reuse the bits. A title change or new pass starts over.
pub async fn refresh(conn: &mut PgConnection, key: &ItemKey, changes: Option<&[&str]>) -> Result<()> {
    let (dept, g, v, title): (Uuid, i32, i32, Vec<u8>) =
        sqlx::query_as("SELECT department_id,generation,transcript_version,title_sealed FROM items WHERE id=$1")
            .bind(key.item)
            .fetch_one(&mut *conn)
            .await?;
    let mut updated = None;
    if let Some(changes) = changes {
        let old: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT filter_sealed FROM search_summaries WHERE item_id=$1 AND format=1 AND generation=$2 AND transcript_version=$3",
        )
        .bind(key.item)
        .bind(g)
        .bind(v - 1)
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(mut bits) = old.and_then(|b| open(key, g, v - 1, &b)) {
            for s in changes {
                for h in pieces(&normalize(s).chars().collect::<Vec<_>>()) {
                    add(&mut bits, h)
                }
            }
            if bits.iter().map(|b| b.count_ones() as usize).sum::<usize>() <= bits.len() * 4 {
                updated = Some(bits)
            }
        }
    }
    let bits = if let Some(b) = updated {
        b
    } else {
        let mut build = Builder::default();
        build.line(&key.key.open_str(place("items", "title", &key.item.to_string(), Some(key.item)), &title)?);
        for (_, _, s) in lines(conn, key, g).await? {
            build.line(&s)
        }
        build.finish()
    };
    let sealed = key.key.seal(place("search_summaries", "filter", &label(g, v), Some(key.item)), &bits)?;
    sqlx::query(
        "INSERT INTO search_summaries(item_id, department_id, format, generation, transcript_version, filter_sealed)
         VALUES ($1,$2,1,$3,$4,$5) ON CONFLICT(item_id) DO UPDATE SET format=1, generation=$3, transcript_version=$4, filter_sealed=$5",
    )
    .bind(key.item)
    .bind(dept)
    .bind(g)
    .bind(v)
    .bind(sealed)
    .execute(conn)
    .await?;
    Ok(())
}
pub const CURRENT: &str = "s.item_id=i.id AND s.format=1 AND s.generation=i.generation AND s.transcript_version=i.transcript_version";
pub async fn missing(conn: &mut PgConnection) -> Result<i64> {
    let sql =
        format!("SELECT count(*) FROM items i LEFT JOIN search_summaries s ON {CURRENT} WHERE i.status<>'disposed' AND s.item_id IS NULL");
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_one(conn).await?)
}

/// Successful rows are the durable progress marker. Walk past failures for
/// this round, then retry them after the other items have had a turn.
pub async fn backfill(state: &AppState, after: &mut Uuid) -> Result<()> {
    let mut tx = jobs::worker_tx(state).await?;
    let sql = format!(
        "SELECT i.id FROM items i LEFT JOIN search_summaries s ON {CURRENT} WHERE i.status<>'disposed' AND s.item_id IS NULL AND i.id>$1 AND NOT EXISTS(SELECT FROM jobs WHERE status IN ('queued','running')) ORDER BY i.id LIMIT 8"
    );
    let ids: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(*after).fetch_all(&mut *tx).await?;
    drop(tx);
    if ids.is_empty() {
        *after = Uuid::nil()
    }
    for id in ids {
        *after = id;
        if rebuild(state, id).await.is_err() {
            FAILURES.fetch_add(1, Ordering::Relaxed);
        }
    }
    Ok(())
}
async fn rebuild(state: &AppState, id: Uuid) -> Result<()> {
    let mut tx = jobs::worker_tx(state).await?;
    if let Some(row) = sqlx::query_as::<_, ItemRow>("SELECT * FROM items WHERE id=$1 AND status<>'disposed' FOR UPDATE SKIP LOCKED")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    {
        let key = ItemKey::load(&mut tx, state, &row).await?;
        refresh(&mut tx, &key, None).await?;
        tx.commit().await?;
    }
    Ok(())
}

pub struct Term {
    text: String,
    chars: Vec<char>,
    hashes: Vec<u64>,
    edits: usize,
}

fn letter(c: char) -> bool {
    c.is_alphabetic() || matches!(c,'\u{b82}'..='\u{bcd}'|'\u{300}'..='\u{36f}')
}
fn han(c: char) -> bool {
    matches!(c,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}')
}

pub fn terms(s: &str) -> Vec<Term> {
    let mut terms = vec![];
    for (i, part) in s.split('"').enumerate() {
        let quoted = i % 2 == 1;
        for text in part.split(|c| !quoted && c == ' ').map(str::trim).filter(|s| !s.is_empty()) {
            let chars: Vec<_> = text.chars().collect();
            let edits = if quoted || chars.iter().any(|&c| !letter(c) || han(c)) { 0 } else { (chars.len() / 4).min(2) };
            terms.push(Term { text: text.to_owned(), hashes: pieces(&chars).collect(), chars, edits });
        }
    }
    terms
}

impl Term {
    pub fn possible(&self, bits: &[u8], near: bool) -> bool {
        // One edit can spoil two adjacent pairs and three triples at most.
        let edits = if near { self.edits } else { 0 };
        let mut missed = [0, 0];
        for (i, &h) in self.hashes.iter().enumerate() {
            if !probes(h, bits.len()).all(|(at, b)| bits[at] & b != 0) {
                let group = usize::from(i >= self.chars.len() - 1);
                missed[group] += 1;
                if missed[group] > edits * (group + 2) {
                    return false;
                }
            }
        }
        true
    }
    pub fn exact(&self) -> &str {
        &self.text
    }
    pub fn similar<'a>(&self, line: &'a str) -> Option<&'a str> {
        if self.edits == 0 {
            return None;
        }
        line.split(|c| !letter(c) || han(c)).find(|word| self.close(word))
    }
    fn close(&self, word: &str) -> bool {
        let n = self.chars.len();
        if word.chars().count().abs_diff(n) > self.edits {
            return false;
        }
        let mut row: Vec<usize> = (0..=n).collect();
        for c in word.chars() {
            let mut corner = row[0];
            row[0] += 1;
            for (i, &other) in self.chars.iter().enumerate() {
                let next = (corner + usize::from(c != other)).min(1 + row[i].min(row[i + 1]));
                corner = row[i + 1];
                row[i + 1] = next;
            }
            if row.iter().all(|&x| x > self.edits) {
                return false;
            }
        }
        row[n] <= self.edits
    }
}

#[cfg(test)]
pub fn test_filter(text: &str) -> Vec<u8> {
    let mut build = Builder::default();
    build.line(text);
    build.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits() {
        for (q, s) in [("xagi", "pagi"), ("xbcdxfgh", "abcdefgh"), ("xamsung", "samsung"), ("pagi", "pag")] {
            let mut b = Builder::default();
            b.line(s);
            let t = &terms(q)[0];
            assert!(t.possible(&b.finish(), true));
            assert_eq!(t.similar(s), Some(s));
        }
        assert!(terms("中国人民")[0].similar("中国公民").is_none());
        assert_eq!(normalize(" Ａ\u{ad}b\u{200b}c\t — “Yes” "), "abc - \"yes\"");
    }
}
