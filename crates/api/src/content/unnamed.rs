//! Parts of a statement that rest on words of which nobody knows who said them. They must not pass for an answer of the
//! person who signs until somebody has named the speaker, or has confirmed or rewritten the part. See CONTRACT section 28.

use super::statements::{Block, Content, StatementRow};
use crate::authz::ItemRow;
use crate::crypto::{canonical, sha256_hex};
use crate::error::{AppError, Result};
use crate::util::{now, text};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use std::collections::{HashMap, HashSet};
use time::OffsetDateTime;
use uuid::Uuid;

/// Kept with the block, so that it is part of the text that is hashed and signed. Never taken from a client.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Confirmed {
    pub by: Uuid,
    pub at: String,
    /// "confirmed", "rewritten" or "readback"
    pub how: String,
    /// What was confirmed: the words of the block and the places without a speaker as they stood.
    pub sha256: String,
}

#[derive(FromRow, Clone)]
struct Place {
    id: Uuid,
    generation: i32,
    revision: i32,
    speaker: Option<String>,
    merged_into: Option<Uuid>,
    derived_from: Option<Uuid>,
    created_at: OffsetDateTime,
}

/// For every segment that a block may cite, the places without a speaker that its words are in now.
pub struct Unnamed {
    behind: HashMap<Uuid, Vec<(Uuid, i32)>>,
    /// What was locked stays confirmed, whatever happens to the transcript later.
    locked: bool,
}

impl Unnamed {
    pub async fn load(conn: &mut PgConnection, item: &ItemRow, s: &StatementRow) -> Result<Self> {
        let locked = s.status == "locked";
        if !matches!(item.kind.as_str(), "audio" | "video") {
            return Ok(Self { behind: HashMap::new(), locked });
        }
        let places: Vec<Place> = sqlx::query_as(
            "SELECT id, generation, revision, speaker, merged_into, derived_from, created_at FROM segments WHERE item_id = $1",
        )
        .bind(item.id)
        .fetch_all(conn)
        .await?;
        Ok(Self { behind: trace(&places, s.created_at), locked })
    }

    fn of(&self, b: &Block) -> Vec<(Uuid, i32)> {
        let mut all: Vec<(Uuid, i32)> = b.segment_ids.iter().filter_map(|id| self.behind.get(id)).flatten().copied().collect();
        all.sort();
        all.dedup();
        all
    }
    /// The places without a speaker that a block rests on.
    pub fn segments(&self, b: &Block) -> Vec<Uuid> {
        self.of(b).into_iter().map(|(id, _)| id).collect()
    }
    /// Whether the block still has to be confirmed.
    pub fn open(&self, b: &Block) -> bool {
        let places = self.of(b);
        !places.is_empty()
            && match &b.speaker_confirmed {
                None => true,
                Some(c) => !self.locked && c.sha256 != fingerprint(b, &places),
            }
    }
    pub fn open_blocks(&self, blocks: &[Block]) -> Vec<String> {
        blocks.iter().filter(|b| self.open(b)).map(|b| b.id.clone()).collect()
    }
    /// A person stands for the block as it is now.
    pub fn confirm(&self, b: &mut Block, by: Uuid, how: &str) {
        let places = self.of(b);
        b.speaker_confirmed =
            (!places.is_empty()).then(|| Confirmed { by, at: text(now()), how: how.into(), sha256: fingerprint(b, &places) });
    }

