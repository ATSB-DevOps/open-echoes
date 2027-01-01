//! The other reading of words in dispute: what the second model heard, what a scanner wrote under the picture, the
//! stored value of a cell, or what a tracked change took out. See CONTRACT section 25.

use super::segments::{Seg, Word};
use serde::Serialize;
use serde_json::{Value, json};
use std::ops::Range;

pub const SOURCES: [&str; 4] = ["second_model", "text_layer", "stored_value", "tracked_change"];
const MAX_CHARS: usize = 200;

/// What is wrong with the readings a worker sent, if anything.
pub fn problem(words: &[Word]) -> Option<&'static str> {
    let mut covered = false;
    for w in words {
        match (&w.alt, &w.alt_from) {
            (None, None) => {}
            (Some(alt), Some(from)) => {
                if alt.chars().count() > MAX_CHARS || alt.chars().any(char::is_control) {
                    return Some("another reading is longer than 200 characters or has control characters");
                }
                if !SOURCES.contains(&from.as_str()) {
                    return Some("it is not known where another reading comes from");
                }
            }
            _ => return Some("another reading and where it comes from go together"),
        }
        covered = w.alt.is_some() || covered && w.alt_span;
        if w.alt_span && (w.alt.is_some() || !covered) {
            return Some("alt_span needs an earlier word with another reading");
        }
    }
    None
}

/// The words that the reading at `at` is about.
fn run(words: &[Word], at: usize) -> Range<usize> {
    at..at + 1 + words[at + 1..].iter().take_while(|w| w.alt_span).count()
}
fn runs(words: &[Word]) -> impl Iterator<Item = Range<usize>> {
    (0..words.len()).filter(|i| words[*i].alt.is_some()).map(|i| run(words, i))
}
fn clear(w: &mut Word) {
    (w.d, w.alt, w.alt_from, w.alt_span) = (false, None, None, false);
}
fn joined(words: &[Word]) -> String {
    words.iter().map(|w| w.t.as_str()).collect::<Vec<_>>().join(" ")
}

/// The run no longer holds as one: its reading replaces the whole of it or nothing. Its words stay in dispute without
/// it, and the earlier revision keeps it.
fn part(words: &mut [Word]) {
    for w in words {
        (w.alt, w.alt_from, w.alt_span) = (None, None, false);
    }
}

/// The words are about to be cut before `at`, or with `inside` through the word before it.
pub fn cut(words: &mut [Word], at: usize, inside: bool) {
    let hit = |r: &Range<usize>| r.start < at && at < r.end || inside && at > 0 && r.contains(&(at - 1));
    let run = runs(words).find(hit);
    if let Some(run) = run {
        part(&mut words[run]);
    }
}

/// After an edit. When the other reading was taken the matter is settled. A run that was not touched keeps its reading.
pub fn carry(old: &[Word], kept: &[Option<usize>], words: &mut [Word]) {
    for run in runs(old) {
        let left: Vec<usize> = (0..kept.len()).filter(|i| kept[*i].is_some_and(|j| run.contains(&j))).collect();
        let whole = left.len() == run.len() && left.windows(2).all(|w| w[0] + 1 == w[1]);
        let same = whole && left.iter().zip(run.clone()).all(|(i, j)| words[*i].t == old[j].t);
        let from = kept.iter().rposition(|j| j.is_some_and(|j| j < run.start)).map_or(0, |i| i + 1);
        let to = kept.iter().position(|j| j.is_some_and(|j| j >= run.end)).unwrap_or(kept.len());
        let now = joined(&words[from..to]);
        let taken = old[run.start].alt.as_ref().is_some_and(|alt| alt.split_whitespace().eq(now.split_whitespace()));
        if taken && now != joined(&old[run]) {
            left.into_iter().for_each(|i| clear(&mut words[i]));
        } else if !same {
            left.into_iter().for_each(|i| part(&mut words[i..=i]));
        }
    }
}

/// A person says that the text is right as it stands. The earlier revision keeps what was in dispute.
pub fn settle(words: &mut [Word]) {
    let all: Vec<usize> = list(words).iter().filter(|r| r.disputed).map(|r| r.at).collect();
    settle_at(words, &all);
}
/// The same for the places that begin at these positions. False when nothing is in dispute at one of them.
pub fn settle_at(words: &mut [Word], at: &[usize]) -> bool {
    let places: Vec<Range<usize>> = list(words).iter().filter(|r| r.disputed && at.contains(&r.at)).map(|r| r.at..r.at + r.count).collect();
    let found = at.iter().all(|n| places.iter().any(|p| p.start == *n));
    if found {
        places.into_iter().flatten().for_each(|i| clear(&mut words[i]));
    }
    found
}

/// A place where the words are in dispute or something else was read. `at` and `count` are positions in the words.
#[derive(Serialize)]
pub struct Reading {
    pub at: usize,
    pub count: usize,
    pub text: String,
    pub disputed: bool,
    pub alt: Option<String>,
    pub alt_from: Option<String>,
}
pub fn list(words: &[Word]) -> Vec<Reading> {
    let mut out = vec![];
    let mut i = 0;
    while i < words.len() {
        let here = if words[i].alt.is_some() { run(words, i) } else { i..i + 1 };
        i = here.end;
        let part = &words[here.clone()];
        let disputed = part.iter().any(|w| w.d);
        if disputed || part[0].alt.is_some() {
            let (alt, alt_from) = (part[0].alt.clone(), part[0].alt_from.clone());
            out.push(Reading { at: here.start, count: here.len(), text: joined(part), disputed, alt, alt_from });
        }
    }
    out
}

