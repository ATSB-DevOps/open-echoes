//! The report of the recorder, warnings, acknowledgements, read-backs and speaker marks are held against the audit log: by
//! the server before it makes a pack, and by both checkers inside the pack. See CONTRACT section 31.

use crate::common::*;
use crate::packs::{ask, deliver};
use echoes_api::audit;
use echoes_api::record::{self, Entry, Papers};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};

const CAPTURE: &str = "The report of the recording device is not the one that the audit log names.";

/// A recording that was interrupted, and a statement on it that went through everything that leaves a trace.
struct Case {
    site: Site,
    a: Office,
    item: String,
    statement: String,
}
impl Case {
    async fn new() -> Self {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        let second = site.admin_of(&root, &a, "second").await;
        let officer = &a.operator;
        let capture = json!({"started_at": "2026-12-26T01:00:00Z", "ended_at": "2026-12-26T01:00:30Z", "ended_by": "itself", "reason": "microphone_lost",
            "missing": [{"start_ms": 1000, "end_ms": 5000, "reason": "storing_behind"}]});
        let item = crate::capture::send(&site, officer, crate::capture::start(&a, "one.wav", Some(capture))).await;
        let segment = |at: i64, speaker: Option<&str>, text: &str| json!({"start_ms": at, "end_ms": at + 900, "speaker": speaker, "language": "ms", "text": text, "words": [], "flags": []});
        let segments = json!([
            segment(0, Some("Speaker 1"), "Adakah anda bayar"),
            segment(1000, None, "Tidak pernah"),
            segment(2000, None, "Bukan saya"),
            segment(3000, None, "Entah"),
            segment(4000, Some("Speaker 2"), "Terima kasih")
        ]);
        let work = site.claim(&["ingest_media"]).await.unwrap();
        let warnings = json!([{"code": "low_audio", "params": {"at_ms": [1000, 2500.5]}}]);
        let result = json!({"duration_ms": 25_000, "languages": ["ms"], "segments": segments, "warnings": warnings});
        assert_eq!(work.result(result).await.0, 204);
        let list = a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"].clone();
        let templates = officer.get("/templates").await.ok();
        let template = templates["items"].as_array().unwrap().iter().find(|t| t["style"] == "qa").unwrap().clone();
        let s = officer.post(&format!("/items/{item}/statements"), json!({"template_id": template["id"], "language": "ms"})).await.ok();
        let statement = s["id"].as_str().unwrap().to_owned();
        let path = format!("/statements/{statement}");
        let mut header = json!({});
        for f in template["header_fields"].as_array().unwrap() {
            header[f["key"].as_str().unwrap()] = "filled in".into();
        }
        let block = |id: &str, answer: &str, at: usize| json!({"id": id, "type": "qa", "question": "Bila?", "answer": answer, "segment_ids": [list[at]["id"]]});
        let mut blocks = vec![block("b1", "Tidak pernah.", 1), block("b2", "Bukan saya.", 2), block("b3", "Entah.", 3)];
        officer.put(&path, json!({"header": header, "blocks": blocks, "expected_version": 1})).await.ok();
        officer.post(&format!("{path}/confirm-speaker"), json!({"block_id": "b1", "expected_version": 2})).await.ok();
        let named = json!({"speaker": "Speaker 2", "expected_revision": 1});
        officer.patch(&format!("/segments/{}", list[2]["id"].as_str().unwrap()), named).await.ok();
        blocks.pop();
        officer.put(&path, json!({"header": header, "blocks": blocks, "expected_version": 3})).await.ok();
        let step = async |who: &Person, action: &str, version: i64, mut body: Value| {
            body["expected_version"] = version.into();
            who.post(&format!("{path}/{action}"), body).await.ok()
        };
        let read = |method: &str| json!({"language": "ms", "method": method, "interpreter_name": "Puan Lim", "corrections": [], "confirmed": true});
        step(officer, "submit", 4, json!({})).await;
        step(officer, "readback", 4, read("interpreter")).await;
        officer.sign(&statement, 4, "officer").await;
        let refused = json!({"code": "signer_refused", "signer": "witness", "reason": "Encik Ali says the date is wrong"});
        step(officer, "return", 4, refused).await;
        step(officer, "submit", 5, json!({})).await;
        step(officer, "readback", 5, read("officer_read")).await;
        officer.sign(&statement, 5, "witness").await;
        officer.sign(&statement, 5, "officer").await;
        let v = step(&second, "lock", 5, json!({})).await;
        assert_eq!((&v["lock_valid"], &v["interpreter_dropped"]), (&json!(true), &json!([4])));
        let warning = officer.get(&format!("/items/{item}")).await.ok()["warnings"][0].clone();
        assert_eq!(warning["code"], "recording_interrupted");
        let ack = format!("/items/{item}/warnings/{}/acknowledge", warning["id"].as_str().unwrap());
        officer.post(&ack, json!({"note": "Puan Lim wrote it down"})).await.ok();
        Self { site, a, item, statement }
    }
    /// Has the server make a pack. The answer of the job when it did not.
    async fn pack(&self) -> Result<Vec<u8>, Value> {
        let job = ask(&self.a.admin, &self.item).await;
        assert_eq!(deliver(&self.site.claim(&["export"]).await.unwrap()).await.0, 204);
        let v = self.a.admin.get(&format!("/jobs/{job}")).await.ok();
        if v["status"] != "done" {
            return Err(v["error"].clone());
        }
        Ok(self.a.admin.get(&format!("/exports/{job}/file")).await.body.to_vec())
    }
}

