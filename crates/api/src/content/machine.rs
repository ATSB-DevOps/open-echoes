//! Compares what the machine first wrote with the text as it is now. A segment may since have been split or
//! joined, so each one remembers which machine words it holds.

use super::ItemKey;
use super::segments::{Word, common, retime, revision_row};
use crate::error::Result;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

/// Words `from` to `to` (not included) of the first text of a segment.
pub type Range = (Uuid, usize, usize);

pub async fn ranges(conn: &mut PgConnection, segment: Uuid) -> Result<Vec<Range>> {
    let (kept, own): (Option<Value>, i32) =
        sqlx::query_as("SELECT machine_ranges, machine_words FROM segments WHERE id = $1").bind(segment).fetch_one(conn).await?;
    Ok(match kept {
        Some(v) => serde_json::from_value(v)?,
        None if own > 0 => vec![(segment, 0, own as usize)],
        None => vec![],
    })
}

async fn words(conn: &mut PgConnection, key: &ItemKey, ranges: &[Range]) -> Result<Vec<Word>> {
    let mut out = vec![];
    for (segment, from, to) in ranges {
        let sealed: Vec<u8> = sqlx::query_scalar("SELECT text_sealed FROM segment_revisions WHERE segment_id = $1 AND revision = 1")
            .bind(segment)
            .fetch_one(&mut *conn)
            .await?;
        let text = key.open("segment_revisions", "text", revision_row(*segment, 1), &Some(sealed))?.unwrap_or_default();
        out.extend(untimed(&text).into_iter().skip(*from).take(to.saturating_sub(*from)));
    }
    Ok(out)
}
pub fn untimed(text: &str) -> Vec<Word> {
    text.split_whitespace().map(|t| Word::plain(t, None, None)).collect()
}

/// Records which machine words a segment holds and how many differ from its text now.
pub async fn settle(conn: &mut PgConnection, key: &ItemKey, segment: Uuid, ranges: &[Range], text: &str) -> Result<()> {
    let changed = retime(&words(&mut *conn, key, ranges).await?, text, None, None).1;
    sqlx::query("UPDATE segments SET machine_ranges = $2, corrected_words = $3 WHERE id = $1")
        .bind(segment)
        .bind(serde_json::to_value(ranges)?)
        .bind(changed)
        .execute(conn)
        .await?;
    Ok(())
}

/// Shares the machine words of a segment between the two parts of its text.
pub async fn divide(conn: &mut PgConnection, key: &ItemKey, ranges: &[Range], left: &str, right: &str) -> Result<(Vec<Range>, Vec<Range>)> {
    let machine = words(conn, key, ranges).await?;
    let now: Vec<&str> = left.split_whitespace().chain(right.split_whitespace()).collect();
    let mut at = boundary(&machine, &now, left.split_whitespace().count());
    let (mut first, mut second) = (vec![], vec![]);
    for (segment, from, to) in ranges {
        let middle = from + at.min(to - from);
        at -= middle - from;
        if middle > *from {
            first.push((*segment, *from, middle));
        }
        if *to > middle {
            second.push((*segment, middle, *to));
        }
    }
    Ok((first, second))
}
/// The machine word at which the second part begins, when the current words are cut before number `cut`.
fn boundary(machine: &[Word], now: &[&str], cut: usize) -> usize {
    let kept = common(machine, now);
    let after = kept[cut.min(kept.len())..].iter().flatten().next().copied();
    let before = kept[..cut.min(kept.len())].iter().flatten().next_back().map(|j| j + 1);
    match (before, after) {
        // Words between the two were replaced; they are shared in the order they stand.
        (before, Some(after)) => after.min(before.unwrap_or(0).max(cut)),
        (Some(before), None) => before.max(cut).min(machine.len()),
        (None, None) => cut.min(machine.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_words_go_with_the_part_that_kept_them() {
        let machine = untimed("a b c d e f");
        assert_eq!(boundary(&machine, &["a", "b", "c", "d", "e", "f"], 2), 2);
        assert_eq!(boundary(&machine, &["a", "x", "d", "e", "f"], 2), 2);
        assert_eq!(boundary(&machine, &["d", "e", "f"], 1), 4);
        assert_eq!(boundary(&machine, &["x", "y"], 1), 1);
        assert_eq!(boundary(&machine, &["a", "b", "c", "new", "words"], 3), 3);
        assert_eq!(boundary(&[], &["x"], 1), 0);
    }
}
