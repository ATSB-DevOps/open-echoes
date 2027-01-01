//! Reading and correcting transcripts, where each sentence came from, and search.

use super::items::viewed;
use super::reason;
use crate::api::{Api, doc};
use crate::authz::{self, ItemRow, Role, VISIBLE};
use crate::content::search::{self as index, normalize};
use crate::content::segments::{self, Origin, Seg, retime, settle_flags};
use crate::content::{self, ItemKey, Keyring, certificates, machine, readings, renditions, seen, traces};
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::util::{Body, Id, People, list};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Transcripts";
    api.get(
        "/items/{id}/segments",
        list_segments,
        doc(T, "The current transcript or text").key("transcripts:read").ok("{items: [Segment], next: string?, transcript_version: int, open_marks: int}")
            .note("transcript_version is what certifying has to name. It rises with every change to the text, the speakers or their names. open_marks counts the words on which the models disagree and that nobody has settled."),
    );
    api.patch(
        "/segments/{id}",
        patch,
        doc(T, "Correct a segment")
            .body::<PatchSegment>()
            .ok("Segment")
            .note("Adds a revision. Words that survive keep their time. accept_words settles marked words without changing them; the other reading then stands in the history only. accept_at does the same for single places, named by the position of their first word. Taking the other reading is an edit like any other and settles it too. speaker is one of the labels the item already has."),
    );
    api.post(
        "/segments/{id}/split",
        split,
        doc(T, "Split a segment of a recording")
            .body::<Split>()
            .ok("{items: [Segment]}")
            .note("at_char counts UTF-16 code units, as JavaScript strings do."),
    );
    api.post(
        "/segments/{id}/merge-next",
        merge_next,
        doc(T, "Join a segment of a recording with the next one")
            .body::<Merge>()
            .ok("Segment")
            .note("Only when both have the same speaker label, or both have none: 409 speakers_differ or speaker_unknown otherwise."),
    );
    api.get(
        "/segments/{id}/lineage",
        lineage,
        doc(T, "Where a segment came from and who changed it").key("transcripts:read").ok("Lineage"),
    );
    api.post(
        "/search",
        search,
        doc(T, "Search the text of everything I may open. The words travel in the body, never in an address.")
            .key("transcripts:read")
            .body::<Search>()
            .ok("{items: [{item_id: uuid, title: string, segment_id: uuid?, start_ms: int?, snippet: string, similar: bool}], truncated: bool, unsearched: int}"),
    );
}

async fn list_segments(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item(&mut tx, &ctx.access, id, Role::Viewer).await?;
    row.require_live()?;
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    let list = segments::load(&mut tx, &key, row.generation).await?;
    let open_marks: i64 = list.iter().map(Seg::open_marks).sum();
    let items = segments::with_editors(&mut tx, &list).await?;
    viewed(&mut tx, &ctx, &row, "item.transcript_view");
    tx.commit().await?;
    Ok(Json(json!({"items": items, "next": null, "transcript_version": row.transcript_version, "open_marks": open_marks})))
}

async fn item_of(tx: &mut Tx, ctx: &Ctx, segment: Uuid, need: Role, lock: bool) -> Result<ItemRow> {
    let item: Option<Uuid> =
        sqlx::query_scalar("SELECT item_id FROM segments WHERE id = $1").bind(segment).fetch_optional(&mut **tx).await?;
    let item = item.ok_or_else(AppError::not_found)?;
    let (row, _) =
        if lock { authz::item_for_update(tx, &ctx.access, item, need).await? } else { authz::item(tx, &ctx.access, item, need).await? };
    Ok(row)
}

/// A segment that may be edited now, at the revision the person saw.
async fn editable(tx: &mut Tx, ctx: &Ctx, id: Uuid, expected: i32) -> Result<(ItemRow, ItemKey, Seg)> {
    let row = item_of(tx, ctx, id, Role::Operator, true).await?;
    row.require_editable()?;
    let current: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM segments WHERE id = $1 AND generation = $2 AND merged_into IS NULL)")
            .bind(id)
            .bind(row.generation)
            .fetch_one(&mut **tx)
            .await?;
    if !current {
        return Err(conflict());
    }
    let key = ItemKey::load(tx, &ctx.state, &row).await?;
    let seg = segments::one(tx, &key, id).await?;
    if seg.revision != expected {
        return Err(conflict());
    }
    Ok((row, key, seg))
}
fn conflict() -> AppError {
    AppError::conflict("revision_conflict", "Someone else changed this part. Reload it and try again.")
}