const RECORDS: [&str; 6] = ["item.json", "warnings.json", "statements.json", "revisions.json", "model-calls.json", "audit.json"];
pub type Members = Vec<(String, Vec<u8>)>;
pub fn members(pack: &[u8]) -> Members {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(pack)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let (name, mut data) = (file.name().unwrap().into_owned(), vec![]);
            file.read_to_end(&mut data).unwrap();
            (name, data)
        })
        .collect()
}
/// The pack as Echoes would have signed it, had its records been others. `change` gets them by name.
fn signed_with(site: &Site, pack: &[u8], change: impl Fn(&mut BTreeMap<String, Value>)) -> (Vec<u8>, BTreeMap<String, Value>) {
    let mut files = members(pack);
    let mut records: BTreeMap<String, Value> =
        files.iter().filter(|f| RECORDS.contains(&f.0.as_str())).map(|f| (f.0.clone(), serde_json::from_slice(&f.1).unwrap())).collect();
    change(&mut records);
    let log = records.get_mut("audit.json").unwrap();
    let mut previous = log["start_prev_hash"].as_str().unwrap().to_owned();
    for e in log["entries"].as_array_mut().unwrap() {
        if e["action"].is_string() {
            let part = |f: &str| e[f].as_str().map_or(if e[f].is_null() { String::new() } else { e[f].to_string() }, str::to_owned);
            let parts = ["department_id", "actor", "action", "object_type", "object_id", "detail", "at_ms", "request_id"].map(part);
            e["body_hash"] = sha256(parts.join("\n").as_bytes()).into();
        }
        previous = audit::entry_hash(e["seq"].as_i64().unwrap(), &previous, e["body_hash"].as_str().unwrap());
    }
    let point = &mut log["checkpoint"];
    let message = format!(
        "echoes-checkpoint-v2\n{}\n{}\n{}\n{previous}\n{}\n{}\n{}",
        point["chain"].as_str().unwrap(),
        point["number"],
        point["seq"],
        point["entries"],
        point["prev_hash"].as_str().unwrap(),
        point["at_ms"]
    );
    (point["entry_hash"], point["signature"]) = (previous.into(), site.state.signing.sign(message.as_bytes()).into());
    for (name, data) in &mut files {
        if let Some(v) = records.get(name) {
            *data = serde_json::to_vec(v).unwrap();
        }
    }
    let sizes: BTreeMap<String, (usize, String)> = files.iter().map(|(n, d)| (n.clone(), (d.len(), sha256(d)))).collect();
    let manifest = &mut files.iter_mut().find(|f| f.0 == "manifest.json").unwrap().1;
    let mut v: Value = serde_json::from_slice(manifest).unwrap();
    if records["item.json"]["record_key"].is_null() {
        // From before there were marks, so nothing was held against them.
        v.as_object_mut().unwrap().remove("record_check");
    }
    for f in v["files"].as_array_mut().unwrap() {
        let (size, sha) = &sizes[f["path"].as_str().unwrap()];
        (f["size"], f["sha256"]) = (json!(size), json!(sha));
    }
    *manifest = serde_json::to_vec(&v).unwrap();
    let signature = site.state.signing.sign(manifest);
    files.iter_mut().find(|f| f.0 == "manifest.sig").unwrap().1 = signature.into_bytes();
    (zipped(files), records)
}
/// The same pack, signed again, without anything in it that says what the server found. What a checker then says it found by
/// itself.
pub fn without_findings(site: &Site, pack: &[u8]) -> Vec<u8> {
    let mut files = members(pack);
    let mut manifest: Value = Value::Null;
    for (name, data) in &mut files {
        let mut v: Value = match name.as_str() {
            "statements.json" | "manifest.json" => serde_json::from_slice(data).unwrap(),
            _ => continue,
        };
        for s in v["statements"].as_array_mut().into_iter().flatten().filter(|s| s["lock_valid"].is_boolean()) {
            s["lock_valid"] = true.into();
        }
        if name == "manifest.json" {
            let sound = json!({"valid": true, "problem": null, "broken_at": null});
            (v["audit_check"]["department"], v["audit_check"]["platform"]) = (sound.clone(), sound);
            (v["record_check"]["problems"], v["record_check"]["not_checked"]) = (json!([]), json!([]));
            manifest = v;
        } else {
            *data = serde_json::to_vec(&v).unwrap();
        }
    }
    for f in manifest["files"].as_array_mut().unwrap() {
        let data = &files.iter().find(|m| m.0 == f["path"].as_str().unwrap()).unwrap().1;
        (f["size"], f["sha256"]) = (json!(data.len()), sha256(data).into());
    }
    let text = serde_json::to_vec(&manifest).unwrap();
    let signature = site.state.signing.sign(&text);
    files.iter_mut().find(|f| f.0 == "manifest.json").unwrap().1 = text;
    files.iter_mut().find(|f| f.0 == "manifest.sig").unwrap().1 = signature.into_bytes();
    zipped(files)
}
pub fn zipped(files: Members) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, data) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[derive(Debug, PartialEq)]
pub struct Said {
    pub verdict: String,
    pub problems: Vec<String>,
    about: Vec<String>,
    /// The kinds of records that could not be checked, each in a sentence.
    unknown: Vec<String>,
    /// What is wrong with the audit logs, in both languages.
    pub log: Vec<String>,
    /// What could not be held against the log, in both languages.
    pub not_checked: Vec<String>,
    /// It has a line about the audit logs not having been checked, as older packs do.
    pub silent: bool,
}
impl Said {
    /// The kinds of records that could not be checked, by the names that the server uses, too.
    pub fn kinds(&self) -> Vec<String> {
        let name = |s: &String| s.strip_prefix("the ").unwrap().split_once(". ").unwrap().0.to_owned();
        let mut all: Vec<String> = self.unknown.iter().map(name).collect();
        all.sort();
        all
    }
}
const SILENT: &str = "This pack does not say whether the audit logs passed their check when it was made.";
pub fn python(site: &Site, zip: &std::path::Path) -> Said {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/verify.py");
    let out = std::process::Command::new("python3").arg("-B").arg(script).arg(zip).arg(site.state.signing.fingerprint()).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let after = |start: &str| text.lines().filter_map(|l| l.strip_prefix(start)).map(str::to_owned).collect::<Vec<_>>();
    let warned = "The pack says the following. Do not rely on it.";
    // Between the verdict and the facts, and not there when the text could not be read.
    let parts: Vec<_> = text.split("\n\n").collect();
    let about = if parts.len() > 2 { parts[1] } else { "" }.lines().filter(|l| *l != warned).map(str::to_owned).collect();
    let mut problems = after("PROBLEM: ");
    problems.sort();
    let unknown = after("Not checkable: ");
    let log = text.lines().filter(|l| l.starts_with("WARNING: ") || l.starts_with("AMARAN: ")).map(str::to_owned).collect();
    let verdict = after("VERDICT: ").remove(0);
    let code = match verdict.as_str() {
        "Complete, unchanged and signed by this Echoes" => 0,
        LOG_FAILED | RECORD_FAILED | "Changed or damaged" => 1,
        NOT_ALL => 4,
        v => panic!("{v}"),
    };
    assert_eq!(out.status.code(), Some(code), "{text}");
    // Both languages come first, before anything else that could be read as good news.
    assert_eq!(
        text.lines().nth(1).unwrap().starts_with("KEPUTUSAN: "),
        [LOG_FAILED, RECORD_FAILED, NOT_ALL].contains(&verdict.as_str()),
        "{text}"
    );
    let not_checked =
        text.lines().filter(|l| l.starts_with("NOT CHECKED: ") || l.starts_with("TIDAK DISEMAK: ")).map(str::to_owned).collect();
    Said { silent: text.lines().any(|l| l.starts_with(SILENT)), log, not_checked, verdict, problems, about, unknown }
}
pub const RECORD_FAILED: &str = "Unchanged since it was signed, but NOT confirmed: its records contradict the audit log";
pub const NOT_ALL: &str =
    "Genuine, but not fully checked: unchanged and signed by this Echoes, but the audit log does not say enough about some of its records";