    /// The places without a speaker that any of these blocks rests on.
    pub fn places<'a>(&self, blocks: impl IntoIterator<Item = &'a Block>) -> HashSet<Uuid> {
        blocks.into_iter().flat_map(|b| self.segments(b)).collect()
    }

    /// Settles the marks after a person saved the blocks. Words of an unknown speaker keep their mark wherever they went in
    /// the same save. A mark that went without them is told.
    pub fn saved(&self, save: &Save, new: &mut [Block]) -> Settled {
        let Save { old, drafted, earlier, spoken, by, version } = *save;
        let ids: HashSet<String> = new.iter().map(|b| b.id.clone()).collect();
        // Words that already stood in an answer were not written now: taking a change back or moving an answer to another
        // block confirms nothing.
        let known: HashSet<Vec<String>> = old.iter().chain(drafted).map(said).collect();
        let mut rewritten = vec![];
        for b in new.iter_mut() {
            b.speaker_confirmed = None;
            let same = old.iter().find(|p| p.id == b.id);
            let gone = || old.iter().filter(|p| !ids.contains(&p.id) && said(p) == said(b));
            let before: Vec<&Block> = if same.is_some() { same.into_iter().collect() } else { gone().collect() };
            if same.is_some_and(|p| said(b) != said(p)) && !known.contains(&said(b)) {
                self.confirm(b, by, "rewritten");
                let places = self.segments(b);
                if !places.is_empty() {
                    rewritten.push((b.id.clone(), places));
                }
                continue;
            }
            // The words stay, so they still rest on the same place: leaving out the link does not name the speaker.
            for id in before.iter().flat_map(|p| &p.segment_ids) {
                if self.behind.contains_key(id) && !b.segment_ids.contains(id) {
                    b.segment_ids.push(*id);
                }
            }
            b.speaker_confirmed = before.first().and_then(|p| p.speaker_confirmed.clone());
        }

        // What was written in this save, block by block.
        let written: Vec<HashMap<String, usize>> = new
            .iter()
            .map(|b| {
                let mut words = tally(said(b));
                for w in old.iter().find(|p| p.id == b.id).map(said).unwrap_or_default() {
                    if let Some(n) = words.get_mut(&w) {
                        *n = n.saturating_sub(1);
                    }
                }
                words
            })
            .collect();
        let holds = |hay: &HashMap<String, usize>, from: &Block, place: &Uuid| {
            contains(hay, &said(from)) || spoken.get(place).is_some_and(|t| contains(hay, &words(t)))
        };
        // The mark goes back to where the words are, and what a person said about the block no longer counts.
        let mark = |b: &mut Block, place: Uuid| {
            b.segment_ids.push(place);
            b.speaker_confirmed = None;
        };
        let (mut removed, mut carried) = (vec![], HashSet::new());
        for p in old {
            let mut lost = self.segments(p);
            let left = new.iter().position(|b| b.id == p.id);
            if let Some(at) = left {
                let (all, here) = (tally(said(&new[at])), self.segments(&new[at]));
                lost.retain(|place| !here.contains(place));
                lost.retain(|place| {
                    let still = holds(&all, p, place);
                    if still {
                        mark(&mut new[at], *place);
                        carried.insert(p.id.clone());
                    }
                    !still
                });
            }
            if lost.is_empty() {
                continue;
            }
            let mut moved_to = vec![];
            for (at, b) in new.iter_mut().enumerate() {
                for place in &lost {
                    let rests = self.segments(b).contains(place);
                    if !rests && holds(&written[at], p, place) {
                        mark(b, *place);
                        carried.insert(b.id.clone());
                    } else if !rests || old.iter().any(|o| o.id == b.id) && !carried.contains(&b.id) {
                        continue;
                    }
                    if !moved_to.contains(&b.id) {
                        moved_to.push(b.id.clone());
                    }
                }
            }
            removed.push(MarkRemoved {
                block_id: p.id.clone(),
                segment_ids: lost,
                by,
                at: text(now()),
                version,
                how: if left.is_some() { "link_removed" } else { "block_removed" }.into(),
                moved_to,
                confirmed: !self.open(p),
            });
        }
        // Words that went in an earlier save and are back.
        for p in earlier {
            for place in self.segments(p) {
                for (at, b) in new.iter_mut().enumerate() {
                    if !self.segments(b).contains(&place) && holds(&written[at], p, &place) {
                        mark(b, place);
                        carried.insert(b.id.clone());
                    }
                }
            }
        }
        rewritten.retain(|(id, _)| !carried.contains(id));
        Settled { rewritten, removed }
    }
}

/// What [`Unnamed::saved`] compares the blocks of a save with.
#[derive(Clone, Copy)]
pub struct Save<'a> {
    /// The version before.
    pub old: &'a [Block],
    /// What the machine wrote.
    pub drafted: &'a [Block],
    /// Blocks that lost their mark in earlier saves, as they were until then.
    pub earlier: &'a [Block],
    /// The words of the places without a speaker, as the transcript has them now.
    pub spoken: &'a HashMap<Uuid, String>,
    pub by: Uuid,
    /// The version that this save makes.
    pub version: i32,
}
pub struct Settled {
    /// The blocks that were rewritten, with the places they rest on.
    pub rewritten: Vec<(String, Vec<Uuid>)>,
    pub removed: Vec<MarkRemoved>,
}

