//! Segments and their revisions. Revision 1 is the machine's text and never changes.

use super::{ItemKey, readings};
use crate::crypto::{canonical, sha256_hex};
use crate::error::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Word {
    pub t: String,
    pub s: Option<i64>,
    pub e: Option<i64>,
    /// The second model heard something else here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub d: bool,
    /// What another source has here; empty when it has nothing. Stands on the first word of the run it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_from: Option<String>,
    /// The reading on an earlier word covers this one too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alt_span: bool,
}
impl Word {
    pub fn plain(t: &str, s: Option<i64>, e: Option<i64>) -> Self {
        Self { t: t.to_owned(), s, e, d: false, alt: None, alt_from: None, alt_span: false }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Seg {
    pub id: Uuid,
    pub idx: i32,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub speaker: Option<String>,
    pub language: Option<String>,
    pub text: String,
    pub words: Vec<Word>,
    pub locator: Option<String>,
    pub revision: i32,
    pub edited: bool,
    pub flags: Vec<String>,
}

impl Seg {
    pub fn open_marks(&self) -> i64 {
        self.words.iter().filter(|w| w.d).count() as i64
    }
}

#[derive(FromRow)]
struct SegRow {
    id: Uuid,
    idx: i32,
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    speaker: Option<String>,
    language: Option<String>,
    locator: Option<String>,
    revision: i32,
    edited: bool,
    flags: Vec<String>,
    text_sealed: Vec<u8>,
    words_sealed: Vec<u8>,
}
const COLUMNS: &str =
    "s.id, s.idx, s.start_ms, s.end_ms, s.speaker, s.language, s.locator, s.revision, s.edited, s.flags, r.text_sealed, r.words_sealed
    FROM segments s JOIN segment_revisions r ON r.segment_id = s.id AND r.revision = s.revision";

pub fn revision_row(id: Uuid, revision: i32) -> String {
    format!("{id}:{revision}")
}
fn open(key: &ItemKey, r: SegRow) -> Result<Seg> {
    let row = revision_row(r.id, r.revision);
    Ok(Seg {
        text: key.open("segment_revisions", "text", &row, &Some(r.text_sealed))?.unwrap_or_default(),
        words: key.open_json("segment_revisions", "words", &row, &r.words_sealed)?,
        id: r.id,
        idx: r.idx,
        start_ms: r.start_ms,
        end_ms: r.end_ms,
        speaker: r.speaker,
        language: r.language,
        locator: r.locator,
        revision: r.revision,
        edited: r.edited,
        flags: r.flags,
    })
}

/// The current segments of one generation, in order.
pub async fn load(conn: &mut PgConnection, key: &ItemKey, generation: i32) -> Result<Vec<Seg>> {
    let sql = format!("SELECT {COLUMNS} WHERE s.item_id = $1 AND s.generation = $2 AND s.merged_into IS NULL ORDER BY s.idx, s.id");
    let rows: Vec<SegRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(key.item).bind(generation).fetch_all(conn).await?;
    rows.into_iter().map(|r| open(key, r)).collect()
}

/// The present parts as they are printed beside what was made from them: the current ones, and those of \`cited\` that were
/// joined to another afterwards.
pub async fn beside(conn: &mut PgConnection, key: &ItemKey, generation: i32, cited: &[Uuid]) -> Result<Vec<Seg>> {
    let sql = format!(
        "SELECT {COLUMNS} WHERE s.item_id = $1 AND s.generation = $2 AND (s.merged_into IS NULL OR s.id = ANY($3)) ORDER BY s.idx, s.id"
    );
    let rows: Vec<SegRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(key.item).bind(generation).bind(cited).fetch_all(conn).await?;
    rows.into_iter().map(|r| open(key, r)).collect()
}

/// Segments as the page reads them, each with the person who made its present revision, if one did. The history of a
/// segment says no less to the same readers.
pub async fn with_editors(conn: &mut PgConnection, list: &[Seg]) -> Result<Vec<Value>> {
    let ids: Vec<Uuid> = list.iter().map(|s| s.id).collect();
    let rows: Vec<(Uuid, Option<Uuid>, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT s.id, r.author_id, r.created_at FROM segments s JOIN segment_revisions r ON r.segment_id = s.id AND r.revision = s.revision
         WHERE s.id = ANY($1) AND r.author_id IS NOT NULL",
    )
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?;
    let people = crate::util::People::load(conn, rows.iter().map(|r| r.1)).await?;
    let last: std::collections::HashMap<Uuid, Value> =
        rows.into_iter().map(|(id, by, at)| (id, json!({"by": people.get(by), "at": crate::util::text(at)}))).collect();
    list.iter()
        .map(|s| {
            let mut v = serde_json::to_value(s)?;
            v["last_edit"] = last.get(&s.id).cloned().unwrap_or(Value::Null);
            Ok(v)
        })
        .collect()
}
pub async fn with_editor(conn: &mut PgConnection, seg: &Seg) -> Result<Value> {
    Ok(with_editors(conn, std::slice::from_ref(seg)).await?.pop().unwrap_or(Value::Null))
}

pub async fn one(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Seg> {
    let sql = format!("SELECT {COLUMNS} WHERE s.item_id = $1 AND s.id = $2 AND s.merged_into IS NULL");
    let row: Option<SegRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(key.item).bind(id).fetch_optional(conn).await?;
    open(key, row.ok_or_else(AppError::not_found)?)
}

/// How a revision came about.
#[derive(Default)]
pub struct Origin<'a> {
    pub action: &'static str,
    pub author: Option<Uuid>,
    pub reason: Option<&'a str>,
    pub model_call: Option<Uuid>,
    pub second_model_call: Option<Uuid>,
    pub words_changed: i32,
}

/// Stores `seg` as its revision number says and makes it current.
pub async fn write_revision(conn: &mut PgConnection, key: &ItemKey, department: Uuid, seg: &Seg, origin: &Origin<'_>) -> Result<()> {
    let row = revision_row(seg.id, seg.revision);
    let reason = origin.reason.map(|r| key.seal("segment_revisions", "reason", &row, r)).transpose()?;
    sqlx::query(
        "INSERT INTO segment_revisions (segment_id, revision, department_id, item_id, text_sealed, words_sealed, speaker, source, action,
           author_id, reason_sealed, model_call_id, second_model_call_id, words_changed)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(seg.id)
    .bind(seg.revision)
    .bind(department)
    .bind(key.item)
    .bind(key.seal("segment_revisions", "text", &row, &seg.text)?)
    .bind(key.seal_json("segment_revisions", "words", &row, &seg.words)?)
    .bind(&seg.speaker)
    .bind(if origin.author.is_some() { "human" } else { "machine" })
    .bind(origin.action)
    .bind(origin.author)
    .bind(reason)
    .bind(origin.model_call)
    .bind(origin.second_model_call)
    .bind(origin.words_changed)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE segments SET revision = $2, speaker = $3, edited = $4, flags = $5, start_ms = $6, end_ms = $7, word_count = $8, disputed_words = $9
         WHERE id = $1",
    )
    .bind(seg.id)
    .bind(seg.revision)
    .bind(&seg.speaker)
    .bind(seg.edited)
    .bind(&seg.flags)
    .bind(seg.start_ms)
    .bind(seg.end_ms)
    .bind(seg.text.split_whitespace().count() as i32)
    .bind(seg.words.iter().filter(|w| w.d).count() as i32)
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn insert(
    conn: &mut PgConnection,
    key: &ItemKey,
    department: Uuid,
    generation: i32,
    seg: &Seg,
    derived_from: Option<Uuid>,
    origin: &Origin<'_>,
) -> Result<()> {
    let machine = origin.author.is_none();
    sqlx::query(
        "INSERT INTO segments (id, department_id, item_id, generation, idx, start_ms, end_ms, speaker, language, locator, derived_from, machine_words, machine_disputed)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
    )
    .bind(seg.id)
    .bind(department)
    .bind(key.item)
    .bind(generation)
    .bind(seg.idx)
    .bind(seg.start_ms)
    .bind(seg.end_ms)
    .bind(&seg.speaker)
    .bind(&seg.language)
    .bind(&seg.locator)
    .bind(derived_from)
    .bind(if machine { seg.text.split_whitespace().count() as i32 } else { 0 })
    .bind(if machine { seg.words.iter().filter(|w| w.d).count() as i32 } else { 0 })
    .execute(&mut *conn)
    .await?;
    write_revision(conn, key, department, seg, origin).await
}

fn normal(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Fits the words of an edited text to the old word times. Words that survived keep their time and
/// their mark; new words share the gap they fall in. Returns the words and how many changed.
pub fn retime(old: &[Word], text: &str, start: Option<i64>, end: Option<i64>) -> (Vec<Word>, i32) {
    let new: Vec<&str> = text.split_whitespace().collect();
    let kept = common(old, &new);
    let mut words: Vec<Word> = Vec::with_capacity(new.len());
    let mut last_end = start;
    let mut i = 0;
    while i < new.len() {
        if let Some(j) = kept[i] {
            words.push(Word { t: new[i].to_owned(), ..old[j].clone() });
            last_end = old[j].e.or(last_end);
            i += 1;
            continue;
        }
        let run = (i..new.len()).take_while(|k| kept[*k].is_none()).count();
        let next = kept.get(i + run).copied().flatten().and_then(|j| old[j].s).or(end);
        for k in 0..run {
            let (s, e) = match (last_end, next) {
                (Some(a), Some(b)) => {
                    let gap = (b - a).max(0);
                    (Some(a + gap * k as i64 / run as i64), Some(a + gap * (k as i64 + 1) / run as i64))
                }
                _ => (None, None),
            };
            words.push(Word::plain(new[i + k], s, e));
        }
        i += run;
    }
    readings::carry(old, &kept, &mut words);
    // An exact match on case and punctuation too is needed for a word to count as unchanged.
    let same = kept.iter().enumerate().filter(|(i, j)| j.is_some_and(|j| old[j].t == new[*i])).count();
    let changed = (new.len().max(old.len()) - same) as i32;
    (words, changed)
}

/// For each new word, the old word it matches in a longest common subsequence.
pub fn common(old: &[Word], new: &[&str]) -> Vec<Option<usize>> {
    let a: Vec<String> = old.iter().map(|w| normal(&w.t)).collect();
    let b: Vec<String> = new.iter().map(|w| normal(w)).collect();
    let mut kept = vec![None; b.len()];
    // Beyond this only the shared start is kept, which bounds the work of one edit.
    if a.len() * b.len() > 4_000_000 {
        for (i, _) in b.iter().enumerate().take_while(|(i, w)| a.get(*i) == Some(w)) {
            kept[i] = Some(i);
        }
        return kept;
    }
    let width = b.len() + 1;
    let mut table = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i * width + j] =
                if a[i] == b[j] { table[(i + 1) * width + j + 1] + 1 } else { table[(i + 1) * width + j].max(table[i * width + j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            kept[j] = Some(i);
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    kept
}

/// The words of a segment in two parts, and the time between them.
pub struct Cut {
    pub left: Vec<Word>,
    pub right: Vec<Word>,
    pub at: i64,
}
/// `inside` says that the cut goes through a word; `left` ends and `right` begins with a piece of it.
pub fn divide(seg: &Seg, left: &str, right: &str, inside: bool, at_ms: Option<i64>) -> Cut {
    let (a, b) = (seg.start_ms.unwrap_or(0), seg.end_ms.unwrap_or(0));
    // Stored times can run backwards in items from before they were checked.
    let (from, to) = (a.min(b), a.max(b));
    let count = left.split_whitespace().count();
    let total = count + right.split_whitespace().count() - inside as usize;
    let mut words = seg.words.clone();
    // Words and text agree unless the engine joined or split some; then the time decides.
    let agree = words.len() == total;
    let cut = match at_ms {
        Some(t) if !agree => words.iter().take_while(|w| w.s < Some(t)).count(),
        _ => count.min(words.len()),
    };
    readings::cut(&mut words, cut, agree && inside);
    let mut second = words.split_off(cut);
    if agree
        && inside
        && let Some(w) = words.pop()
    {
        let (x, y) = (left.split_whitespace().next_back().unwrap_or(""), right.split_whitespace().next().unwrap_or(""));
        let (n, all) = (x.chars().count() as i64, (x.chars().count() + y.chars().count()).max(1) as i64);
        let middle = w.s.zip(w.e).map(|(s, e)| at_ms.unwrap_or(s + (e - s) * n / all).clamp(s.min(e), s.max(e)));
        words.push(Word { t: x.into(), e: middle, ..w.clone() });
        second.insert(0, Word { t: y.into(), s: middle, ..w });
    }
    let guess = second.first().and_then(|w| w.s).unwrap_or(from + (to - from) * count as i64 / total.max(1) as i64);
    let at = at_ms.unwrap_or(guess).clamp(from, to);
    if !agree && !seg.words.is_empty() {
        words = retime(&words, left, Some(from), Some(at)).0;
        second = retime(&second, right, Some(at), Some(to)).0;
    }
    Cut { left: words, right: second, at }
}

/// Keeps the disagreement flag only while a word is still disputed.
pub fn settle_flags(seg: &mut Seg) {
    if !seg.words.iter().any(|w| w.d) {
        seg.flags.retain(|f| f != "disagreement");
    }
}

/// Source and revisions of one segment.
pub async fn revisions(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Vec<Value>> {
    Ok(revisions_of(conn, key, &[id]).await?.remove(&id).unwrap_or_default())
}
/// The SHA-256 of the words of the present revision, with their times and all that is said about them.
pub async fn words_of(conn: &mut PgConnection, key: &ItemKey, ids: &[Uuid]) -> Result<HashMap<Uuid, String>> {
    let rows: Vec<(Uuid, i32, Vec<u8>)> = sqlx::query_as(
        "SELECT s.id, s.revision, r.words_sealed FROM segments s JOIN segment_revisions r ON r.segment_id = s.id AND r.revision = s.revision WHERE s.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(id, revision, sealed)| {
            let words: Value = key.open_json("segment_revisions", "words", revision_row(id, revision), &sealed)?;
            Ok((id, sha256_hex(canonical(&words).as_bytes())))
        })
        .collect()
}
/// Source and revisions of many segments.
pub async fn revisions_of(conn: &mut PgConnection, key: &ItemKey, ids: &[Uuid]) -> Result<HashMap<Uuid, Vec<Value>>> {
    #[derive(FromRow)]
    struct Row {
        segment_id: Uuid,
        revision: i32,
        text_sealed: Vec<u8>,
        words_sealed: Vec<u8>,
        speaker: Option<String>,
        source: String,
        action: String,
        author_id: Option<Uuid>,
        reason_sealed: Option<Vec<u8>>,
        model_call_id: Option<Uuid>,
        second_model_call_id: Option<Uuid>,
        created_at: time::OffsetDateTime,
    }
    let rows: Vec<Row> = sqlx::query_as("SELECT * FROM segment_revisions WHERE segment_id = ANY($1) ORDER BY segment_id, revision")
        .bind(ids)
        .fetch_all(&mut *conn)
        .await?;
    let people = crate::util::People::load(&mut *conn, rows.iter().map(|r| r.author_id)).await?;
    let calls: Vec<Uuid> = rows.iter().flat_map(|r| [r.model_call_id, r.second_model_call_id]).flatten().collect();
    let calls = super::model_calls(conn, &calls).await?;
    let call = |id: Option<Uuid>| id.and_then(|i| calls.get(&i).cloned()).unwrap_or(Value::Null);
    let mut out: HashMap<Uuid, Vec<Value>> = HashMap::new();
    for r in rows {
        let row = revision_row(r.segment_id, r.revision);
        let shown = json!({
                "rev": r.revision, "text": key.open("segment_revisions", "text", &row, &Some(r.text_sealed))?, "speaker": r.speaker,
                "source": r.source, "action": r.action, "author": people.get(r.author_id), "at": crate::util::text(r.created_at),
                "reason": key.open("segment_revisions", "reason", &row, &r.reason_sealed)?,
                "other_readings": readings::list(&key.open_json::<Vec<Word>>("segment_revisions", "words", &row, &r.words_sealed)?),
                "model_call": call(r.model_call_id), "second_model_call": call(r.second_model_call_id),
        });
        out.entry(r.segment_id).or_default().push(shown);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[(&str, i64, i64)]) -> Vec<Word> {
        list.iter().map(|(t, s, e)| Word { d: *t == "Ali", ..Word::plain(t, Some(*s), Some(*e)) }).collect()
    }

    #[test]
    fn a_cut_keeps_words_and_text_in_step() {
        let seg = |list: &[(&str, i64, i64)], start, end| Seg {
            id: Uuid::nil(),
            idx: 0,
            start_ms: Some(start),
            end_ms: Some(end),
            speaker: None,
            language: None,
            text: String::new(),
            words: words(list),
            locator: None,
            revision: 1,
            edited: false,
            flags: vec![],
        };
        let texts = |w: &[Word]| w.iter().map(|w| w.t.clone()).collect::<Vec<_>>().join(" ");
        let s = seg(&[("Saya", 0, 100), ("Alibaba", 100, 800), ("dari", 800, 900)], 0, 900);
        let c = divide(&s, "Saya Ali", "baba dari", true, None);
        assert_eq!((texts(&c.left), texts(&c.right), c.at), ("Saya Ali".into(), "baba dari".into(), 400));
        assert_eq!((c.left[1].e, c.right[0].s, c.right[0].e), (Some(400), Some(400), Some(800)));
        let c = divide(&s, "Saya", "Alibaba dari", false, None);
        assert_eq!((texts(&c.left), c.right.len(), c.at), ("Saya".into(), 2, 100));
        // The engine joined two words, so the counts differ.
        let s = seg(&[("Sayadari", 0, 500), ("KL", 500, 900)], 0, 900);
        let c = divide(&s, "Saya dari", "KL", false, Some(500));
        assert_eq!((texts(&c.left), texts(&c.right), c.at), ("Saya dari".into(), "KL".into(), 500));
        // Times that run backwards are put up with.
        let c = divide(&seg(&[], 900, 100), "satu", "dua", false, None);
        assert_eq!(c.at, 500);
        assert!(c.left.is_empty());
    }

    #[test]
    fn surviving_words_keep_their_time() {
        let old = words(&[("Saya", 0, 100), ("Ali", 100, 200), ("dari", 500, 600), ("KL", 600, 700)]);
        let (new, changed) = retime(&old, "Saya Encik Alias dari KL.", Some(0), Some(700));
        assert_eq!(new[0], old[0]);
        assert_eq!((new[1].s, new[1].e), (Some(100), Some(300)));
        assert_eq!((new[2].s, new[2].e), (Some(300), Some(500)));
        assert_eq!((new[3].s, new[4].s), (Some(500), Some(600)));
        assert!(new.iter().all(|w| !w.d));
        assert_eq!(changed, 3);
        let (same, none) = retime(&old, "Saya Ali dari KL", Some(0), Some(700));
        assert_eq!((same, none), (old.clone(), 0));
        assert!(retime(&old, "", Some(0), Some(700)).0.is_empty());
        let (untimed, _) = retime(&[], "satu dua", None, None);
        assert_eq!(untimed[1].s, None);
    }
}