pub const LOG_FAILED: &str = "Unchanged since it was signed, but NOT confirmed: the audit log that it comes from failed its check";
/// What the page in the pack says, without a browser around it.
pub fn page(site: &Site, zip: &std::path::Path) -> Said {
    let html = include_str!("../../assets/VERIFY.html");
    let code = html.split_once("<script>").unwrap().1.split_once("const verdict = document").unwrap().0;
    let run = format!(
        "{code}\ncheck(new Blob([require('fs').readFileSync(process.argv[2])]), process.argv[3], () => {{}}).then(r => console.log(JSON.stringify(r)));"
    );
    let script = site.dir.path().join("page.js");
    std::fs::write(&script, run).unwrap();
    let out =
        std::process::Command::new("node").arg(script).arg(zip).arg(site.state.signing.fingerprint()).output().expect("node runs the page");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let texts = |f: &str| v[f].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let mut problems = texts("problems");
    problems.sort();
    let unknown = texts("notes").iter().filter_map(|n| n.strip_prefix("Not checkable: ")).map(str::to_owned).collect();
    Said {
        verdict: v["verdict"].as_str().unwrap().into(),
        problems,
        about: texts("about"),
        unknown,
        log: texts("log"),
        not_checked: texts("unchecked"),
        silent: texts("notes").iter().any(|n| n.starts_with(SILENT)),
    }
}
fn server(site: &Site, records: &BTreeMap<String, Value>, transcript: &str) -> (Vec<String>, Vec<String>) {
    let log: Vec<Entry> = records["audit.json"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["object_type"] == "item" && e["object_id"] == records["item.json"]["id"])
        .map(|e| Entry {
            actor: e["actor"].as_str().unwrap().into(),
            action: e["action"].as_str().unwrap().into(),
            detail: serde_json::from_str(e["detail"].as_str().unwrap()).unwrap(),
        })
        .collect();
    let file = |name: &str| records[name].clone();
    let papers = Papers {
        item: file("item.json"),
        history: file("revisions.json"),
        statements: file("statements.json"),
        warnings: file("warnings.json"),
        calls: file("model-calls.json"),
    };
    let key = data_encoding::HEXLOWER.decode(papers.item["record_key"].as_str().unwrap_or("").as_bytes()).unwrap();
    let mac = |text: &str| echoes_api::crypto::hmac_sha256_hex(&key, text.as_bytes());
    let signed = |message: &str, signature: &str| site.state.signing.verify(message.as_bytes(), signature);
    let record::Found { mut problems, mut not_checked } = record::reconcile(&mac, &papers, &log, transcript, &signed, None);
    problems.sort();
    not_checked.sort();
    (problems, not_checked)
}
/// Without the marks, as an earlier version of Echoes left it.
fn unmarked(r: &mut BTreeMap<String, Value>) {
    for e in r.get_mut("audit.json").unwrap()["entries"].as_array_mut().unwrap() {
        if let Some(mut v) = e["detail"].as_str().map(|d| serde_json::from_str::<Value>(d).unwrap()) {
            v.as_object_mut().unwrap().remove("records");
            e["detail"] = v.to_string().into();
        }
    }
    r.get_mut("item.json").unwrap().as_object_mut().unwrap().remove("record_key");
}
/// What is said besides the marks.
fn in_words(problems: &[String]) -> Vec<String> {
    problems.iter().filter(|p| !p.ends_with("after its last change.")).cloned().collect()
}
/// All three have to find the same.
fn found(case: &Case, pack: &[u8], change: impl Fn(&mut BTreeMap<String, Value>)) -> Said {
    let (pack, records) = signed_with(&case.site, pack, change);
    let zip = case.site.dir.path().join("signed.zip");
    std::fs::write(&zip, pack).unwrap();
    let (a, b) = (python(&case.site, &zip), page(&case.site, &zip));
    assert_eq!(a, b);
    let transcript = members(&std::fs::read(&zip).unwrap()).into_iter().find(|f| f.0 == "transcript.canonical.json").unwrap().1;
    if !records["item.json"]["record_key"].is_null() {
        let (problems, not_checked) = server(&case.site, &records, std::str::from_utf8(&transcript).unwrap());
        assert_eq!((&a.problems, a.kinds()), (&problems, not_checked));
    }
    a
}
fn entry<'a>(r: &'a mut BTreeMap<String, Value>, action: &str) -> &'a mut Value {
    let list = r.get_mut("audit.json").unwrap()["entries"].as_array_mut().unwrap();
    list.iter_mut().find(|e| e["action"] == action).unwrap_or_else(|| panic!("no {action}"))
}
fn detail(r: &mut BTreeMap<String, Value>, action: &str, change: impl Fn(&mut Value)) {
    let e = entry(r, action);
    let mut v: Value = serde_json::from_str(e["detail"].as_str().unwrap()).unwrap();
    change(&mut v);
    e["detail"] = v.to_string().into();
}