/// A mark that went without anybody naming the speaker or standing for the words. It stays with the statement.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MarkRemoved {
    pub block_id: String,
    /// The places without a speaker that the block rested on until then.
    pub segment_ids: Vec<Uuid>,
    pub by: Uuid,
    pub at: String,
    /// The version in which it was gone.
    pub version: i32,
    /// "block_removed" or "link_removed"
    pub how: String,
    /// The blocks that rest on the same places now, because the words or the link went there.
    pub moved_to: Vec<String>,
    /// Whether somebody had stood for the block before.
    pub confirmed: bool,
}

/// Refuses while a block is not confirmed. Everything on the way to a signature or a lock goes through here.
pub async fn require_confirmed(conn: &mut PgConnection, item: &ItemRow, s: &StatementRow, content: &Content) -> Result<()> {
    let blocks = Unnamed::load(conn, item, s).await?.open_blocks(&content.blocks);
    if blocks.is_empty() {
        return Ok(());
    }
    let mut e = AppError::conflict(
        "speaker_unconfirmed",
        "Nobody knows who said the words behind a part of this statement. Name the speaker in the transcript, or confirm or rewrite the part.",
    );
    e.blocks = Some(blocks.into());
    Err(e)
}

/// Follows every place without a speaker back to the segments its words were in: through joins, and through splits made
/// after the statement was started. An earlier split was already there when the block was linked.
fn trace(places: &[Place], since: OffsetDateTime) -> HashMap<Uuid, Vec<(Uuid, i32)>> {
    let named: HashSet<i32> = places.iter().filter(|p| p.merged_into.is_none() && p.speaker.is_some()).map(|p| p.generation).collect();
    let by_id: HashMap<Uuid, &Place> = places.iter().map(|p| (p.id, p)).collect();
    let mut joined: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for p in places {
        if let Some(into) = p.merged_into {
            joined.entry(into).or_default().push(p.id);
        }
    }
    let mut behind: HashMap<Uuid, Vec<(Uuid, i32)>> = HashMap::new();
    for p in places.iter().filter(|p| p.merged_into.is_none() && p.speaker.is_none() && named.contains(&p.generation)) {
        let (mut seen, mut next) = (HashSet::new(), vec![p.id]);
        while let Some(id) = next.pop() {
            if !seen.insert(id) {
                continue;
            }
            behind.entry(id).or_default().push((p.id, p.revision));
            next.extend(joined.get(&id).into_iter().flatten());
            next.extend(by_id.get(&id).filter(|x| x.created_at > since).and_then(|x| x.derived_from));
        }
    }
    behind
}

