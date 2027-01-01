//! Compares the records of an item with what the audit log says about them, before they go into an evidence pack. The two
//! checkers in assets/ do the same with the finished pack, with the same words. See CONTRACT section 31.
//!
//! The database can be changed by whoever controls it. The log cannot, without breaking its chain. So the log holds codes,
//! counts, people and salted hashes, and everything here is held against it. What earlier versions of Echoes did not
//! write into the log cannot be checked, and is never called wrong.

use crate::content::statements::lock_message;
use crate::content::traces::signed_without_handover;
use crate::crypto::{canonical, sha256_hex};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The code of everything that is refused because the records and the log contradict each other.
pub const DIFFERS: &str = "record_differs";
/// Where the entry of a change carries the marks from before and after it: {"form", "marks": {name: [before, after]}}.
pub const FIELD: &str = "records";
/// Named in every mark. A change of what a mark covers needs a new one, and marks of a form that a checker does not know are
/// not checked.
const FORM: &str = "echoes-record-v1";
/// Kinds of marks that came later, named in every entry that knows them. An item that began without them has records that the
/// log does not name, and that is not a contradiction.
const LATER: [&str; 1] = ["signs"];

/// A keyed hash of each record of an item, by the name of the record.
pub type Marks = BTreeMap<String, String>;

pub fn entry(changed: Map<String, Value>) -> Value {
    json!({"form": FORM, "also": LATER, "marks": changed})
}
/// `mac` is the keyed hash of the item.
pub fn mark(mac: &dyn Fn(&str) -> String, name: String, record: &Value) -> (String, String) {
    let mark = mac(&canonical(&json!([FORM, name, by_id(record)])));
    (name, mark)
}

/// The files of a pack that show records, as JSON. One that is null is left out.
#[derive(Default)]
pub struct Papers {
    pub item: Value,
    pub history: Value,
    pub statements: Value,
    pub warnings: Value,
    pub calls: Value,
}
/// People are given by their ids, because a name can change later. A number with a fraction is a text of six digits, because
/// languages write it differently.
fn by_id(v: &Value) -> Value {
    match v {
        Value::Number(n) if !n.is_i64() && !n.is_u64() => {
            let n = n.as_f64().unwrap_or(0.0);
            if n.fract() == 0.0 { json!(n as i64) } else { format!("{n:.6}").into() }
        }
        Value::Object(map) if map.len() == 2 && map.contains_key("id") && map.contains_key("name") => map["id"].clone(),
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), by_id(v))).collect(),
        Value::Array(all) => all.iter().map(by_id).collect(),
        other => other.clone(),
    }
}
fn pick(v: &Value, fields: &[&str]) -> Value {
    fields.iter().map(|f| v[*f].clone()).collect()
}

const ITEM: [&str; 21] = [
    "id",
    "title",
    "filename",
    "kind",
    "mime",
    "size",
    "sha256",
    "duration_ms",
    "classification",
    "uploaded_at",
    "uploaded_by",
    "certified_at",
    "certified_by",
    "certification_note",
    "last_edited_by",
    "legal_hold",
    "retention_until",
    "languages",
    "generation",
    "transcript_version",
    "capture_document",
];
const CERTIFICATE: [&str; 13] = [
    "id",
    "pass",
    "transcript_version",
    "transcript_sha256",
    "transcript_format",
    "self_certified",
    "note",
    "open_marks",
    "certified_by",
    "certified_at",
    "reopened_by",
    "reopened_at",
    "reopen_reason",
];
const SEGMENT: [&str; 10] =
    ["segment_id", "idx", "start_ms", "end_ms", "locator", "derived_from", "merged_into", "revision", "speaker", "language"];