#[tokio::test]
async fn the_checkers_and_the_server_find_what_the_log_does_not_say() {
    let case = Case::new().await;
    let pack = case.pack().await.unwrap();
    let id = &case.statement;
    let good = found(&case, &pack, |_| {});
    assert_eq!(
        (good.verdict.as_str(), good.problems.len(), good.unknown.len()),
        ("Complete, unchanged and signed by this Echoes", 0, 0),
        "{good:?}"
    );
    for line in [
        "The recording device reported: ended by itself (microphone_lost), places where sound is missing or silent: 1, about 4000 ms together (it can be missing in short pieces, spread over the time before each place). This is what the device says. Echoes did not measure it.",
        "READ BACK WITHOUT AN INTERPRETER, although an earlier version was read back through one: version 4.",
        "Nobody knew who said the words behind part b1 of it. operator-alpha confirmed it at 20",
        "operator-alpha named Speaker 2 at 20",
        "operator-alpha removed part b3 of it at 20",
    ] {
        assert!(good.about.iter().any(|l| l.starts_with(line)), "{line} is missing in {:#?}", good.about);
    }

    type Change = fn(&mut BTreeMap<String, Value>);
    fn s(r: &mut BTreeMap<String, Value>) -> &mut Value {
        &mut r.get_mut("statements.json").unwrap()["statements"][0]
    }
    fn w(r: &mut BTreeMap<String, Value>) -> &mut Value {
        &mut r.get_mut("warnings.json").unwrap()["warnings"]
    }
    fn i(r: &mut BTreeMap<String, Value>) -> &mut Value {
        r.get_mut("item.json").unwrap()
    }
    let warnings = |codes: &str| format!("The warnings about the source are not the ones that the audit log names: {codes}.");
    let ack = "The acknowledgement of the warning recording_interrupted is not the one that the audit log names.".to_owned();
    let of = |what: &str| format!("The {what} of the statement {id} are not the ones that the audit log names.");
    let back = format!("The versions of the statement {id} that were sent back are not the ones that the audit log names.");
    let cases: Vec<(&str, Change, String)> = vec![
        ("the capture is hidden", |r| i(r)["capture"] = Value::Null, CAPTURE.into()),
        ("nothing was missing", |r| i(r)["capture"]["missing"] = json!([]), CAPTURE.into()),
        ("it was missing elsewhere", |r| i(r)["capture"]["missing"][0]["start_ms"] = 2000.into(), CAPTURE.into()),
        ("another day", |r| i(r)["capture"]["started_at"] = "2025-12-26T01:00:00Z".into(), CAPTURE.into()),
        ("the document of the capture is gone", |r| i(r)["capture_document"] = Value::Null, CAPTURE.into()),
        ("the warning is deleted", |r| drop(w(r).as_array_mut().unwrap().remove(0)), warnings("recording_interrupted")),
        ("the warning of the worker is deleted", |r| drop(w(r).as_array_mut().unwrap().pop()), warnings("low_audio")),
        ("a warning says less", |r| w(r)[0]["params"]["missing_ms"] = 4.into(), warnings("recording_interrupted")),
        ("a warning is not serious", |r| w(r)[0]["serious"] = false.into(), warnings("recording_interrupted")),
        (
            "a warning nobody raised",
            |r| {
                let mut one = w(r)[1].clone();
                one["code"] = "media_damaged".into();
                w(r).as_array_mut().unwrap().push(one);
            },
            warnings("media_damaged"),
        ),
        (
            "the acknowledgement is gone",
            |r| (w(r)[0]["acknowledged_at"], w(r)[0]["acknowledged_by"], w(r)[0]["note"]) = (Value::Null, Value::Null, Value::Null),
            ack.clone(),
        ),
        ("another note", |r| w(r)[0]["note"] = "nothing to see".into(), ack.clone()),
        ("somebody else acknowledged it", |r| w(r)[0]["acknowledged_by"]["id"] = id_of_nobody(), ack.clone()),
        (
            "nobody has acknowledged this one",
            |r| {
                (w(r)[1]["acknowledged_at"], w(r)[1]["acknowledged_by"]) =
                    (w(r)[0]["acknowledged_at"].clone(), w(r)[0]["acknowledged_by"].clone())
            },
            ack.replace("recording_interrupted", "low_audio"),
        ),
        (
            "the interpreter of the version that went back",
            |r| {
                (s(r)["readbacks"][0]["method"], s(r)["sent_back"][0]["readback"]["method"]) =
                    (json!("officer_read"), json!("officer_read"))
            },
            of("read-backs"),
        ),
        (
            "only the copy with the version that went back",
            |r| s(r)["sent_back"][0]["readback"]["method"] = "officer_read".into(),
            of("read-backs"),
        ),
        (
            "the name of the interpreter",
            |r| {
                (s(r)["readbacks"][0]["interpreter_name"], s(r)["sent_back"][0]["readback"]["interpreter_name"]) =
                    (json!("Nobody"), json!("Nobody"))
            },
            of("read-backs"),
        ),
        ("a read-back is gone", |r| drop(s(r)["readbacks"].as_array_mut().unwrap().remove(0)), of("read-backs")),
        ("that an interpreter was dropped", |r| s(r)["interpreter_dropped"] = json!([]), of("read-backs")),
        ("who stood for the part", |r| s(r)["speaker_confirmations"] = json!([]), of("speaker confirmations")),
        ("somebody else stood for it", |r| s(r)["speaker_confirmations"][0]["by"]["id"] = id_of_nobody(), of("speaker confirmations")),
        ("the part that went", |r| s(r)["marks_removed"] = json!([]), of("removed speaker marks")),
        ("who took it out", |r| s(r)["marks_removed"][0]["by"]["id"] = id_of_nobody(), of("removed speaker marks")),
        ("who named the speaker", |r| s(r)["speaker_named"] = json!([]), of("speaker names")),
        ("the witness signed in the session of the officer", |r| s(r)["signatures"][0]["handed_over"] = false.into(), of("signatures")),
        ("the officer is said to have handed over", |r| s(r)["signatures"][1]["handed_over"] = true.into(), of("signatures")),
        ("nobody knows it any more", |r| s(r)["signatures"][1]["handed_over"] = Value::Null, of("signatures")),
        ("the witness was the interpreter", |r| s(r)["signatures"][0]["signer_role"] = "interpreter".into(), of("signatures")),
        ("the officer took nobody's signature", |r| s(r)["signatures"][0]["recorded_by"]["id"] = id_of_nobody(), of("signatures")),
        ("a signature is gone", |r| drop(s(r)["signatures"].as_array_mut().unwrap().pop()), of("signatures")),
        (
            "a signature that nobody gave",
            |r| {
                let mut one = s(r)["signatures"][0].clone();
                one["id"] = id_of_nobody();
                s(r)["signatures"].as_array_mut().unwrap().push(one);
            },
            of("signatures"),
        ),
        (
            "a list of its own",
            |r| {
                s(r)["signed_without_handover"] = json!([{"version": 5, "signature_id": id_of_nobody(), "signer_role": "witness", "signer_name": "x", "handed_over": false}])
            },
            of("signatures"),
        ),
        ("who sent it back", |r| s(r)["sent_back"][0]["by"]["id"] = id_of_nobody(), back.clone()),
    ];
    let said = found(&case, &pack, |r| s(r)["sent_back"][0]["signatures"] = json!([]));
    assert_eq!(in_words(&said.problems), [of("signatures"), back.clone()], "a signature of the version that went back");
    for (what, change, sentence) in cases {
        let said = found(&case, &pack, change);
        assert_eq!((said.verdict.as_str(), in_words(&said.problems)), (RECORD_FAILED, vec![sentence]), "{what}");
    }
}

