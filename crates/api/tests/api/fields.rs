//! Every field that a paper for evidence prints or exports, held against fields.txt. See CONTRACT section 34.

use crate::common::*;
use crate::handover::signature;
use crate::marks::Case;
use crate::packs::{ask, deliver};
use crate::records::members;
use echoes_api::authz::ItemRow;
use echoes_api::content::ItemKey;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// An item with everything that a paper can say, one that was disposed of, and who may ask for them.
struct Full {
    c: Case,
    root: Person,
    translation: String,
    others: Vec<String>,
    disposed: String,
}
fn segment(at: i64, speaker: Option<&str>, text: &str, call: &Value) -> Value {
    let words: Vec<Value> = text
        .split(' ')
        .enumerate()
        .map(|(i, t)| {
            let mut w = json!({"t": t, "s": at + i as i64 * 100, "e": at + i as i64 * 100 + 90, "d": t == "bila"});
            if t == "bila" {
                (w["alt"], w["alt_from"]) = ("bilakah".into(), "second_model".into());
            }
            w
        })
        .collect();
    json!({"start_ms": at, "end_ms": at + 900, "speaker": speaker, "language": "ms", "text": text, "words": words, "flags": ["overlap"], "model_call_id": call})
}
impl Full {
    async fn new() -> Self {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        let second = site.admin_of(&root, &a, "second").await;
        let officer = &a.operator;
        let id = |v: &Value| v["id"].as_str().unwrap().to_owned();
        // Recorded with an interruption, transcribed with a warning, and settled.
        let item = crate::capture::send(&site, officer, crate::capture::start(&a, "one.wav", Some(crate::capture::interrupted()))).await;
        let path = format!("/items/{item}");
        let work = site.claim(&["ingest_media"]).await.unwrap();
        let call =
            work.transcribe(json!({"start_ms": 0, "duration_ms": 6000, "language_hints": [], "diarize": true, "pass": "primary"})).await;
        let call = call.1["model_call_id"].clone();
        let segments = json!([
            segment(0, Some("Speaker 1"), "bila anda bayar invois", &call),
            segment(1000, None, "Tidak pernah", &call),
            segment(2000, Some("Speaker 2"), "pada bulan Mac lalu", &call),
            segment(3000, None, "Mungkin esok", &call),
            segment(4000, None, "Saya lupa", &call),
        ]);
        let warnings = json!([{"code": "media_incomplete", "serious": true, "params": {"expected_ms": 9000, "decoded_ms": 6000}}]);
        let result = json!({"duration_ms": 6000, "languages": ["ms"], "warnings": warnings, "segments": segments});
        assert_eq!(work.result(result).await.0, 204);
        for w in a.viewer.get(&path).await.ok()["warnings"].as_array().unwrap() {
            officer.post(&format!("{path}/warnings/{}/acknowledge", id(w)), json!({"note": "Compared with the paper notes"})).await.ok();
        }
        let list = officer.get(&format!("{path}/segments")).await.ok()["items"].as_array().unwrap().clone();
        let edit = async |s: &Value, body: Value| officer.patch(&format!("/segments/{}", id(s)), body).await.ok();
        edit(&list[2], json!({"text": "pada bulan April lalu", "reason": "heard again", "expected_revision": 1})).await;
        let names = json!([{"label": "Speaker 1", "name": "Puan Lim", "role": "officer"}, {"label": "Speaker 2", "name": "Encik Ali", "role": "witness"}]);
        officer.put(&format!("{path}/speakers"), names).await.ok();

        // A statement by the model: one unknown part is confirmed, one loses its mark, and one gets a speaker.
        let templates = officer.get("/templates").await.ok();
        let template = templates["items"].as_array().unwrap().iter().find(|t| t["style"] == "qa").unwrap().clone();
        let new = json!({"template_id": template["id"], "language": "ms", "ai_draft": true});
        let locked = id(&officer.post(&format!("{path}/statements"), new).await.ok());
        let work = site.claim(&["statement_draft"]).await.unwrap();
        let ids: Vec<Value> = work.context["segments"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
        let part = |answer: &str, on: &Value| json!({"type": "qa", "question": "Bila?", "answer": answer, "segment_ids": [on]});
        let blocks = json!([
            part("Tidak pernah.", &ids[1]),
            part("Pada bulan April.", &ids[2]),
            part("Mungkin esok.", &ids[3]),
            part("Saya lupa.", &ids[4])
        ]);
        assert_eq!(
            work.result(json!({"blocks": blocks, "gaps": [{"question": "Who?", "why": "not said"}], "model_call_ids": []})).await.0,
            204
        );
        let at = format!("/statements/{locked}");
        let now = async || officer.get(&at).await.ok();
        let step = async |who: &Person, action: &str, mut body: Value| {
            body["expected_version"] = now().await["version"].clone();
            who.post(&format!("{at}/{action}"), body).await.ok()
        };
        let mut header = json!({});
        for f in template["header_fields"].as_array().unwrap() {
            header[f["key"].as_str().unwrap()] = "filled in".into();
        }
        let first = now().await;
        step(officer, "confirm-speaker", json!({"block_id": first["blocks"][0]["id"]})).await;
        let mut blocks = now().await["blocks"].clone();
        blocks[2]["answer"] = "Saksi menggeleng.".into();
        blocks[2]["segment_ids"] = json!([]);
        let version = now().await["version"].clone();
        officer.put(&at, json!({"header": header, "blocks": blocks, "expected_version": version})).await.ok();
        edit(&list[4], json!({"speaker": "Speaker 2", "expected_revision": 1})).await;
        // Read back through an interpreter with a correction, signed, refused, and gone through again.
        for method in ["interpreter", "officer_read"] {
            step(officer, "submit", json!({})).await;
            let v = now().await;
            let corrections = match method {
                "interpreter" => {
                    json!([{"block_id": v["blocks"][1]["id"], "before": v["blocks"][1]["answer"], "after": "Pada bulan Mei."}])
                }
                _ => json!([]),
            };
            let read = json!({"language": "ms", "method": method, "interpreter_name": if method == "interpreter" { json!("Puan Devi") } else { Value::Null },
                "corrections": corrections, "confirmed": true});
            step(officer, "readback", read).await;
            let version = now().await["version"].as_i64().unwrap();
            officer.post(&format!("{at}/sign"), signature("officer", version)).await.ok();
            if method == "interpreter" {
                step(officer, "return", json!({"code": "signer_refused", "signer": "witness", "reason": "he says that the date is wrong"}))
                    .await;
            } else {
                officer.sign(&locked, version, "witness").await;
            }
        }
        let another = json!({"template_id": template["id"], "language": "en"});
        officer.post(&format!("{path}/statements"), another).await.ok();
        step(&second, "lock", json!({})).await;
        // A further one that was sent back before anybody signed.
        let draft = id(&step(officer, "supplementary", json!({})).await);
        let path_of = format!("/statements/{draft}");
        let blocks = json!([{"id": "n1", "type": "para", "text": "Mungkin esok.", "segment_ids": [ids[3]]}]);
        officer.put(&path_of, json!({"header": header, "blocks": blocks, "expected_version": 1})).await.ok();
        officer.post(&format!("{path_of}/submit"), json!({"expected_version": 2})).await.ok();
        second.post(&format!("{path_of}/return"), json!({"reason": "one more date", "expected_version": 2})).await.ok();

        let mut made = vec![];
        for (kind, job) in [("translation", "translate"), ("summary", "summary"), ("extraction", "extraction")] {
            made.push(id(&officer.post(&format!("{path}/renditions"), json!({"kind": kind, "language": "en"})).await.ok()));
            let work = site.claim(&[job]).await.unwrap();
            // One call of a model that the rendition names.
            site.google.answer(200, google_text(&json!({"points": [], "entities": [], "gaps": []}).to_string()));
            let purpose = if kind == "extraction" { "extract" } else { "summary" };
            let ask = json!({"purpose": purpose, "input": {"language": "en", "segments": [{"id": "s1", "text": "bayar invois"}]}});
            let call = if kind == "translation" { Value::Null } else { work.call("generate", ask).await.1["model_call_id"].clone() };
            let lines: Vec<Value> = ids.iter().map(|s| json!({"segment_id": s, "text": "in March", "flags": ["overlap"]})).collect();
            let result = match kind {
                "translation" => json!({"segments": lines, "numbers_differ": [ids[1]]}),
                "summary" => json!({"points": [{"text": "About an invoice.", "segment_ids": [ids[0]]}], "model_call_ids": [call]}),
                _ => {
                    json!({"entities": [{"type": "date", "text": "April", "segment_ids": [ids[2]]}], "gaps": [{"question": "Who?", "why": "not said", "segment_ids": [ids[2]]}], "model_call_ids": [call]})
                }
            };
            let (status, v) = work.result(result).await;
            assert_eq!(status, 204, "{kind}: {v}");
        }
        let translation = made.remove(0);
        let line = format!("/renditions/{translation}/segments/{}", ids[0].as_str().unwrap());
        officer.patch(&line, json!({"text": "last March", "expected_revision": 1})).await.ok();

        a.admin.certify(&item).await.ok();
        a.admin.post(&format!("{path}/reopen"), json!({"reason": "a name is wrong"})).await.ok();
        let mut body = certify_body(&a.admin.get(&format!("{path}/segments")).await.ok());
        body["note"] = "read twice".into();
        a.admin.post(&format!("{path}/certify"), body).await.ok();

        let disposed = site.recording(officer, &a.workspace, "Two", "internal").await;
        let gone = format!("/items/{disposed}");
        a.admin.patch(&gone, json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
        let step = site.step_up(&a.admin).await;
        a.admin.post(&format!("{gone}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
        let c = Case { site, a, item, locked, draft };
        Self { c, root, translation, others: made, disposed }
    }

    /// The names of the papers that stand alone, and how they are asked for.
    fn alone(&self) -> Vec<(&'static str, &str, Value)> {
        let item = self.c.item.as_str();
        let mut out = vec![
            ("transcript", item, json!({"format": "pdf"})),
            ("statement", item, json!({"format": "pdf", "statement_id": self.c.locked})),
            ("statement", item, json!({"format": "pdf", "statement_id": self.c.draft})),
            ("section90a", item, json!({"format": "section90a_pdf"})),
            ("disposal", self.disposed.as_str(), json!({"format": "disposal_certificate"})),
        ];
        for r in [&self.translation].into_iter().chain(&self.others) {
            out.push(("rendition", item, json!({"format": "docx", "rendition_id": r})));
        }
        out
    }
    /// Why it is not made, otherwise.
    async fn context(&self, item: &str, body: Value) -> Result<Value, Value> {
        let asked = self.c.a.admin.post(&format!("/items/{item}/exports"), body).await;
        if asked.status != 200 {
            return Err(asked.json());
        }
        let job = asked.json()["id"].as_str().unwrap().to_owned();
        let work = self.c.site.claim(&["export"]).await;
        let v = self.c.a.admin.get(&format!("/jobs/{job}")).await.ok();
        self.c.site.sql("UPDATE jobs SET status = 'cancelled' WHERE status IN ('queued', 'running')").await;
        work.map(|w| w.context).ok_or(v["error"].clone())
    }
    /// The files that the server writes, and what the worker gets for the rest.
    async fn pack(&self) -> (Vec<(String, Value)>, Value) {
        let job = ask(&self.c.a.admin, &self.c.item).await;
        let work = self.c.site.claim(&["export"]).await.unwrap();
        assert_eq!(deliver(&work).await.0, 204);
        let pack = self.c.a.admin.get(&format!("/exports/{job}/file")).await.file();
        let files = members(&pack).into_iter().filter(|f| f.0.ends_with(".json") && f.0 != "transcript.json");
        (files.map(|(name, data)| (name, serde_json::from_slice(&data).unwrap())).collect(), work.context)
    }
    async fn report(&self, kind: &str, department: bool, more: Value) -> Value {
        let who = if department { &self.c.a.admin } else { &self.root };
        let mut ask = json!({"format": "json", "from": "2026-12-01", "to": "2027-12-31"});
        if department {
            ask["department_id"] = self.c.a.department.clone().into();
        }
        ask.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        loop {
            let r = who.post(&format!("/reports/{kind}/run"), ask.clone()).await;
            if r.status != 429 {
                r.ok();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        let run = who.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
        who.get(&format!("/reports/runs/{run}/file")).await.json()
    }
}

/// Objects whose names are data: the fields of a template, the numbers of a warning.
const FREE: [&str; 2] = ["header", "params"];
fn walk(v: &Value, at: String, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(map) if !map.is_empty() => {
            for (name, v) in map {
                let free = FREE.iter().any(|f| at == *f || at.ends_with(&format!(".{f}")));
                let name = if free { "*" } else { name.as_str() };
                walk(v, if at.is_empty() { name.into() } else { format!("{at}.{name}") }, out);
            }
        }
        Value::Array(list) if !list.is_empty() => list.iter().for_each(|v| walk(v, format!("{at}[]"), out)),
        _ => {
            out.insert(at);
        }
    }
}
/// Without places that are empty here and filled elsewhere.
fn paths(all: &[Value]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    all.iter().for_each(|v| walk(v, String::new(), &mut out));
    let below = |p: &str| out.iter().any(|q| q.strip_prefix(p).is_some_and(|rest| rest.starts_with(['.', '['])));
    out.iter().filter(|p| !below(p)).cloned().collect()
}
const REPORTS: [&str; 9] = [
    "usage_and_cost",
    "turnaround_and_backlog",
    "transcription_quality",
    "ai_register_and_use",
    "access_review",
    "audit_activity",
    "retention_and_disposal",
    "evidence_status",
    "security_events",
];
/// Every field of every paper. Those of a report are its figures and the columns of its tables.
async fn found(f: &Full) -> BTreeMap<String, BTreeSet<String>> {
    let mut papers: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (name, item, body) in f.alone() {
        papers.entry(name.into()).or_default().push(f.context(item, body).await.expect("nothing contradicts the log"));
    }
    let (files, context) = f.pack().await;
    papers.entry("pack".into()).or_default().push(context);
    for (name, v) in files {
        papers.entry(name).or_default().push(v);
    }
    let mut out: BTreeMap<String, BTreeSet<String>> = papers.into_iter().map(|(name, all)| (name, paths(&all))).collect();
    for kind in REPORTS {
        let mine = out.entry(format!("report {kind}")).or_default();
        for department in [true, false] {
            let mut v = f.report(kind, department, json!({})).await;
            for s in v["summary"].as_array().unwrap() {
                mine.insert(format!("figure: {}", s["label"].as_str().unwrap()));
            }
            for s in v["sections"].as_array().unwrap() {
                for c in s["columns"].as_array().unwrap() {
                    mine.insert(format!("{}: {}", s["title"].as_str().unwrap(), c["key"].as_str().unwrap()));
                }
            }
            for part in ["summary", "sections", "definitions"] {
                v.as_object_mut().unwrap().remove(part);
            }
            mine.extend(paths(&[v]).into_iter().map(|p| format!("head: {p}")));
        }
    }
    out
}

const LIST: &str = include_str!("fields.txt");
struct Line {
    papers: Vec<&'static str>,
    path: &'static str,
    source: &'static str,
    how: &'static str,
}
fn lines() -> Vec<Line> {
    let own = LIST.lines().filter(|l| !l.is_empty() && !l.starts_with('#'));
    own.map(|l| {
        let parts: Vec<&str> = l.split(" | ").map(str::trim).collect();
        let [papers, path, source, how] = parts[..] else { panic!("{l}: four parts are needed") };
        Line { papers: papers.split(", ").collect(), path, source, how }
    })
    .collect()
}
/// What a field can be held against. Everything else has to say why it is not.
const HOW: [&str; 8] = ["mark ", "log ", "certificate", "chains", "hash", "lock", "not compared: ", "as in the context"];
/// Papers as the worker writes them. What such a file takes over under the same name has its line at the paper it is made from.
const RENDERED: [&str; 3] = ["transcript.json", "sheet section90a", "sheet disposal"];

/// Calls the worker's own code: the JSON file of a context, or the rows that a sheet prints.
fn rendered(python: &str, context: &Value) -> Value {
    const CODE: &str = "
import json, sys, tempfile
from echoes_worker.render import certificates, ops
from echoes_worker.render.common import View
c = json.load(sys.stdin)
sheet = {'section90a_pdf': certificates.section90a, 'disposal_certificate': certificates.disposal}.get(c['format'])
if sheet:
    print(json.dumps([[p['title'], str(name), str(v)] for p in sheet(View(c))['parts'] for name, v in p.get('rows') or [] if v]))
else:
    with tempfile.NamedTemporaryFile() as f:
        ops.export(c, 'json', f.name)
        print(open(f.name, encoding='utf-8').read())
";
    let mut child = std::process::Command::new(python)
        .args(["-c", CODE])
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../workers"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), context.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}
/// The fields of a file of the worker that have no line in the list. One that is empty here may be filled in the list.
pub fn unlisted(file: &Value) -> Vec<String> {
    let of = ["transcript", "rendition", "pack", RENDERED[0]];
    let listed: BTreeSet<&str> = lines().iter().filter(|l| l.papers.iter().any(|p| of.contains(p))).map(|l| l.path).collect();
    let known = |p: &String| {
        listed.iter().any(|l| {
            let l = l.trim_start_matches("? ");
            l.strip_prefix(p.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
        })
    };
    paths(std::slice::from_ref(file)).into_iter().filter(|p| !known(p)).collect()
}

/// The files as the worker writes them: what they add to what they were given is on the list, and the rest is as given.
#[tokio::test]
async fn every_field_of_the_files_as_written_is_on_the_list() {
    let Ok(with) = std::env::var("ECHOES_TEST_WORKER") else {
        eprintln!("skipped: ECHOES_TEST_WORKER is not set");
        return;
    };
    let f = Full::new().await;
    let mut contexts = vec![];
    for (name, item, body) in f.alone() {
        if name != "statement" {
            contexts.push(f.context(item, body).await.unwrap());
        }
    }
    contexts.push(f.pack().await.1);
    let mut printed = BTreeSet::new();
    for c in &contexts {
        let out = rendered(&with, c);
        let sheet = match c["format"].as_str().unwrap() {
            "section90a_pdf" => RENDERED[1],
            "disposal_certificate" => RENDERED[2],
            _ => {
                let given = paths(std::slice::from_ref(c));
                for path in paths(std::slice::from_ref(&out)) {
                    if !given.contains(&path) {
                        printed.insert(format!("{} | {path}", RENDERED[0]));
                        continue;
                    }
                    let (mut a, mut b) = (vec![], vec![]);
                    values(c, &steps(&path), &mut a);
                    values(&out, &steps(&path), &mut b);
                    assert_eq!(a, b, "{path} is not what the server gave");
                }
                continue;
            }
        };
        for row in out.as_array().unwrap() {
            // A row about an interruption is called by its time.
            let name = Some(row[1].as_str().unwrap()).filter(|n| !n.starts_with(|c: char| c.is_ascii_digit())).unwrap_or("*");
            printed.insert(format!("{sheet} | {}: {name}", row[0].as_str().unwrap()));
        }
    }
    if let Ok(path) = std::env::var("ECHOES_FIELDS") {
        std::fs::write(path, printed.iter().map(|p| format!("{p}\n")).collect::<String>()).unwrap();
    }
    let mut listed = BTreeSet::new();
    for l in lines().iter().filter(|l| RENDERED.contains(&l.papers[0])) {
        assert!(l.papers.len() == 1 && (l.path.starts_with("? ") || listed.insert(format!("{} | {}", l.papers[0], l.path))), "{}", l.path);
        if l.how != "as in the context" {
            continue;
        }
        // Each field that it says it comes from has a line of its own.
        let from: &[&str] = match l.papers[0] {
            "transcript.json" => &["transcript", "rendition", "pack"],
            "sheet section90a" => &["section90a"],
            _ => &["disposal"],
        };
        for path in l.source.trim_matches(['(', ')']).split(", ") {
            let known = |o: &Line| o.papers.iter().any(|p| from.contains(p)) && o.path.starts_with(path);
            assert!(lines().iter().any(known), "{}: {path} is in no context", l.path);
        }
    }
    let (new, gone): (Vec<_>, Vec<_>) = (printed.difference(&listed).collect(), listed.difference(&printed).collect());
    assert!(new.is_empty() && gone.is_empty(), "not on the list: {new:#?}\non the list, but in no file: {gone:#?}");
    let extraction = contexts.iter().find(|c| c["rendition"]["kind"] == "extraction").unwrap();
    assert_eq!(rendered(&with, extraction)["rendition"]["entities"][0]["type"], "date");
}

/// Logs of earlier versions have no size of a pack. The report says for which pack it was compared.
#[tokio::test]
async fn a_report_says_which_sizes_were_compared() {
    let f = Full::new().await;
    f.pack().await;
    let site = &f.c.site;
    let pack = async || {
        let v = f.report("evidence_status", true, json!({})).await;
        let of = |title: &str| v["sections"].as_array().unwrap().iter().find(|s| s["title"] == title).cloned();
        (of("Evidence packs").unwrap()["rows"][0]["size_logged"].clone(), of("CONTRADICTIONS WITH THE AUDIT LOG").is_some())
    };
    let larger = "UPDATE blobs SET size = size + 1 WHERE mime = 'application/zip'";
    assert_eq!(pack().await, (json!(true), false));
    assert_eq!(f.c.while_changed(&["blobs"], larger, &pack).await, (json!(true), true));
    let own = format!("chain = '{}'", f.c.a.department);
    site.tamper(&format!("UPDATE audit_log SET detail = (detail::jsonb - 'size')::text WHERE {own} AND action = 'export.created'")).await;
    crate::chain::write_again(site, &own, |_| {}).await;
    assert_eq!(pack().await, (json!(false), false));
    assert_eq!(f.c.while_changed(&["blobs"], larger, &pack).await, (json!(false), false));
}

#[tokio::test]
async fn every_field_of_every_paper_is_on_the_list() {
    let f = Full::new().await;
    let all = found(&f).await;
    if let Ok(path) = std::env::var("ECHOES_FIELDS") {
        let text: String = all.iter().flat_map(|(paper, list)| list.iter().map(move |p| format!("{paper} | {p}\n"))).collect();
        std::fs::write(path, text).unwrap();
    }
    let mut listed = BTreeSet::new();
    for l in lines() {
        assert!(HOW.iter().any(|h| l.how.starts_with(h)), "{}: {}", l.path, l.how);
        // What is said to be compared has a source that the other test can change.
        assert!(
            !l.source.starts_with('(') || ["not compared: ", "hash", "as in the context"].iter().any(|h| l.how.starts_with(h)),
            "{}: {}",
            l.path,
            l.source
        );
        for paper in l.papers.iter().filter(|p| !RENDERED.contains(p)) {
            assert!(listed.insert(format!("{paper} | {}", l.path)), "{paper} | {} stands twice", l.path);
        }
    }
    let printed: BTreeSet<String> = all.iter().flat_map(|(paper, list)| list.iter().map(move |p| format!("{paper} | {p}"))).collect();
    // With a question mark: a field that only some records have, and none of those here.
    let rare: BTreeSet<String> = listed.iter().filter(|l| l.contains(" | ? ")).cloned().collect();
    let sure: BTreeSet<String> = listed.difference(&rare).cloned().collect();
    let (new, gone): (Vec<_>, Vec<_>) = (printed.difference(&sure).collect(), sure.difference(&printed).collect());
    assert!(new.is_empty() && gone.is_empty(), "not on the list: {new:#?}\non the list, but in no paper: {gone:#?}");
}

/// Changes one place of a JSON text: names with dots between them, [] for the elements of a list. False: there is no such place.
fn alter(v: &mut Value, path: &[&str]) -> bool {
    let Some((name, rest)) = path.split_first() else {
        *v = match v {
            Value::Bool(b) => json!(!*b),
            Value::Number(n) => json!(n.as_f64().unwrap() as i64 + 1000),
            Value::String(s) if s.parse::<uuid::Uuid>().is_ok() => NOBODY.into(),
            Value::String(s) => format!("{s}x").into(),
            Value::Array(list) => [&list[..], &["x".into()]].concat().into(),
            Value::Null => "x".into(),
            Value::Object(_) => return false,
        };
        return true;
    };
    match (v, *name) {
        (Value::Array(list), "[]") => list.iter_mut().any(|v| alter(v, rest)),
        (Value::Object(map), "*") => map.values_mut().any(|v| alter(v, rest)),
        (Value::Object(map), name) => map.get_mut(name).is_some_and(|v| alter(v, rest)),
        _ => false,
    }
}
const NOBODY: &str = "00000000-0000-4000-8000-000000000000";
/// The place that a sealed value is bound to.
fn row_of(table: &str) -> &'static str {
    match table {
        "segment_revisions" => "segment_id || ':' || revision",
        "statement_versions" => "statement_id || ':' || version",
        "speakers" => "item_id || ':' || label",
        "rendition_segments" => "rendition_id || ':' || segment_id",
        "rendition_line_revisions" => "rendition_id || ':' || segment_id || ':' || revision",
        _ => "id::text",
    }
}
impl Full {
    async fn key(&self) -> ItemKey {
        let mut conn = self.c.site.db.acquire().await.unwrap();
        ItemKey::by_id(&mut conn, &self.c.site.state, self.c.a.department.parse().unwrap(), self.c.item.parse().unwrap()).await.unwrap()
    }
    /// What somebody with the database, and for sealed values also with the key of the item, does to a source: a column, a
    /// place in the JSON of a column, "rows of" a table, or a column with what is put there.
    async fn change(&self, source: &str) -> (String, String) {
        if let Some(table) = source.strip_prefix("rows of ") {
            let last = format!("SELECT max(ctid) FROM {table} WHERE item_id = '{}'", self.c.item);
            return (table.into(), format!("DELETE FROM {table} WHERE ctid = ({last})"));
        }
        if let Some((column, value)) = source.split_once(" = ") {
            let (table, column) = column.split_once('.').unwrap();
            return (table.into(), format!("UPDATE {table} SET {column} = {value}"));
        }
        let (column, path) = source.split_once(' ').unwrap_or((source, ""));
        let (table, column) = column.split_once('.').unwrap_or_else(|| panic!("{source} is no column"));
        let of =
            format!("SELECT data_type::text FROM information_schema.columns WHERE table_name = '{table}' AND column_name = '{column}'");
        let value = match self.c.site.text(&of).await.as_str() {
            "boolean" => format!("NOT coalesce({column}, false)"),
            "smallint" | "integer" | "bigint" => format!("coalesce({column}, 0) + 1000"),
            "timestamp with time zone" => format!("coalesce({column}, now()) + interval '1 second'"),
            "uuid" => format!("'{}'", self.c.a.viewer.id),
            "text" => format!("coalesce({column}, '') || 'x'"),
            "ARRAY" => format!("array_append({column}, 'x')"),
            "jsonb" => {
                let sql = format!("SELECT {}, {column}::text FROM {table} WHERE {column} IS NOT NULL", row_of(table));
                let rows: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(&self.c.site.db).await.unwrap();
                let set = rows.into_iter().filter_map(|(row, text)| {
                    let mut v: Value = serde_json::from_str(&text).unwrap();
                    alter(&mut v, &steps(path))
                        .then(|| format!("UPDATE {table} SET {column} = $j${v}$j$ WHERE {} = '{row}';", row_of(table)))
                });
                return (table.into(), set.collect());
            }
            "bytea" => {
                let sql = format!("SELECT {}, {column} FROM {table} WHERE {column} IS NOT NULL", row_of(table));
                let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(&self.c.site.db).await.unwrap();
                let (key, name) = (self.key().await, column.strip_suffix("_sealed").unwrap());
                let mut set = String::new();
                for (row, sealed) in rows {
                    let Ok(Some(mut text)) = key.open(table, name, &row, &Some(sealed)) else { continue };
                    if path.is_empty() {
                        text.push('x');
                    } else {
                        let mut v: Value = serde_json::from_str(&text).unwrap();
                        if !alter(&mut v, &steps(path)) {
                            continue;
                        }
                        text = v.to_string();
                    }
                    let sealed = data_encoding::HEXLOWER.encode(&key.seal(table, name, &row, &text).unwrap());
                    set += &format!("UPDATE {table} SET {column} = '\\x{sealed}' WHERE {} = '{row}';", row_of(table));
                }
                return (table.into(), set);
            }
            other => panic!("{source}: no change is known for {other}"),
        };
        (table.into(), format!("UPDATE {table} SET {column} = {value}"))
    }

    /// The files of a pack that are made from the records, without packing them.
    async fn files(&self) -> BTreeMap<&'static str, Value> {
        let mut conn = self.c.site.db.acquire().await.unwrap();
        let row: ItemRow =
            sqlx::query_as("SELECT * FROM items WHERE id = $1::uuid").bind(&self.c.item).fetch_one(&mut *conn).await.unwrap();
        let key = self.key().await;
        let Ok(v) = echoes_api::records::examine(&mut conn, &self.c.site.state, &key, &row, &Value::Null, None).await else {
            return BTreeMap::new();
        };
        let transcript = serde_json::from_str(&v.transcript).unwrap();
        let p = v.papers;
        BTreeMap::from([
            ("item.json", p.item),
            ("statements.json", p.statements),
            ("revisions.json", p.history),
            ("model-calls.json", p.calls),
            ("warnings.json", p.warnings),
            ("transcript.canonical.json", transcript),
        ])
    }
    /// Whether nobody gets the paper as if nothing were wrong.
    async fn told(&self, paper: &str) -> bool {
        if let Some(kind) = paper.strip_prefix("report ") {
            let v = self.report(kind, true, json!({})).await;
            let words = ["CONTRADICTIONS WITH THE AUDIT LOG", "AN AUDIT LOG FAILED ITS CHECK"];
            return v["sections"].as_array().unwrap().iter().any(|s| words.iter().any(|w| s["title"] == *w));
        }
        let mut asked: Vec<_> = self.alone().into_iter().filter(|a| a.0 == paper).collect();
        if asked.is_empty() {
            asked = vec![("pack", self.c.item.as_str(), json!({"format": "evidence_pack"}))];
        }
        for (_, item, body) in asked {
            match self.context(item, body).await {
                Err(_) => return true,
                Ok(v) if v["record_check"]["problems"].as_array().is_some_and(|p| !p.is_empty()) => return true,
                Ok(v) if ["department", "platform"].iter().any(|log| v["audit_check"][log]["valid"] == false) => return true,
                Ok(_) => {}
            }
        }
        false
    }
}
fn steps(path: &str) -> Vec<&str> {
    path.split('.').flat_map(|p| [p.trim_end_matches("[]"), if p.ends_with("[]") { "[]" } else { "" }]).filter(|p| !p.is_empty()).collect()
}
/// All values at a place of a paper.
fn values(v: &Value, path: &[&str], out: &mut Vec<Value>) {
    let Some((name, rest)) = path.split_first() else { return out.push(v.clone()) };
    match (v, *name) {
        (Value::Array(list), "[]") => list.iter().for_each(|v| values(v, rest, out)),
        (Value::Object(map), "*") => map.values().for_each(|v| values(v, rest, out)),
        (Value::Object(map), name) => map.get(name).into_iter().for_each(|v| values(v, rest, out)),
        _ => {}
    }
}

/// Whoever writes in the database does not get a paper that says something else as if nothing had happened: each source that
/// the list calls compared is changed, one after the other, and every paper that has it is asked for.
#[tokio::test]
async fn every_source_that_is_compared_is_missed_by_no_paper() {
    let f = Full::new().await;
    // The reports have a pack to list, and the owner of a database is not held up by its rules about values.
    f.pack().await;
    let site = &f.c.site;
    site.sql(
        "DO $$ DECLARE c record; BEGIN FOR c IN SELECT conrelid::regclass AS t, conname FROM pg_constraint WHERE contype = 'c' AND connamespace = 'public'::regnamespace
         LOOP EXECUTE format('ALTER TABLE %s DROP CONSTRAINT %I', c.t, c.conname); END LOOP; END $$",
    )
    .await;
    let mut sources: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for l in lines().iter().filter(|l| !l.how.starts_with("not compared") && !l.source.starts_with('(') && !l.path.starts_with("? ")) {
        for source in l.source.split("; ") {
            sources.entry(source).or_default().extend(l.papers.iter().map(|p| (*p, l.path)));
        }
    }
    let before = f.files().await;
    let mut wrong = vec![];
    for (source, places) in &sources {
        let (table, sql) = f.change(source).await;
        if sql.is_empty() {
            wrong.push(format!("{source}: there is nothing to change"));
            continue;
        }
        let papers: BTreeSet<&str> = places.iter().map(|p| p.0).collect();
        // What is entered meanwhile must not stay behind in the other tables of the log.
        let tables =
            if table.starts_with("audit_") { vec!["audit_log", "audit_marks", "audit_checkpoints", "jobs"] } else { vec![table.as_str()] };
        let silent =
            f.c.while_changed(&tables, &sql, async || {
                // It is the source of the field at all.
                let after = f.files().await;
                for (paper, path) in places {
                    let (Some(a), Some(b)) = (before.get(paper), after.get(paper)) else { continue };
                    let (mut old, mut new) = (vec![], vec![]);
                    values(a, &steps(path), &mut old);
                    values(b, &steps(path), &mut new);
                    if old == new {
                        wrong.push(format!("{paper} | {path} does not come from {source}"));
                    }
                }
                let mut silent = vec![];
                let mut pack = None;
                for paper in papers {
                    let told = match (before.contains_key(paper) || paper == "pack", pack) {
                        (true, Some(told)) => told,
                        (of_pack, _) => {
                            let told = f.told(paper).await;
                            if of_pack {
                                pack = Some(told);
                            }
                            told
                        }
                    };
                    if !told {
                        silent.push(paper);
                    }
                }
                silent
            })
            .await;
        wrong.extend(silent.iter().map(|p| format!("{p}: {source} was changed and it says nothing")));
    }
    for paper in [
        "transcript",
        "statement",
        "section90a",
        "disposal",
        "rendition",
        "pack",
        "report evidence_status",
        "report retention_and_disposal",
    ] {
        assert!(!f.told(paper).await, "{paper}: everything was put back");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(sources.len() > 60, "{}", sources.len());
}

/// The log says when something was done. A row whose time was moved by less than what the comparison allows brings nothing into
/// a period and takes nothing out, and one that was moved further is named.
#[tokio::test]
async fn a_time_that_was_moved_moves_nothing_into_another_period() {
    let f = Full::new().await;
    f.pack().await;
    let site = &f.c.site;
    // 20 December 2026, ten seconds after midnight and ten seconds before it, in the time of the reports.
    let midnight: i64 = 1_797_696_000_000;
    let done = ["item.certified", "statement.locked", "item.disposed", "export.created"];
    let own = format!("chain = '{}'", f.c.a.department);
    let rows = |ms: i64| {
        let at = format!("to_timestamp({ms} / 1000.0)");
        format!(
            "UPDATE items SET certified_at = {at} WHERE certified_at IS NOT NULL; UPDATE statements SET locked_at = {at} WHERE locked_at IS NOT NULL;
             UPDATE disposals SET created_at = {at}; UPDATE jobs SET finished_at = {at} WHERE result_blob_id IS NOT NULL"
        )
    };
    // The number in the summary, how many are listed, their times, and whether a contradiction is named.
    let count = async |day: &str, department: bool| {
        let (mut listed, mut named) = (vec![], false);
        let mut figures = 0;
        for kind in ["evidence_status", "retention_and_disposal"] {
            let v = f.report(kind, department, json!({"from": day, "to": day})).await;
            for s in v["summary"].as_array().unwrap() {
                if ["Items certified", "Statements locked", "Evidence packs made", "Disposed of in the period"]
                    .iter()
                    .any(|l| s["label"] == *l)
                {
                    figures += s["value"].as_i64().unwrap();
                }
                named |= s["label"] == "Contradictions with the audit log" && s["value"] != 0;
            }
            for s in v["sections"].as_array().unwrap() {
                let title = s["title"].as_str().unwrap();
                if ["Certified items", "Locked statements", "Evidence packs", "Disposed of in the period"].contains(&title) {
                    listed.extend(s["rows"].as_array().unwrap().iter().map(|r| r["at"].as_str().unwrap_or("").to_owned()));
                }
            }
        }
        (figures, listed, named)
    };
    for (logged, day, other) in [(midnight + 10_000, "2026-12-20", "2026-12-19"), (midnight - 10_000, "2026-12-19", "2026-12-20")] {
        crate::chain::write_again(site, &own, |r| {
            if done.contains(&r.action.as_str()) {
                r.at_ms = logged;
            }
        })
        .await;
        let time = echoes_api::util::ms_to_text(logged);
        // As it was, moved over midnight, and to the other end of what is allowed.
        for moved in [logged, 2 * midnight - logged, logged + (midnight - logged).signum() * 50_000] {
            site.tamper(&rows(moved)).await;
            assert_eq!(count(day, true).await, (4, vec![time.clone(); 4], false), "{day}, moved to {moved}");
            assert_eq!(count(other, true).await, (0, vec![], false), "{other}, moved to {moved}");
        }
        assert_eq!((count(day, false).await.0, count(other, false).await.0), (4, 0), "of the whole system");
        // Two minutes are more than the entry can be late.
        site.tamper(&rows(logged + (midnight - logged).signum() * 120_000)).await;
        assert!(count(day, true).await.2 && count(other, true).await.2, "{day}: whoever looks at either day is told");
    }
}