/// The words without capitals and without the punctuation around them. What stands inside a number stays.
fn words(text: &str) -> Vec<String> {
    let mark = |c: char| ".,;:!?…\"'“”‘’".contains(c);
    let plain = |w: &str| w.trim_matches(mark).to_lowercase();
    text.split_whitespace().map(plain).filter(|w| !w.is_empty()).collect()
}
fn tally(words: Vec<String>) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for w in words {
        *out.entry(w).or_default() += 1;
    }
    out
}
/// Whether a text still holds another one: at least six in ten of its words, in any order. A word that was added or
/// changed does not hide the rest.
fn contains(hay: &HashMap<String, usize>, needle: &[String]) -> bool {
    let found: usize = tally(needle.to_vec()).iter().map(|(w, n)| hay.get(w).map_or(0, |have| *have.min(n))).sum();
    !needle.is_empty() && found * 10 >= needle.len() * 6
}
/// The answer, or the text of a paragraph.
fn said(b: &Block) -> Vec<String> {
    words(if b.kind == "qa" { &b.answer } else { &b.text }.as_deref().unwrap_or(""))
}
fn fingerprint(b: &Block, places: &[(Uuid, i32)]) -> String {
    sha256_hex(canonical(&json!([b.kind, words(b.question.as_deref().unwrap_or("")), said(b), places])).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }
    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(seconds)
    }
    fn place(n: u128, speaker: Option<&str>) -> Place {
        Place {
            id: id(n),
            generation: 1,
            revision: 1,
            speaker: speaker.map(str::to_owned),
            merged_into: None,
            derived_from: None,
            created_at: at(0),
        }
    }
    fn block(name: &str, answer: &str, cites: &[u128]) -> Block {
        Block {
            id: name.into(),
            kind: "qa".into(),
            question: Some("Paid?".into()),
            answer: Some(answer.into()),
            text: None,
            segment_ids: cites.iter().map(|n| id(*n)).collect(),
            origin: "ai".into(),
            speaker_confirmed: None,
        }
    }
    fn unnamed(places: &[Place]) -> Unnamed {
        Unnamed { behind: trace(places, at(100)), locked: false }
    }

    #[test]
    fn words_are_followed_through_joins_and_later_splits() {
        let cites = |places: &[Place], n: u128| unnamed(places).segments(&block("b", "x", &[n]));
        assert!(cites(&[place(1, None), place(2, None)], 1).is_empty(), "nobody is labelled");
        let both = [place(1, Some("Speaker 1")), place(2, None)];
        assert_eq!((cites(&both, 1), cites(&both, 2)), (vec![], vec![id(2)]));
        let other_pass = [Place { generation: 2, ..place(1, Some("Speaker 1")) }, place(2, None)];
        assert!(cites(&other_pass, 2).is_empty(), "labels of another pass say nothing");
        // 2 was joined to 3. Then 3 was split and only its first half got a speaker.
        let split = |when| {
            [
                place(1, Some("Speaker 1")),
                Place { merged_into: Some(id(3)), ..place(2, None) },
                place(3, Some("Speaker 2")),
                Place { derived_from: Some(id(3)), created_at: at(when), ..place(4, None) },
            ]
        };
        assert_eq!((cites(&split(200), 2), cites(&split(200), 3)), (vec![id(4)], vec![id(4)]));
        assert!(cites(&split(50), 3).is_empty(), "the block was linked after that split");
    }

    #[test]
    fn only_a_rewritten_answer_confirms() {
        let u = unnamed(&[place(1, Some("Speaker 1")), place(2, None)]);
        let old = [block("a", "Tidak.", &[2]), block("b", "Ya, RM 8,000.00", &[1])];
        let drafted = old.clone();
        let save = |old: &[Block], new: Block| {
            let mut new = [new];
            let save = Save { old, drafted: &drafted, earlier: &[], spoken: &HashMap::new(), by: id(9), version: 2 };
            let told = u.saved(&save, &mut new);
            let [b] = new;
            (u.open(&b), (told.rewritten.len(), told.removed.len()), b)
        };
        let open = |b: Block| save(&old, b).0;
        assert!(open(block("a", "Tidak.", &[2])));
        assert!(open(block("a", "tidak", &[2])), "capitals and full stops");
        assert!(open(block("a", "Tidak.", &[])), "the link was left out");
        assert!(open(Block { question: Some("Did you pay?".into()), ..block("a", "Tidak.", &[2]) }), "only the question");
        assert!(open(Block { kind: "para".into(), question: None, answer: None, text: Some("Tidak.".into()), ..block("a", "", &[]) }));
        assert!(open(block("new", "Tidak.", &[])), "the same words under a new id");
        assert!(open(block("a", "Ya, RM 8,000.00", &[2])), "the words of another block");
        assert!(!open(block("a", "Tidak, saya belum bayar.", &[2])));
        let (still, told, b) = save(&old, block("a", "Saya belum bayar.", &[]));
        assert_eq!((still, told, &b.speaker_confirmed), (false, (0, 1), &None), "said as a mark that went, because no link is left");
        assert!(open(block("a", "Tidak, saya belum bayar.", &[])), "the link went and the words did not");
        // Taking the change back brings the mark back.
        let (still, _, b) = save(&old, block("a", "Tidak, saya belum bayar.", &[2]));
        assert!(!still && b.speaker_confirmed.as_ref().is_some_and(|c| c.by == id(9) && c.how == "rewritten"));
        assert!(save(&[b], block("a", "Tidak.", &[2])).0);
    }

    #[test]
    fn a_mark_never_goes_without_a_word() {
        let u = unnamed(&[place(1, Some("Speaker 1")), place(2, None)]);
        let old = [block("a", "Saya tidak pernah bayar.", &[2]), block("b", "Ya.", &[1])];
        let spoken = HashMap::from([(id(2), "I have never paid".to_owned())]);
        let settle = |old: &[Block], earlier: &[Block], mut new: Vec<Block>| {
            let told = u.saved(&Save { old, drafted: old, earlier, spoken: &spoken, by: id(9), version: 2 }, &mut new);
            assert!(told.rewritten.is_empty());
            (new.iter().map(|b| u.open(b)).collect::<Vec<_>>(), told.removed)
        };
        let gone = |moved_to: &[&str], confirmed: bool| {
            (vec![id(2)], "block_removed", moved_to.iter().map(|s| s.to_string()).collect::<Vec<_>>(), confirmed, id(9), 2)
        };
        let seen = |r: &MarkRemoved| {
            (
                r.segment_ids.clone(),
                if r.how == "block_removed" { "block_removed" } else { "link_removed" },
                r.moved_to.clone(),
                r.confirmed,
                r.by,
                r.version,
            )
        };
        for words in ["Saya memang tidak pernah bayar.", "Bayar? Saya tidak pernah.", "The witness says I have never paid at all"] {
            let (open, removed) = settle(&old, &[], vec![block("new", words, &[]), old[1].clone()]);
            assert_eq!((open, removed.len()), (vec![true, false], 1), "{words}");
            assert_eq!((removed[0].block_id.as_str(), seen(&removed[0])), ("a", gone(&["new"], false)));
        }
        // Word for word, with the link and without.
        for cites in [&[2][..], &[]] {
            let (open, removed) = settle(&old, &[], vec![block("new", "Saya tidak pernah bayar.", cites), old[1].clone()]);
            assert_eq!((open, removed.len()), (vec![true, false], 1), "{cites:?}");
            assert_eq!((removed[0].block_id.as_str(), seen(&removed[0])), ("a", gone(&["new"], false)));
        }
        // Into another block that was there before.
        let (open, removed) = settle(&old, &[], vec![block("b", "Ya. Saya tidak pernah bayar.", &[1])]);
        assert_eq!((open, seen(&removed[0])), (vec![true], gone(&["b"], false)));
        // Other words, or none: the mark is gone and that is said.
        let (open, removed) = settle(&old, &[], vec![block("new", "Saksi menggeleng.", &[]), old[1].clone()]);
        assert_eq!((open, seen(&removed[0])), (vec![false, false], gone(&[], false)));
        assert_eq!(settle(&old, &[], vec![]).1.len(), 1);
        // Somebody had stood for it.
        let mut sure = old.clone();
        u.confirm(&mut sure[0], id(8), "confirmed");
        assert_eq!(seen(&settle(&sure, &[], vec![]).1[0]), gone(&[], true));
        // The words come back in a later save.
        let (open, removed) = settle(&old[1..], &old[..1], vec![old[1].clone(), block("c", "Saya memang tidak pernah bayar.", &[])]);
        assert_eq!((open, removed.len()), (vec![false, true], 0));
        // Untouched blocks stay as they are, also when they share a word.
        let (open, removed) = settle(&old, &[], vec![old[0].clone(), block("b", "Ya!", &[1]), block("d", "Saya hadir.", &[])]);
        assert_eq!((open, removed.len()), (vec![true, false, false], 0));
    }

    #[test]
    fn a_confirmation_holds_for_what_was_confirmed() {
        let mut places = [place(1, Some("Speaker 1")), place(2, None)];
        let u = unnamed(&places);
        let mut b = block("a", "Tidak.", &[2]);
        u.confirm(&mut b, id(9), "confirmed");
        assert!(!u.open(&b));
        assert!(!u.open(&Block { answer: Some("tidak".into()), ..b.clone() }));
        assert!(u.open(&Block { answer: Some("Tidak pernah.".into()), ..b.clone() }));
        assert!(u.open(&Block { question: Some("Sure?".into()), ..b.clone() }));
        places[1].revision = 2;
        let later = unnamed(&places);
        assert!(later.open(&b), "the place was changed");
        assert!(!Unnamed { locked: true, ..later }.open(&b), "a lock is not reopened by that");
        places[1].speaker = Some("Speaker 2".into());
        assert!(!unnamed(&places).open(&b));
    }
}