#[tokio::test]
async fn both_checkers_name_signatures_without_a_handover() {
    let case = Case::new().await;
    let pack = case.pack().await.unwrap();
    // As an earlier version of Echoes would have left it: the log says nothing, and the first signature not even in the record.
    let earlier = |r: &mut BTreeMap<String, Value>| {
        unmarked(r);
        for e in r.get_mut("audit.json").unwrap()["entries"].as_array_mut().unwrap() {
            if e["action"] == "statement.signed" {
                let mut v: Value = serde_json::from_str(e["detail"].as_str().unwrap()).unwrap();
                v.as_object_mut().unwrap().remove("handed_over");
                e["detail"] = v.to_string().into();
            }
        }
        let s = &mut r.get_mut("statements.json").unwrap()["statements"][0];
        s["sent_back"][0]["signatures"][0]["handed_over"] = Value::Null;
        s["signatures"][0]["handed_over"] = false.into();
        s["signed_without_handover"] = json!([{"version": 5, "signature_id": s["signatures"][0]["id"], "signer_role": "witness", "signer_name": "Ali bin Abu", "handed_over": false}]);
    };
    let in_session = "SIGNED WITHOUT A HANDOVER: the signature of the witness (Ali bin Abu) under version 5 of it was given in the officer's own session. Only the officer says who signed.";
    let unknown = "Not known whether the witness (Ali bin Abu) signed version 5 of it on a device that had been handed over. It was not written down.";
    let of = |said: &Said| said.about.iter().filter(|l| *l == in_session || *l == unknown).cloned().collect::<Vec<_>>();
    assert!(of(&found(&case, &pack, |_| {})).is_empty());
    let said = found(&case, &pack, earlier);
    assert_eq!((said.problems.len(), of(&said)), (0, vec![in_session.to_owned()]), "{said:?}");
    let said = found(&case, &pack, |r| {
        earlier(r);
        let s = &mut r.get_mut("statements.json").unwrap()["statements"][0];
        (s["signatures"][0]["handed_over"], s["signed_without_handover"][0]["handed_over"]) = (Value::Null, Value::Null);
    });
    assert_eq!((said.problems.len(), of(&said)), (0, vec![unknown.to_owned()]), "{said:?}");
}
/// The lock names the statements that were left, and both checkers read it out.
#[tokio::test]
async fn both_checkers_name_the_statements_that_were_left() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let template = a.operator.get("/templates").await.ok()["items"][0]["id"].clone();
    let left = a.operator.post(&format!("/items/{item}/statements"), json!({"template_id": template, "language": "en"})).await.ok();
    let statement = crate::packs::locked_statement(&site, &root, &a, &item).await;
    let case = Case { site, a, item, statement };
    let said = found(&case, &case.pack().await.unwrap(), |_| {});
    let line =
        format!("When it was locked, ANOTHER STATEMENT of the same item was not: {} (draft, version 1).", left["id"].as_str().unwrap());
    assert_eq!((said.problems.len(), said.about.iter().filter(|l| **l == line).count()), (0, 1), "{said:?}");
}
fn id_of_nobody() -> Value {
    "00000000-0000-4000-8000-000000000000".into()
}