const SIGNS: [&str; 4] = ["segment_id", "flags", "edited", "words_sha256"];
const REVISION: [&str; 9] = ["rev", "text", "speaker", "source", "action", "author", "at", "reason", "other_readings"];
const STATEMENT: [&str; 25] = [
    "id",
    "status",
    "version",
    "language",
    "template",
    "supplementary_to",
    "created_at",
    "created_by",
    "last_edited_by",
    "returned_reason",
    "content_sha256",
    "sha256",
    "lock_signature",
    "locked_at",
    "locked_by",
    "versions",
    "readbacks",
    "interpreter_dropped",
    "speaker_confirmations",
    "marks_removed",
    "speaker_named",
    "signatures",
    "signed_without_handover",
    "sent_back",
    "document",
];
const WARNING: [&str; 8] = ["id", "rendition_id", "code", "serious", "params", "acknowledged_by", "acknowledged_at", "note"];
const CALL: [&str; 24] = [
    "id",
    "purpose",
    "provider",
    "host",
    "model",
    "prompt_id",
    "prompt_version",
    "prompt_sha256",
    "input_sha256",
    "request_sha256",
    "output_sha256",
    "input_tokens",
    "output_tokens",
    "audio_ms",
    "latency_ms",
    "attempts",
    "status",
    "error_code",
    "policy_decision",
    "policy_reason",
    "classification",
    "requested_by",
    "job_id",
    "created_at",
];

pub fn marks(mac: &dyn Fn(&str) -> String, papers: &Papers) -> Marks {
    let Papers { item, history, statements, warnings, calls } = papers;
    let mut out = Marks::new();
    let mut add = |name: String, record: Value| out.extend([mark(mac, name, &record)]);
    if item.is_object() {
        add("item".into(), json!([item["status"] == "certified", pick(item, &ITEM)]));
        add("speakers".into(), json!([item["speakers"], item["speaker_changes"]]));
    }
    for c in list(&item["certifications"]) {
        add(format!("certificate:{}", c["id"].as_str().unwrap_or("")), pick(c, &CERTIFICATE));
    }
    if !item["picture_history"].is_null() {
        add("pictures".into(), item["picture_history"].clone());
    }
    let mut all: Vec<Value> = list(&warnings["warnings"]).iter().map(|w| pick(w, &WARNING)).collect();
    if !all.is_empty() {
        all.sort_by(|a, b| a[0].as_str().cmp(&b[0].as_str()));
        add("warnings".into(), all.into());
    }
    let mut passes: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    let mut signs: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    for s in list(&history["segments"]) {
        signs.entry(s["pass"].as_i64().unwrap_or(0)).or_default().push(pick(s, &SIGNS));
        let revision = |r: &Value| json!([pick(r, &REVISION), r["model_call"]["id"], r["second_model_call"]["id"]]);
        let revisions: Vec<Value> = list(&s["revisions"]).iter().map(revision).collect();
        passes.entry(s["pass"].as_i64().unwrap_or(0)).or_default().push(json!([pick(s, &SEGMENT), revisions]));
    }
    for (pass, segments) in passes {
        add(format!("pass:{pass}"), segments.into());
    }
    for (pass, segments) in signs {
        add(format!("signs:{pass}"), segments.into());
    }
    for s in list(&statements["statements"]) {
        add(format!("statement:{}", s["id"].as_str().unwrap_or("")), pick(s, &STATEMENT));
    }
    for c in list(&calls["calls"]) {
        add(
            format!("call:{}", c["id"].as_str().unwrap_or("")),
            if c["masking"].is_null() { pick(c, &CALL) } else { json!([pick(c, &CALL), c["masking"]]) },
        );
    }
    out
}

/// What people call the record of this name, and many of its kind.
fn called(name: &str) -> (String, &'static str) {
    let (kind, id) = name.split_once(':').unwrap_or((name, ""));
    match kind {
        "item" => ("The record of the item".into(), "record of the item"),
        "speakers" => ("The record of the speakers".into(), "record of the speakers"),
        "pictures" => ("The picture history".into(), "picture history"),
        "warnings" => ("The list of warnings".into(), "list of warnings"),
        "certificate" => (format!("The certificate {id}"), "certificates"),
        "pass" => (format!("Pass {id} of the transcript with its revisions"), "passes of the transcript"),
        "signs" => (format!("The list of flags and word times of pass {id} of the transcript"), "flags and word times of the transcript"),
        "statement" => (format!("The statement {id}"), "statements"),
        "call" => (format!("The model call {id}"), "model calls"),
        "rendition" => (format!("The rendition {id}"), "translations and summaries"),
        _ => (format!("The record {name}"), "records"),
    }
}