/// What a change of a part was about.
#[derive(Default)]
struct Changed {
    text: bool,
    speaker: bool,
    /// Readings in dispute were settled.
    settled: bool,
}
const TEXT: Changed = Changed { text: true, speaker: false, settled: false };

async fn touched(
    tx: &mut Tx,
    ctx: &Ctx,
    row: &ItemRow,
    segment: Uuid,
    action: &'static str,
    changed: Changed,
    detail: Value,
) -> Result<()> {
    sqlx::query(
        "UPDATE items SET last_edited_by = $2, transcript_version = transcript_version + 1, text_version = text_version + $3,
           words_version = words_version + $4, speakers_version = speakers_version + $5 WHERE id = $1",
    )
    .bind(row.id)
    .bind(ctx.user_id())
    .bind((changed.text || changed.speaker) as i32)
    .bind((changed.text || changed.settled) as i32)
    .bind(changed.speaker as i32)
    .execute(&mut **tx)
    .await?;
    let mut detail = detail;
    detail["segment_id"] = json!(segment);
    tx.audit(Some(row.department_id), action, ("item", row.id), detail);
    tx.emit(LiveEvent::Item { id: row.id, by: Some(ctx.user_id()) });
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct PatchSegment {
    text: Option<String>,
    speaker: Option<String>,
    /// revision of that speaker in Item.speakers, as the person saw it. Needed when the speaker changes.
    expected_speaker_revision: Option<i32>,
    reason: Option<String>,
    accept_words: Option<bool>,
    /// Settles only the places in dispute that begin at these positions in the words. Goes alone.
    accept_at: Option<Vec<usize>>,
    expected_revision: i32,
}
async fn patch(ctx: Ctx, Id(id): Id, Body(b): Body<PatchSegment>) -> Result<Json<Value>> {
    let note = b.reason.as_deref().map(str::trim).filter(|r| !r.is_empty()).map(|r| reason(r, 1)).transpose()?;
    let accept_at = b.accept_at.unwrap_or_default();
    if !accept_at.is_empty() && (b.text.is_some() || b.accept_words == Some(true)) {
        return Err(AppError::invalid("accept_at cannot be combined with text or accept_words."));
    }
    let mut tx = ctx.tx().await?;
    let (row, key, mut seg) = editable(&mut tx, &ctx, id, b.expected_revision).await?;
    let before = (seg.text.clone(), seg.speaker.clone());
    // Read before the change, because afterwards nothing rests on an unknown speaker any more.
    let under = match b.speaker.as_ref().is_some_and(|s| seg.speaker.as_ref() != Some(s)) {
        true => traces::resting_on(&mut tx, &key, &row, id).await?,
        false => vec![],
    };
    let mut changed = 0;
    if let Some(text) = b.text {
        let text = text.trim().to_owned();
        if text.chars().count() > 20_000 {
            return Err(AppError::invalid("A segment can hold at most 20000 characters."));
        }
        if text != seg.text {
            if seg.words.is_empty() {
                changed = retime(&machine::untimed(&seg.text), &text, None, None).1;
            } else {
                (seg.words, changed) = retime(&seg.words, &text, seg.start_ms, seg.end_ms);
            }
            seg.text = text;
        }
    }
    if let Some(speaker) = b.speaker {
        // Labels are stored in clear and outlive disposal, so a name must never become one.
        let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM speakers WHERE item_id = $1 AND label = $2)")
            .bind(row.id)
            .bind(&speaker)
            .fetch_one(&mut *tx)
            .await?;
        if !known {
            return Err(AppError::bad("unknown_speaker", "This item has no speaker with that label. Give the speaker a name instead."));
        }
        if seg.speaker.as_ref() != Some(&speaker) {
            let seen = b.expected_speaker_revision.ok_or_else(|| AppError::invalid("expected_speaker_revision is missing."))?;
            if seen::speakers(&mut tx, row.id).await?.get(&speaker) != Some(&seen) {
                return Err(seen::speaker_changed());
            }
        }
        seg.speaker = Some(speaker);
    }
    let open = seg.open_marks();
    let accept = b.accept_words == Some(true) || !accept_at.is_empty();
    if !accept_at.is_empty() {
        if !readings::settle_at(&mut seg.words, &accept_at) {
            return Err(AppError::invalid("Nothing is in dispute at one of these positions."));
        }
    } else if accept {
        readings::settle(&mut seg.words);
    }
    let text_changed = before != (seg.text.clone(), seg.speaker.clone());
    // Where nothing was in dispute, nothing is settled.
    let settled = accept && seg.open_marks() != open;
    if !text_changed && !settled {
        return Ok(Json(segments::with_editor(&mut tx, &seg).await?));
    }
    settle_flags(&mut seg);
    seg.revision += 1;
    seg.edited = true;
    let origin = Origin {
        action: if text_changed { "edited" } else { "accepted" },
        author: Some(ctx.user_id()),
        reason: note.as_deref(),
        words_changed: changed,
        ..Default::default()
    };
    segments::write_revision(&mut tx, &key, row.department_id, &seg, &origin).await?;
    if before.0 != seg.text {
        let ranges = machine::ranges(&mut tx, id).await?;
        machine::settle(&mut tx, &key, id, &ranges, &seg.text).await?;
    }
    let action = if text_changed { "segment.edited" } else { "segment.accepted" };
    let mut detail = json!({"revision": seg.revision, "words_changed": changed, "before_hmac_sha256": key.digest(&before.0), "after_hmac_sha256": key.digest(&seg.text)});
    if !accept_at.is_empty() {
        detail["accept_at"] = json!(accept_at);
    }
    if before.1 != seg.speaker {
        detail["speaker"] = json!({"from": before.1, "to": seg.speaker});
        traces::named(&mut tx, &row, id, seg.speaker.as_deref().unwrap_or(""), ctx.user_id(), &under).await?;
    }
    let about = Changed { text: before.0 != seg.text, speaker: before.1 != seg.speaker, settled };
    touched(&mut tx, &ctx, &row, id, action, about, detail).await?;
    crate::content::search::refresh(&mut tx, &key, Some(&[&seg.text])).await?;
    let answer = segments::with_editor(&mut tx, &seg).await?;
    tx.commit().await?;
    Ok(Json(answer))
}