#[tokio::test]
async fn a_pack_from_before_these_details_is_not_called_damaged() {
    let case = Case::new().await;
    let pack = case.pack().await.unwrap();
    let old = |r: &mut BTreeMap<String, Value>| {
        unmarked(r);
        detail(r, "item.created", |d| drop(d["capture"].as_object_mut().unwrap().remove("sha256")));
        for action in ["item.warning_raised", "statement.speaker_named", "statement.speaker_mark_removed"] {
            entry(r, action)["action"] = "item.viewed".into();
        }
        detail(r, "item.processed", |d| drop(d["warnings"][0].as_object_mut().unwrap().remove("warning_id")));
        detail(r, "item.warning_acknowledged", |d| drop(d.as_object_mut().unwrap().remove("record_sha256")));
        detail(r, "statement.speaker_confirmed", |d| drop(d.as_object_mut().unwrap().remove("kept")));
        r.get_mut("item.json").unwrap().as_object_mut().unwrap().remove("capture_document");
        for e in r.get_mut("audit.json").unwrap()["entries"].as_array_mut().unwrap() {
            if e["action"] == "statement.read_back" {
                let mut v: Value = serde_json::from_str(e["detail"].as_str().unwrap()).unwrap();
                v.as_object_mut().unwrap().retain(|k, _| !["readback_id", "record_sha256"].contains(&k.as_str()));
                e["detail"] = v.to_string().into();
            }
        }
        let s = &mut r.get_mut("statements.json").unwrap()["statements"][0];
        (s["marks_removed"], s["speaker_named"]) = (json!([]), json!([]));
    };
    let why = ". An earlier version of Echoes did not write enough about them into the audit log.";
    let said = found(&case, &pack, old);
    let unknown = |parts: &[&str]| parts.iter().map(|p| format!("the {p}{why}")).collect::<Vec<_>>();
    assert_eq!(said.problems, Vec::<String>::new());
    let shared = ["times in the report of the recording device", "notes and times of the acknowledgements"];
    assert_eq!(said.unknown, unknown(&[shared[0], shared[1], "details of the read-backs"]));
    assert_eq!(said.verdict, NOT_ALL);
    let [en, ms] = &said.not_checked[..] else { panic!("{said:?}") };
    assert!(en.starts_with("NOT CHECKED: all records of the item, times in the report of the recording device, "), "{en}");
    assert!(ms.starts_with("TIDAK DISEMAK: semua rekod item, masa dalam laporan peranti rakaman, "), "{ms}");
    // The server says the same about such an item, so that nobody has to open the pack to learn it.
    let said = found(&case, &pack, |r| {
        let key = r["item.json"]["record_key"].clone();
        old(r);
        r.get_mut("item.json").unwrap()["record_key"] = key;
        detail(r, "item.processed", |d| drop(d.as_object_mut().unwrap().remove("warnings")));
    });
    assert_eq!((said.verdict.as_str(), said.problems.len()), (NOT_ALL, 0), "{said:?}");
    for kind in [shared[0], shared[1], "details of the read-backs", "warnings of the last pass", "record of the item", "statements"] {
        assert!(said.kinds().iter().any(|k| k == kind), "{kind}: {said:?}");
    }
    // What the old log does say still counts.
    let said = found(&case, &pack, |r| {
        old(r);
        r.get_mut("warnings.json").unwrap()["warnings"].as_array_mut().unwrap().remove(0);
    });
    assert_eq!(said.problems, ["The warnings about the source are not the ones that the audit log names: recording_interrupted."]);
    // A pack that was made before has none of the lists.
    let zip = case.site.dir.path().join("older.zip");
    let (older, _) = signed_with(&case.site, &pack, |r| {
        old(r);
        for f in ["readbacks", "speaker_confirmations", "marks_removed", "speaker_named", "interpreter_dropped", "signatures"] {
            r.get_mut("statements.json").unwrap()["statements"][0].as_object_mut().unwrap().remove(f);
        }
        detail(r, "item.processed", |d| drop(d.as_object_mut().unwrap().remove("warnings")));
    });
    std::fs::write(&zip, older).unwrap();
    let said = python(&case.site, &zip);
    assert_eq!(said, page(&case.site, &zip));
    assert_eq!(said.problems, Vec::<String>::new());
    assert_eq!(
        said.unknown,
        unknown(&[shared[0], "warnings of the last pass", shared[1], "read-backs and speaker marks of the statements"])
    );
}