#[derive(Default)]
pub struct Found {
    pub problems: Vec<String>,
    /// Kinds of records about which the log does not say enough, because they are from an earlier version of Echoes. The
    /// checkers find the same and call them by the same names.
    pub not_checked: Vec<String>,
}
impl Found {
    fn unknown(&mut self, kind: &str) {
        if !self.not_checked.iter().any(|n| n == kind) {
            self.not_checked.push(kind.into());
        }
    }
}
/// Everything in which the records and the log contradict each other, and what cannot be checked. `transcript` is the text as
/// it is now, `signed` checks a signature of this installation, and `rendition` is one that a paper shows.
pub fn reconcile(
    mac: &dyn Fn(&str) -> String,
    papers: &Papers,
    log: &[Entry],
    transcript: &str,
    signed: &dyn Fn(&str, &str) -> bool,
    rendition: Option<(String, Option<String>)>,
) -> Found {
    let mut have = marks(mac, papers);
    let asked = rendition.as_ref().map(|r| r.0.clone());
    have.extend(rendition.and_then(|(name, mark)| Some((name, mark?))));
    let compared = compare(&papers.item, &have, log, asked.as_deref());
    let mut found = said_in_words(&papers.item, &papers.warnings, &papers.statements, log, &sha256_hex(transcript.as_bytes()), signed);
    found.problems.extend(compared.problems);
    compared.not_checked.iter().for_each(|kind| found.unknown(kind));
    found
}
/// Holds the marks of the records against those in the log, in both directions. Renditions are not in a pack, so only the
/// one that is asked for is looked at.
fn compare(item: &Value, have: &Marks, log: &[Entry], rendition: Option<&str>) -> Found {
    let known = |e: &&Entry| e.detail[FIELD]["form"] == FORM;
    // From its first entry on, every record of the item is in the log, of the kinds that were known then.
    let created = log.iter().find(|e| e.action == "item.created").filter(known);
    let whole = |name: &str| {
        let kind = name.split(':').next().unwrap_or("");
        created.is_some_and(|e| !LATER.contains(&kind) || list(&e.detail[FIELD]["also"]).iter().any(|k| k == kind))
    };
    let mut last: BTreeMap<&str, &Value> = BTreeMap::new();
    let mut broken: BTreeSet<&str> = BTreeSet::new();
    for e in log.iter().filter(known) {
        for (name, both) in e.detail[FIELD]["marks"].as_object().into_iter().flatten() {
            let as_before = match last.get(name.as_str()) {
                Some(mark) => **mark == both[0],
                None => !whole(name) || both[0].is_null(),
            };
            if !as_before {
                broken.insert(name);
            }
            last.insert(name, &both[1]);
        }
    }
    let mut found = Found::default();
    let told = |field: &str| {
        let told = log.iter().rev().filter(|e| ["item.created", "item.stored"].contains(&e.action.as_str()));
        told.map(|e| &e.detail[field]).find(|v| !v.is_null() && *v != "")
    };
    if ["sha256", "size"].iter().any(|f| told(f).is_some_and(|v| *v != item[*f])) {
        found.problems.push("The original file is not the one that the audit log names.".into());
    }
    let names: BTreeSet<&str> = have.keys().map(String::as_str).chain(last.keys().copied()).collect();
    for name in names.into_iter().filter(|n| !n.starts_with("rendition:") || Some(*n) == rendition) {
        let (what, many) = called(name);
        let logged = last.get(name).map(|v| v.as_str());
        match (have.get(name).map(String::as_str), logged) {
            (Some(_), None) if !whole(name) => found.unknown(many),
            (Some(_), None | Some(None)) => found.problems.push(format!("{what} is not in the audit log.")),
            (None, Some(Some(_))) => found.problems.push(format!("{what} is missing. The audit log names it.")),
            (Some(mark), Some(Some(told))) if mark != told => {
                found.problems.push(format!("{what} is not what the audit log says it was after its last change."));
            }
            _ if broken.contains(name) => found.problems.push(format!("{what} was changed between two entries of the audit log.")),
            _ => {}
        }
    }
    found
}

pub struct Entry {
    pub actor: String,
    pub action: String,
    pub detail: Value,
}
impl Entry {
    pub fn by(&self) -> &str {
        self.actor.split_once(':').map_or("", |(_, id)| id)
    }
}