/// Splitting and joining would break the link between a document's text and its place in the file.
fn recordings_only(row: &ItemRow) -> Result<()> {
    match row.kind.as_str() {
        "audio" | "video" => Ok(()),
        _ => Err(AppError::conflict("not_a_recording", "Only parts of a recording can be split or joined.")),
    }
}

#[derive(Deserialize, JsonSchema)]
struct Split {
    at_char: usize,
    at_ms: Option<i64>,
    expected_revision: i32,
}
async fn split(ctx: Ctx, Id(id): Id, Body(b): Body<Split>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, key, mut first) = editable(&mut tx, &ctx, id, b.expected_revision).await?;
    recordings_only(&row)?;
    let units: Vec<u16> = first.text.encode_utf16().collect();
    let halves = (b.at_char < units.len()).then(|| (String::from_utf16(&units[..b.at_char]), String::from_utf16(&units[b.at_char..])));
    let (left, right, inside) = match halves {
        Some((Ok(l), Ok(r))) if !l.trim().is_empty() && !r.trim().is_empty() => {
            (l.trim().to_owned(), r.trim().to_owned(), !l.ends_with(char::is_whitespace) && !r.starts_with(char::is_whitespace))
        }
        _ => return Err(AppError::invalid("Choose a place inside the text.")),
    };
    let before = key.digest(&first.text);
    let cut = segments::divide(&first, &left, &right, inside, b.at_ms);
    let ranges = machine::ranges(&mut tx, id).await?;
    let (mine, theirs) = machine::divide(&mut tx, &key, &ranges, &left, &right).await?;
    let mut second = Seg {
        id: Uuid::new_v4(),
        idx: first.idx + 1,
        start_ms: Some(cut.at),
        text: right,
        words: cut.right,
        revision: 1,
        edited: true,
        ..first.clone()
    };
    first.text = left;
    first.words = cut.left;
    first.end_ms = Some(cut.at);
    first.revision += 1;
    first.edited = true;
    settle_flags(&mut first);
    settle_flags(&mut second);
    sqlx::query("UPDATE segments SET idx = idx + 1 WHERE item_id = $1 AND generation = $2 AND idx > $3")
        .bind(row.id)
        .bind(row.generation)
        .bind(first.idx)
        .execute(&mut *tx)
        .await?;
    let origin = Origin { action: "split", author: Some(ctx.user_id()), ..Default::default() };
    segments::write_revision(&mut tx, &key, row.department_id, &first, &origin).await?;
    segments::insert(&mut tx, &key, row.department_id, row.generation, &second, Some(id), &origin).await?;
    machine::settle(&mut tx, &key, id, &mine, &first.text).await?;
    machine::settle(&mut tx, &key, second.id, &theirs, &second.text).await?;
    let detail = json!({"new_segment_id": second.id, "before_hmac_sha256": before, "after_hmac_sha256": [key.digest(&first.text), key.digest(&second.text)]});
    touched(&mut tx, &ctx, &row, id, "segment.split", TEXT, detail).await?;
    crate::content::search::refresh(&mut tx, &key, Some(&[&first.text, &second.text])).await?;
    let items = segments::with_editors(&mut tx, &[first, second]).await?;
    tx.commit().await?;
    Ok(Json(json!({"items": items})))
}