#[tokio::test]
async fn a_pack_of_records_that_the_log_does_not_name_is_never_confirmed() {
    for (sql, part) in [
        ("DELETE FROM item_warnings WHERE code = 'recording_interrupted'", "recording_interrupted."),
        ("UPDATE blobs SET deleted_at = now() WHERE kind = 'capture'", CAPTURE),
        (
            "UPDATE item_warnings SET acknowledged_at = NULL, acknowledged_by = NULL, note_sealed = NULL",
            "The acknowledgement of the warning",
        ),
        // Before the lock, so that nothing but the log could tell.
        (
            "UPDATE readbacks SET method = 'officer_read'; UPDATE statements SET status = 'signed', locked_by = NULL, locked_at = NULL, sha256 = NULL, lock_signature = NULL, lock_document_sealed = NULL",
            "The read-backs of the statement",
        ),
        (
            "UPDATE statement_speaker_namings SET named_by = (SELECT id FROM users WHERE email = 'viewer-alpha@echoes.test'); UPDATE statements SET status = 'signed', locked_by = NULL, locked_at = NULL, sha256 = NULL, lock_signature = NULL, lock_document_sealed = NULL",
            "The speaker names of the statement",
        ),
    ] {
        let case = Case::new().await;
        case.site.tamper(sql).await;
        let pack = case.pack().await.expect(sql);
        let zip = case.site.dir.path().join("tampered.zip");
        std::fs::write(&zip, pack).unwrap();
        let said = python(&case.site, &zip);
        assert_eq!(said, page(&case.site, &zip));
        assert_eq!(said.verdict, RECORD_FAILED, "{sql}: {said:?}");
        assert!(said.problems.iter().any(|p| p.contains(part)), "{sql}: {said:?}");
        // The checkers found by themselves all that the server had found.
        assert!(!said.problems.iter().any(|p| p.starts_with("When this pack was made")), "{sql}: {said:?}");
        // Written down by a task of its own.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(case.site.count("SELECT count(*) FROM system_events WHERE event = 'record_differs' AND component = 'evidence'").await > 0);
        // It stays until somebody says that he deals with it.
        echoes_api::measures::alerts::evaluate(&case.site.state).await.unwrap();
        let open = "SELECT count(*) FROM alerts WHERE kind = 'record_differs' AND severity = 'critical' AND resolved_at IS NULL";
        assert_eq!(case.site.count(open).await, 1);
    }
}