/// The same number is the same, however it was written.
fn plain(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(list) => list.iter().map(plain).collect(),
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), plain(v))).collect(),
        other => other.clone(),
    }
}
/// The rows in one order, whatever order they came in.
fn bag(rows: impl IntoIterator<Item = Value>) -> Vec<String> {
    let mut out: Vec<String> = rows.into_iter().map(|r| canonical(&plain(&r))).collect();
    out.sort();
    out
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn sorted(v: &Value) -> Value {
    json!(list(v).iter().filter_map(Value::as_str).collect::<BTreeSet<_>>())
}

/// In what the records differ from what each entry says in so many words, in sentences for people. Nothing in them is content.
fn said_in_words(
    item: &Value,
    warnings: &Value,
    statements: &Value,
    log: &[Entry],
    transcript: &str,
    signed: &dyn Fn(&str, &str) -> bool,
) -> Found {
    let (mut out, mut found) = (vec![], Found::default());
    for c in list(&item["certifications"]) {
        // Certified before hashes were kept.
        let Some(sha) = c["transcript_sha256"].as_str() else { continue };
        if c["reopened_at"].is_null() && sha != transcript {
            out.push("The certificate is about another text than the present one.".into());
        }
        let at = c["certified_at"].as_str().unwrap_or("");
        let mut same = log.iter().filter(|e| e.action == "item.certified" && e.detail["transcript_sha256"] == sha).peekable();
        if same.peek().is_none() {
            out.push(format!("The audit log does not hold the certificate of {at}."));
        } else if !same.any(|e| plain(&e.detail["open_marks"]) == plain(&c["open_marks"])) {
            out.push(format!("The audit log names another number of words in dispute for the certificate of {at}."));
        }
    }
    let created = log.iter().find(|e| e.action == "item.created").map_or(&Value::Null, |e| &e.detail["capture"]);
    if !capture_fits(created, item) {
        out.push("The report of the recording device is not the one that the audit log names.".into());
    }
    if created.is_object() && created["sha256"].is_null() {
        found.unknown("times in the report of the recording device");
    }
    let codes = warnings_that_differ(created, list(&warnings["warnings"]), log, &mut found);
    if !codes.is_empty() {
        let codes = codes.into_iter().collect::<Vec<_>>().join(", ");
        out.push(format!("The warnings about the source are not the ones that the audit log names: {codes}."));
    }
    for w in list(&warnings["warnings"]) {
        if !acknowledged_as_logged(w, log, &mut found) {
            let code = w["code"].as_str().unwrap_or("");
            out.push(format!("The acknowledgement of the warning {code} is not the one that the audit log names."));
        }
    }
    let mut locked = vec![];
    for s in list(&statements["statements"]) {
        let id = s["id"].as_str().unwrap_or("");
        let back: Vec<&Entry> = log.iter().filter(|e| e.action == "statement.returned" && e.detail["statement_id"] == s["id"]).collect();
        if !sent_back_fits(s, &back) {
            out.push(format!("The versions of the statement {id} that were sent back are not the ones that the audit log names."));
        }
        let mut differ = |what: &str| out.push(format!("The {what} of the statement {id} are not the ones that the audit log names."));
        let of = |action: &str| log.iter().filter(|e| e.action == action && e.detail["statement_id"] == s["id"]).collect::<Vec<_>>();
        if s["status"] == "locked" && s["document"].is_string() {
            let (document, sha) = (s["document"].as_str().unwrap_or(""), s["sha256"].as_str().unwrap_or(""));
            if s["lock_valid"] == false || sha256_hex(document.as_bytes()) != sha {
                locked.push(format!("The locked statement {id} was changed."));
            }
            if !signed(&lock_message(id, sha), s["lock_signature"].as_str().unwrap_or("")) {
                locked.push(format!("The signature of the locked statement {id} is wrong."));
            }
            if !of("statement.locked").iter().any(|e| e.detail["sha256"] == s["sha256"]) {
                locked.push(format!("The audit log does not hold the lock of the statement {id}."));
            }
        }
        if !readbacks_fit(s, &of("statement.read_back"), &mut found) {
            differ("read-backs");
        }
        if !signatures_fit(s, &of("statement.signed")) {
            differ("signatures");
        }
        if !confirmations_fit(s, &of("statement.speaker_confirmed")) {
            differ("speaker confirmations");
        }
        let kept = list(&s["marks_removed"]).iter().map(|m| {
            json!([m["version"], m["block_id"], m["how"], m["by"]["id"], sorted(&m["segment_ids"]), sorted(&m["moved_to"]), m["confirmed"]])
        });
        let named = of("statement.speaker_mark_removed").into_iter().map(|e| {
            let d = &e.detail;
            json!([d["version"], d["block_id"], d["how"], e.by(), sorted(&d["segment_ids"]), sorted(&d["moved_to"]), d["confirmed"]])
        });
        if bag(kept) != bag(named) {
            differ("removed speaker marks");
        }
        let kept = list(&s["speaker_named"])
            .iter()
            .map(|n| json!([n["version"], n["segment_id"], sorted(&n["block_ids"]), n["speaker"], n["by"]["id"]]));
        let named = of("statement.speaker_named").into_iter().map(|e| {
            let d = &e.detail;
            json!([d["version"], d["segment_id"], sorted(&d["block_ids"]), d["speaker"], e.by()])
        });
        if bag(kept) != bag(named) {
            differ("speaker names");
        }
    }
    out.extend(locked);
    found.problems = out;
    found
}

fn capture_fits(told: &Value, item: &Value) -> bool {
    let have = &item["capture"];
    if told.is_null() || have.is_null() {
        return told.is_null() == have.is_null();
    }
    let mut reasons: BTreeMap<&str, i64> = BTreeMap::new();
    for m in list(&have["missing"]) {
        *reasons.entry(m["reason"].as_str().unwrap_or("")).or_default() += 1;
    }
    let counts = json!([have["ended_by"], have["reason"], list(&have["missing"]).len(), reasons]);
    if plain(&counts) != plain(&json!([told["ended_by"], told["reason"], told["missing"], told["missing_reasons"]])) {
        return false;
    }
    let Some(sha) = told["sha256"].as_str() else { return true };
    let document = item["capture_document"].as_str().unwrap_or("");
    let kept = serde_json::from_str::<Value>(document).unwrap_or_default();
    let fields = |c: &Value| {
        let missing: Vec<Value> = list(&c["missing"]).iter().map(|m| json!([m["start_ms"], m["end_ms"], m["reason"]])).collect();
        plain(&json!([c["started_at"], c["ended_at"], c["ended_by"], c["reason"], c["paused_ms"], missing]))
    };
    sha256_hex(document.as_bytes()) == sha && fields(&kept["capture"]) == fields(have)
}

/// The codes of the warnings that are there and not in the log, or the other way round.
fn warnings_that_differ(created: &Value, have: &[Value], log: &[Entry], found: &mut Found) -> BTreeSet<String> {
    let mut expected: Vec<(Value, &Value)> =
        log.iter().filter(|e| e.action == "item.warning_raised").map(|e| (Value::Null, &e.detail)).collect();
    let mut have: Vec<&Value> = have.iter().collect();
    let mut differ = BTreeSet::new();
    // Before warnings about the source were logged by themselves, the report of the device was.
    const INTERRUPTED: &str = "recording_interrupted";
    let interrupted = created["ended_by"] == "itself" || created["missing"].as_i64().unwrap_or(0) > 0;
    if interrupted && created["sha256"].is_null() {
        let same = |w: &Value| {
            let p = &w["params"];
            w["code"] == INTERRUPTED
                && w["rendition_id"].is_null()
                && p["missing"] == created["missing"]
                && p["ended_by_itself"] == (created["ended_by"] == "itself")
        };
        match have.iter().position(|w| same(w)) {
            Some(at) => drop(have.remove(at)),
            None => drop(differ.insert(INTERRUPTED.to_owned())),
        }
    }
    // Only the last pass counts, and for each translated file the job that made it.
    let mut last: BTreeMap<String, (Value, &Value)> = BTreeMap::new();
    for e in log.iter().filter(|e| e.action == "item.processed" || e.action == "rendition.created") {
        let subject = if e.action == "item.processed" { Value::Null } else { e.detail["rendition_id"].clone() };
        last.insert(subject.as_str().unwrap_or("").to_owned(), (subject, &e.detail["warnings"]));
    }
    for (subject, warnings) in last.values() {
        match warnings.as_array() {
            Some(all) => expected.extend(all.iter().map(|w| (subject.clone(), w))),
            // Not written down by an earlier version. Nothing can be said about them, except about those of the source.
            None => {
                let before = have.len();
                have.retain(|w| w["rendition_id"] != *subject || expected.iter().any(|(_, d)| d["warning_id"] == w["id"]));
                if have.len() < before {
                    found.unknown("warnings of the last pass");
                }
            }
        }
    }
    let ids: BTreeSet<&str> = expected.iter().filter_map(|(_, d)| d["warning_id"].as_str()).collect();
    let row = |subject: &Value, id: &Value, w: &Value| {
        let id = id.as_str().filter(|id| ids.contains(id));
        (canonical(&plain(&json!([subject, id, w["code"], w["serious"], w["params"]]))), w["code"].as_str().unwrap_or("").to_owned())
    };
    let mut count: BTreeMap<(String, String), i64> = BTreeMap::new();
    for (subject, d) in &expected {
        *count.entry(row(subject, &d["warning_id"], d)).or_default() += 1;
    }
    for w in have {
        *count.entry(row(&w["rendition_id"], &w["id"], w)).or_default() -= 1;
    }
    differ.extend(count.into_iter().filter(|(_, n)| *n != 0).map(|((_, code), _)| code));
    differ
}

/// Whether `shown` is what the record says whose hash the log holds. True when the log holds none.
fn recorded(sha: &Value, record: &Value, shown: &[(&str, &Value)]) -> bool {
    let Some(sha) = sha.as_str() else { return true };
    let text = record.as_str().unwrap_or("");
    let kept = serde_json::from_str::<Value>(text).unwrap_or_default();
    sha256_hex(text.as_bytes()) == sha && shown.iter().all(|(name, v)| plain(&kept[*name]) == plain(v))
}
fn acknowledged_as_logged(w: &Value, log: &[Entry], found: &mut Found) -> bool {
    let entry = log.iter().rfind(|e| e.action == "item.warning_acknowledged" && e.detail["warning_id"] == w["id"]);
    match (entry, w["acknowledged_at"].is_null()) {
        (None, open) => open,
        (Some(_), true) => false,
        (Some(e), false) => {
            let by = &w["acknowledged_by"]["id"];
            let shown = [("warning_id", &w["id"]), ("note", &w["note"]), ("at", &w["acknowledged_at"]), ("by", by)];
            if by == e.by() && e.detail["record_sha256"].is_null() {
                found.unknown("notes and times of the acknowledgements");
            }
            by == e.by() && recorded(&e.detail["record_sha256"], &w["record"], &shown)
        }
    }
}

fn sent_back_fits(s: &Value, log: &[&Entry]) -> bool {
    let kept = list(&s["sent_back"]).iter().filter(|b| !b["code"].is_null()).map(|b| {
        let roles: Vec<&Value> = list(&b["signatures"]).iter().map(|x| &x["signer_role"]).collect();
        json!([b["version"], b["content_sha256"], b["code"], b["signer"], roles, b["by"]["id"]])
    });
    let named = log.iter().filter(|e| e.detail["sent_back"].is_object()).map(|e| {
        let n = &e.detail["sent_back"];
        json!([n["version"], n["content_sha256"], n["code"], n["signer"], n["signed"], e.by()])
    });
    bag(kept) == bag(named)
}

/// Whether every signature is the one that the log names, and there is none more or less. Earlier versions of Echoes wrote
/// handed_over into the log only when it was true, and before that not at all.
fn signatures_fit(s: &Value, log: &[&Entry]) -> bool {
    let versions: Vec<(&Value, &Value)> =
        list(&s["sent_back"]).iter().map(|b| (&b["version"], &b["signatures"])).chain([(&s["version"], &s["signatures"])]).collect();
    let kept: Vec<(&Value, &Value)> = versions.iter().flat_map(|(v, all)| list(all).iter().map(move |g| (*v, g))).collect();
    let as_logged = |(version, g): &(&Value, &Value)| {
        let Some(e) = log.iter().find(|e| e.detail["signature_id"] == g["id"]) else { return false };
        let handed_over = match (&e.detail["handed_over"], &g["handed_over"]) {
            (Value::Null, shown) => *shown != true,
            (Value::Bool(true), shown) => *shown != false,
            (told, shown) => told == shown,
        };
        let same = [("version", *version), ("signer_role", &g["signer_role"]), ("method", &g["method"])];
        handed_over && e.by() == g["recorded_by"]["id"] && same.iter().all(|(field, v)| plain(&e.detail[*field]) == plain(v))
    };
    let there = |e: &&&Entry| kept.iter().any(|(_, g)| g["id"] == e.detail["signature_id"]);
    let expected = log.iter().filter(|e| versions.iter().any(|(v, _)| **v == e.detail["version"]));
    let without = signed_without_handover(s["version"].as_i64().unwrap_or(0) as i32, list(&s["signatures"]), list(&s["sent_back"]));
    kept.iter().all(as_logged)
        && expected.clone().count() == expected.filter(there).count()
        && json!(without) == s["signed_without_handover"]
}

const READ: [&str; 7] = ["language", "method", "interpreter_name", "corrections", "confirmed", "at", "by"];
fn readbacks_fit(s: &Value, log: &[&Entry], found: &mut Found) -> bool {
    let all = list(&s["readbacks"]);
    let kept = all.iter().map(|r| json!([r["version"], r["method"], r["language"], list(&r["corrections"]).len(), r["by"]["id"]]));
    let named = log.iter().map(|e| {
        let d = &e.detail;
        json!([d["version"], d["method"], d["language"], d["corrections"], e.by()])
    });
    if bag(kept) != bag(named) {
        return false;
    }
    for e in log {
        if e.detail["record_sha256"].is_null() {
            found.unknown("details of the read-backs");
            continue;
        }
        let Some(r) = all.iter().find(|r| r["id"] == e.detail["readback_id"]) else { return false };
        let mut shown: Vec<(&str, &Value)> = READ.iter().filter(|f| **f != "by").map(|f| (*f, &r[*f])).collect();
        shown.extend([("id", &r["id"]), ("statement_id", &s["id"]), ("version", &r["version"]), ("by", &r["by"]["id"])]);
        if !recorded(&e.detail["record_sha256"], &r["record"], &shown) {
            return false;
        }
    }
    let last = |version: &Value| all.iter().rfind(|r| r["version"] == *version);
    let as_read = |shown: &Value, version: &Value| match last(version) {
        Some(r) => READ.iter().all(|f| shown[*f] == r[*f]),
        None => shown.is_null(),
    };
    let dropped: BTreeSet<i64> = match last(&s["version"]) {
        Some(now) if now["method"] != "interpreter" && !["draft", "in_review"].contains(&s["status"].as_str().unwrap_or("")) => all
            .iter()
            .filter(|r| r["method"] == "interpreter")
            .filter_map(|r| r["version"].as_i64())
            .filter(|v| Some(*v) < s["version"].as_i64())
            .collect(),
        _ => BTreeSet::new(),
    };
    list(&s["sent_back"]).iter().all(|b| as_read(&b["readback"], &b["version"])) && json!(dropped) == s["interpreter_dropped"]
}

fn confirmations_fit(s: &Value, log: &[&Entry]) -> bool {
    let kept: BTreeSet<String> = list(&s["speaker_confirmations"])
        .iter()
        .map(|c| canonical(&json!([c["version"], c["block_id"], c["how"], c["by"]["id"]])))
        .collect();
    let row = |e: &&Entry| canonical(&json!([e.detail["version"], e.detail["block_id"], e.detail["how"], e.by()]));
    let named: BTreeSet<String> = log.iter().map(row).collect();
    // Earlier versions also logged a part that was rewritten and had no link any more, which has no mark in the text.
    let certain: BTreeSet<String> = log.iter().filter(|e| e.detail["kept"] == true || e.detail["how"] != "rewritten").map(row).collect();
    kept.is_subset(&named) && certain.is_subset(&kept)
}