#[derive(Deserialize, JsonSchema)]
struct Merge {
    expected_revision: i32,
    /// The part after it as the person saw it, and its revision.
    next_id: Uuid,
    expected_next_revision: i32,
}
async fn merge_next(ctx: Ctx, Id(id): Id, Body(b): Body<Merge>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, key, mut seg) = editable(&mut tx, &ctx, id, b.expected_revision).await?;
    recordings_only(&row)?;
    let next: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM segments WHERE item_id = $1 AND generation = $2 AND merged_into IS NULL AND idx > $3 ORDER BY idx LIMIT 1",
    )
    .bind(row.id)
    .bind(row.generation)
    .bind(seg.idx)
    .fetch_optional(&mut *tx)
    .await?;
    let next = next.ok_or_else(|| AppError::conflict("no_next", "There is nothing after this part."))?;
    let other = segments::one(&mut tx, &key, next).await?;
    if (next, other.revision) != (b.next_id, b.expected_next_revision) {
        return Err(seen::changed("The part after this one was changed after you opened it."));
    }
    // Joined, the words of an unknown speaker would become those of the other part.
    if seg.speaker.is_some() != other.speaker.is_some() {
        return Err(AppError::conflict(
            "speaker_unknown",
            "Nobody knows who speaks in one of these two parts. Give it a speaker first, then join them.",
        ));
    }
    if seg.speaker != other.speaker {
        return Err(AppError::conflict(
            "speakers_differ",
            "Two different people speak in these parts. If it is the same person, give both parts the same speaker first, then join them.",
        ));
    }
    let before = [key.digest(&seg.text), key.digest(&other.text)];
    let mut ranges = machine::ranges(&mut tx, id).await?;
    ranges.extend(machine::ranges(&mut tx, next).await?);
    seg.text = format!("{} {}", seg.text, other.text).trim().to_owned();
    seg.words.extend(other.words);
    seg.end_ms = other.end_ms.or(seg.end_ms);
    for f in other.flags {
        if !seg.flags.contains(&f) {
            seg.flags.push(f);
        }
    }
    seg.revision += 1;
    seg.edited = true;
    let origin = Origin { action: "merged", author: Some(ctx.user_id()), ..Default::default() };
    segments::write_revision(&mut tx, &key, row.department_id, &seg, &origin).await?;
    machine::settle(&mut tx, &key, id, &ranges, &seg.text).await?;
    // Its words are counted where they are now.
    sqlx::query("UPDATE segments SET merged_into = $2, machine_ranges = '[]', corrected_words = 0 WHERE id = $1")
        .bind(next)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let detail = json!({"merged_segment_id": next, "before_hmac_sha256": before, "after_hmac_sha256": key.digest(&seg.text)});
    touched(&mut tx, &ctx, &row, id, "segment.merged", TEXT, detail).await?;
    crate::content::search::refresh(&mut tx, &key, Some(&[&seg.text])).await?;
    let answer = segments::with_editor(&mut tx, &seg).await?;
    tx.commit().await?;
    Ok(Json(answer))
}