/// It costs nothing and is not relied on: whoever runs the database server is not bound by it.
#[tokio::test]
async fn the_role_of_the_api_cannot_take_warnings_back() {
    let case = Case::new().await;
    let app = sqlx::PgPool::connect(&case.site.app_url).await.unwrap();
    let attempt = async |sql: &str| {
        let mut tx = app.begin().await.unwrap();
        sqlx::query("SELECT set_config('app.departments', $1, true), set_config('app.platform', '', true)")
            .bind(&case.a.department)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned())).execute(&mut *tx).await.map(|r| r.rows_affected())
    };
    assert_eq!(attempt("DELETE FROM item_warnings WHERE code = 'recording_interrupted'").await.unwrap(), 0);
    assert_eq!(attempt("DELETE FROM item_warnings WHERE code = 'low_audio'").await.unwrap(), 1, "a new pass replaces its own");
    for sql in [
        "UPDATE item_warnings SET acknowledged_at = NULL, acknowledged_by = NULL, note_sealed = NULL WHERE code = 'recording_interrupted'",
        "UPDATE statement_speaker_namings SET speaker = 'Speaker 1'",
        "DELETE FROM statement_speaker_namings",
        "DELETE FROM capture_reports",
        "UPDATE capture_reports SET missing = 0",
    ] {
        assert!(attempt(sql).await.is_err(), "{sql}");
    }
}

#[tokio::test]
async fn the_call_mark_covers_the_masking_counts_in_both_offline_checkers() {
    let case = Case::new().await;
    case.a.operator.post(&format!("/items/{}/renditions", case.item), json!({"kind":"translation","language":"en"})).await.ok();
    let work = case.site.claim(&["translate"]).await.unwrap();
    let ask = json!({"purpose":"translate","input":{"target_language":"en","segments":[{"id":"s1","text":"017-5551234"}]}});
    assert_eq!(work.call("generate", ask).await.0, 200);
    assert_eq!(work.call("fail", json!({"code":"model_error","retryable":false})).await.0, 204);
    let pack = case.pack().await.unwrap();
    assert!(found(&case, &pack, |_| {}).problems.is_empty());
    let changed = found(&case, &pack, |r| {
        let calls = r.get_mut("model-calls.json").unwrap();
        assert!(!calls.to_string().contains("017-5551234"));
        let counts = &mut calls["calls"][0]["masking"]["counts"];
        assert_eq!(counts["phone"], 1);
        counts["phone"] = 0.into();
    });
    assert!(!changed.problems.is_empty());
}