/// Segments for work that a model does with the text: the main reading only, and which words are in dispute.
pub fn for_model(segments: Vec<Seg>) -> Result<Vec<Value>, serde_json::Error> {
    let one = |mut s: Seg| {
        let disputed: Vec<String> = list(&s.words).into_iter().filter(|r| r.disputed).map(|r| r.text).collect();
        s.words.iter_mut().for_each(|w| (w.alt, w.alt_from, w.alt_span) = (None, None, false));
        let mut v = serde_json::to_value(s)?;
        v["disputed"] = json!(disputed);
        Ok(v)
    };
    segments.into_iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::super::segments::retime;
    use super::*;

    /// "bayar RM 8,000.00 [RM 3,000.00] sahaja", with the amount in dispute.
    fn words() -> Vec<Word> {
        let mut w: Vec<Word> = ["bayar", "RM", "8,000.00", "sahaja"].iter().map(|t| Word::plain(t, None, None)).collect();
        (w[1].d, w[1].alt, w[1].alt_from) = (true, Some("RM 3,000.00".into()), Some("text_layer".into()));
        (w[2].d, w[2].alt_span) = (true, true);
        w
    }
    fn after(text: &str) -> Vec<(usize, usize, bool, Option<String>)> {
        let edited = retime(&words(), text, None, None).0;
        assert!(problem(&edited).is_none());
        list(&edited).into_iter().map(|r| (r.at, r.count, r.disputed, r.alt)).collect()
    }

    #[test]
    fn only_whole_and_known_readings_come_in() {
        assert_eq!(problem(&words()), None);
        let bad = |change: fn(&mut Vec<Word>)| {
            let mut w = words();
            change(&mut w);
            problem(&w).is_some()
        };
        assert!(bad(|w| w[1].alt = Some("x".repeat(201))));
        assert!(!bad(|w| w[1].alt = Some("ந".repeat(200))));
        assert!(!bad(|w| w[1].alt = Some(String::new())));
        assert!(bad(|w| w[1].alt = Some("a\nb".into())));
        assert!(bad(|w| w[1].alt = Some("a\u{85}b".into())));
        assert!(bad(|w| w[1].alt_from = Some("somebody".into())));
        assert!(bad(|w| w[1].alt_from = None));
        assert!(bad(|w| (w[1].alt, w[1].alt_from) = (None, None)), "a span without a head");
        assert!(bad(|w| w[1].alt_span = true));
        assert!(bad(|w| w[0].alt_from = Some("text_layer".into())));
    }

    #[test]
    fn an_edit_settles_what_it_decides_and_keeps_the_rest() {
        let other = Some("RM 3,000.00".to_owned());
        // Elsewhere, the same reading, the other one, something else, and nothing.
        assert_eq!(after("dia bayar RM 8,000.00 sahaja"), [(2, 2, true, other.clone())]);
        assert_eq!(after("bayar RM 3,000.00 sahaja"), []);
        assert_eq!(after("bayar sahaja"), []);
        assert_eq!(after("bayar RM 8,000.00 sahaja, katanya"), [(1, 2, true, other)]);
    }

    #[test]
    fn a_run_that_was_partly_edited_stays_in_dispute_without_the_reading() {
        let open = |at| (at, 1, true, None);
        assert_eq!(after("bayar RM 5,000.00 sahaja"), [open(1)]);
        assert_eq!(after("bayar MYR 8,000.00 sahaja"), [open(2)]);
        assert_eq!(after("bayar RM kira-kira 8,000.00 sahaja"), [open(1), open(3)]);
        assert_eq!(after("bayar RM 80,000.0 sahaja"), [open(1), open(2)]);
        assert_eq!(after("bayar RM"), [open(1)]);
    }

    #[test]
    fn one_place_can_be_settled_alone() {
        let mut w = words();
        w[3].d = true;
        let before = w.clone();
        for wrong in [&[0][..], &[2], &[1, 0], &[9]] {
            assert!(!settle_at(&mut w, wrong) && w == before, "{wrong:?}");
        }
        assert!(settle_at(&mut w, &[3, 3]));
        assert_eq!(list(&w).iter().map(|r| (r.at, r.count, r.alt.is_some())).collect::<Vec<_>>(), [(1, 2, true)]);
        assert!(settle_at(&mut w, &[1]) && list(&w).is_empty());
    }

    #[test]
    fn settling_leaves_readings_that_are_not_in_dispute() {
        let mut w = words();
        (w[3].alt, w[3].alt_from) = (Some("0.125".into()), Some("stored_value".into()));
        settle(&mut w);
        let left = list(&w);
        assert_eq!((left.len(), left[0].at, left[0].alt_from.as_deref()), (1, 3, Some("stored_value")));
        assert!(!w.iter().any(|w| w.d || w.alt_span));
    }

    #[test]
    fn a_cut_through_a_run_takes_the_reading_off_both_parts() {
        let after = |at, inside| {
            let mut w = words();
            cut(&mut w, at, inside);
            assert!(problem(&w).is_none() && w[1].d && w[2].d);
            list(&w).len() == 1
        };
        assert!(after(1, false) && after(1, true) && after(3, false) && after(4, true));
        assert!(!after(2, false) && !after(2, true) && !after(3, true));
    }
}