async fn lineage(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let row = item_of(&mut tx, &ctx, id, Role::Viewer, false).await?;
    row.require_live()?;
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    type Place = (Option<i64>, Option<i64>, Option<String>, Option<Uuid>, bool);
    let (start, end, locator, derived, current): Place = sqlx::query_as(
        "SELECT start_ms, end_ms, locator, derived_from, generation = $2 AND merged_into IS NULL FROM segments WHERE id = $1",
    )
    .bind(id)
    .bind(row.generation)
    .fetch_one(&mut *tx)
    .await?;
    let revisions = segments::revisions(&mut tx, &key, id).await?;
    type Line = (Uuid, String, String, Option<Vec<u8>>, Option<Vec<u8>>, bool, Option<Uuid>, Option<Uuid>);
    let lines: Vec<Line> = sqlx::query_as(
        "SELECT r.id, r.kind, r.language, l.machine_sealed, l.text_sealed, l.edited, l.edited_by, l.model_call_id FROM rendition_segments l
         JOIN renditions r ON r.id = l.rendition_id WHERE l.segment_id = $1 ORDER BY r.created_at DESC",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let people = People::load(&mut tx, lines.iter().map(|l| l.6)).await?;
    let calls = content::model_calls(&mut tx, &lines.iter().filter_map(|l| l.7).collect::<Vec<_>>()).await?;
    let mut translations = vec![];
    for (rendition, kind, language, machine, edited_text, edited, by, call) in lines {
        let line = renditions::line_row(rendition, id);
        let text = match key.open("rendition_segments", "text", &line, &edited_text)? {
            Some(t) => Some(t),
            None => key.open("rendition_segments", "machine", &line, &machine)?,
        };
        translations.push(json!({"rendition_id": rendition, "kind": kind, "language": language, "text": text, "edited": edited,
            "edited_by": people.get(by), "model_call": call.and_then(|c| calls.get(&c))}));
    }
    // A certificate covers the text as it stood, not segments that were joined or read again before it.
    let certificate = if current { certificates::current(&mut tx, &key).await? } else { Value::Null };
    let certified = match certificate.is_null() {
        true => Value::Null,
        false => json!({"by": certificate["certified_by"], "at": certificate["certified_at"],
            "note": key.open("items", "certify_note", row.id, &row.certify_note_sealed)?, "open_marks": certificate["open_marks"]}),
    };
    viewed(&mut tx, &ctx, &row, "item.lineage_view");
    tx.commit().await?;
    Ok(Json(json!({
        "source": {"item_id": row.id, "sha256": row.sha256, "start_ms": start, "end_ms": end, "locator": locator},
        "revisions": revisions, "certified": certified, "derived_from": derived, "renditions": translations,
    })))
}

#[derive(Deserialize, JsonSchema)]
struct Search {
    q: String,
    department_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
}
const MAX_HITS: usize = 50;
const HITS_PER_ITEM: usize = 5;

/// Locate on the normalized line, but cut only the original.
fn snippet(text: &str, needle: &str) -> Option<String> {
    let line = normalize(text);
    let offset = line.find(needle)?;
    let at = line[..offset].chars().count();
    let length = needle.chars().count();
    let chars: Vec<_> = text.chars().collect();
    let position = |n: usize| {
        if line == text {
            return n;
        }
        let (mut l, mut r) = (0, chars.len());
        while l < r {
            let m = (l + r) / 2;
            if normalize(&chars[..m].iter().collect::<String>()).chars().count() < n { l = m + 1 } else { r = m }
        }
        l
    };
    let from = position(at).saturating_sub(60);
    let to = (position(at + length) + 60).min(chars.len());
    let middle: String = chars[from..to].iter().collect();
    Some(format!("{}{}{}", if from > 0 { "…" } else { "" }, middle.trim(), if to < chars.len() { "…" } else { "" }))
}

#[derive(sqlx::FromRow)]
struct Candidate {
    id: Uuid,
    department_id: Uuid,
    generation: i32,
    transcript_version: i32,
    wrapped_key: Vec<u8>,
    title_sealed: Vec<u8>,
    filter_sealed: Option<Vec<u8>>,
}

fn confirm(id: Uuid, title: &str, lines: &[index::Line], terms: &[index::Term], near: bool) -> (bool, Vec<Value>) {
    let plain: Vec<_> = lines.iter().map(|l| normalize(&l.2)).chain([normalize(title)]).collect();
    let mut similar = false;
    let mut found = vec![None; plain.len()];
    for term in terms {
        let mut any = false;
        for (s, slot) in plain.iter().zip(&mut found) {
            if s.contains(term.exact()) {
                any = true;
                *slot = Some(term.exact())
            }
        }
        if !any && near {
            for (s, slot) in plain.iter().zip(&mut found) {
                if let Some(word) = term.similar(s) {
                    any = true;
                    similar = true;
                    *slot = Some(word)
                }
            }
        }
        if !any {
            return (false, vec![]);
        }
    }
    let mut hits = vec![];
    for ((segment, start, text), hit) in lines.iter().zip(found) {
        if let Some(word) = hit {
            hits.push(
                json!({"item_id":id,"title":title,"segment_id":segment,"start_ms":start,"snippet":snippet(text,word),"similar":similar}),
            );
            if hits.len() == HITS_PER_ITEM {
                break;
            }
        }
    }
    if hits.is_empty() {
        hits.push(json!({"item_id":id,"title":title,"segment_id":null,"start_ms":null,"snippet":"","similar":similar}))
    }
    (similar, hits)
}

async fn search(ctx: Ctx, Body(q): Body<Search>) -> Result<Json<Value>> {
    let needle = normalize(&q.q);
    let terms = index::terms(&needle);
    if !(2..=200).contains(&q.q.trim().chars().count()) || terms.is_empty() {
        return Err(AppError::invalid("Search for 2 to 200 characters."));
    }
    ctx.state.limits.take(&format!("search:{}", ctx.user_id()), 30.0, 15.0)?;
    let started = Instant::now();
    let mut tx = crate::db::search_snapshot(&ctx.state, &ctx.access.department_ids()).await?;
    let v = authz::visible(&mut tx, &ctx.access).await?;
    let scope = format!(
        "{VISIBLE} AND i.status <> 'disposed' AND ($4::uuid IS NULL OR i.department_id=$4) AND ($5::uuid IS NULL OR i.workspace_id=$5)"
    );
    let mut remaining: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM items i WHERE {scope}")))
        .bind(&v.workspaces)
        .bind(&v.admin)
        .bind(v.user_id)
        .bind(q.department_id)
        .bind(q.workspace_id)
        .fetch_one(&mut *tx)
        .await?;
    let sql = format!(
        "DECLARE candidates NO SCROLL CURSOR FOR SELECT i.id,i.department_id,i.generation,i.transcript_version,i.wrapped_key,i.title_sealed,s.filter_sealed FROM items i LEFT JOIN search_summaries s ON {} WHERE {scope} ORDER BY i.created_at DESC,i.id DESC",
        index::CURRENT
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(&v.workspaces)
        .bind(&v.admin)
        .bind(v.user_id)
        .bind(q.department_id)
        .bind(q.workspace_id)
        .execute(&mut *tx)
        .await?;
    let mut ring = Keyring::new(&ctx.state);
    let (mut hits, mut close, mut scanned) = (vec![], vec![], 0);
    let mut damaged = vec![];
    let mut truncated = false;
    const FEW: usize = 5;
    'scan: while remaining > 0 {
        let rows: Vec<Candidate> = sqlx::query_as("FETCH 256 FROM candidates").fetch_all(&mut *tx).await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            if started.elapsed() >= Duration::from_secs(8) {
                break 'scan;
            }
            remaining -= 1;
            let parent = ring.department(&mut tx, row.department_id).await?;
            let key = ItemKey { item: row.id, key: crate::keys::unwrap_item(&parent, row.id, &row.wrapped_key)? };
            let near = hits.len() < FEW && close.len() <= MAX_HITS;
            if let Some(data) = row.filter_sealed {
                if let Some(bits) = index::open(&key, row.generation, row.transcript_version, &data) {
                    if !terms.iter().all(|t| t.possible(&bits, near)) {
                        continue;
                    }
                } else {
                    damaged.push((row.id, data))
                }
            }
            if hits.len() >= MAX_HITS {
                truncated = true;
                continue;
            }
            scanned += 1;
            let title = key.open("items", "title", row.id, &Some(row.title_sealed))?.unwrap_or_default();
            let lines = index::lines(&mut tx, &key, row.generation).await?;
            let (similar, here) = confirm(row.id, &title, &lines, &terms, near);
            if similar {
                close.extend(here);
            } else {
                hits.extend(here)
            }
        }
    }
    drop(tx);
    if hits.len() < FEW {
        hits.extend(close);
    }
    truncated |= remaining > 0 || hits.len() > MAX_HITS;
    hits.truncate(MAX_HITS);
    let mut tx = ctx.tx().await?;
    for (id, data) in damaged {
        sqlx::query("DELETE FROM search_summaries WHERE item_id=$1 AND filter_sealed=$2").bind(id).bind(data).execute(&mut *tx).await?;
    }
    let mut departments: Vec<Uuid> = v.workspaces.is_empty().then(Vec::new).unwrap_or_else(|| ctx.access.department_ids());
    departments.retain(|d| q.department_id.is_none_or(|x| x == *d));
    // What was searched for is content, so only the size of the search is recorded.
    for d in departments {
        tx.audit(Some(d), "search", ("user", ctx.user_id()), json!({"items_read": scanned, "hits": hits.len()}));
    }
    tx.commit().await?;
    let mut answer = list(hits);
    answer["unsearched"] = remaining.into();
    answer["truncated"] = truncated.into();
    Ok(Json(answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agreement() {
        let mut seed = 4729u64;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as usize % n
        };
        for alphabet in ["bayar invois bulan lalu", "the quick brown fox", "发票付款日明天", "வணக்கம் நண்பரே", "‘Ｐagi’ — 明天 வணக்கம்\u{ad}"]
        {
            let letters: Vec<_> = alphabet.chars().collect();
            let lines: Vec<String> = (0..20).map(|_| (0..90).map(|_| letters[random(letters.len())]).collect()).collect();
            let filters: Vec<_> = lines.iter().map(|s| index::test_filter(s)).collect();
            let plain: Vec<_> = lines.iter().map(|s| normalize(s)).collect();
            let mut checked = 0;
            while checked < 400 {
                let q = normalize(&lines[random(20)].chars().skip(random(50)).take(2 + random(39)).collect::<String>());
                let terms = index::terms(&q);
                if terms.is_empty() {
                    continue;
                }
                checked += 1;
                for ((s, b), original) in plain.iter().zip(&filters).zip(&lines) {
                    let expected = terms.iter().all(|t| s.contains(t.exact()));
                    let found = terms.iter().all(|t| t.possible(b, false))
                        && !confirm(Uuid::nil(), "", &[(Uuid::nil(), None, original.clone())], &terms, false).1.is_empty();
                    assert_eq!(found, expected);
                }
            }
        }
    }

    #[test]
    fn snippets_keep_whole_letters() {
        assert_eq!(snippet("Selamat Pagi semua", "pagi").as_deref(), Some("Selamat Pagi semua"));
        assert_eq!(snippet("வணக்கம் நண்பரே", "நண்பரே").as_deref(), Some("வணக்கம் நண்பரே"));
        assert_eq!(snippet("abc", "x"), None);
        assert_eq!(snippet("a", "abc"), None);
        let long = format!("{}needle{}", "x".repeat(100), "y".repeat(100));
        assert_eq!(snippet(&long, "needle").unwrap().chars().count(), 128);
    }
}
