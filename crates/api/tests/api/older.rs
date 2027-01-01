//! Every change of an item against every kind of file: which are older afterwards, and why. What is expected stands in
//! made_from.txt, which follows CONTRACT section 38 and not the program.

use crate::common::*;
use crate::packs;
use serde_json::{Value, json};

const TABLE: &str = include_str!("made_from.txt");
const PARTS: [(&str, &str); 9] = [
    ("transcript", "w"),
    ("speakers", "s"),
    ("particulars", "p"),
    ("notices", "n"),
    ("certification", "c"),
    ("translation", "t"),
    ("corrections", "k"),
    ("statement", "S"),
    ("evidence", "e"),
];
const TRANSCRIPTS: [&str; 6] = ["docx", "pdf", "txt", "json", "srt", "vtt"];

struct Row {
    change: String,
    route: String,
    want: Vec<String>,
}
fn table() -> (Vec<Row>, Vec<String>) {
    let (rows, rest) = TABLE.split_once("\n## ").unwrap();
    let rows = rows.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).map(|l| {
        let part: Vec<&str> = l.split('|').map(str::trim).collect();
        let want: Vec<String> = part[2..].iter().flat_map(|p| p.split_whitespace()).map(str::to_owned).collect();
        assert_eq!((part.len(), want.len()), (4, 11), "{l}");
        Row { change: part[0].into(), route: part[1].into(), want }
    });
    (rows.collect(), rest.lines().skip(1).filter_map(|l| Some(l.split_once(':')?.0.to_owned())).collect())
}

/// Every route that is no mere question has an answer: a line of the table, or one of the list below it.
#[test]
fn every_route_that_changes_something_is_in_the_table() {
    let (rows, rest) = table();
    let named: Vec<&String> = rows.iter().map(|r| &r.route).filter(|r| *r != "GET").collect();
    every_route_has_an_answer("made_from.txt", &named, &rest);
}
/// Whole names only: a rule for all that begins alike would answer for routes that nobody has thought of.
pub fn every_route_has_an_answer(list: &str, rows: &[&String], rest: &[String]) {
    let document = echoes_api::routes::all().1;
    let mut all = vec![];
    for (path, methods) in document["paths"].as_object().unwrap() {
        let path = path.strip_prefix("/api/v1").unwrap_or(path);
        for method in methods.as_object().unwrap().keys().map(|m| m.to_uppercase()).filter(|m| m != "GET") {
            all.push(format!("{method} {path}"));
        }
    }
    for route in &all {
        let known = rows.contains(&route) as usize + rest.iter().filter(|r| *r == route).count();
        assert_eq!(known, 1, "{route} needs one answer in {list}");
    }
    for route in rest.iter().chain(rows.iter().copied()) {
        assert!(all.contains(route), "{list}: {route} is no route");
    }
}

/// A recording or a document with one of every kind of thing.
pub struct Case<'a> {
    pub site: &'a Site,
    pub root: &'a Person,
    pub a: &'a Office,
    pub item: String,
    pub template: &'a str,
    /// Empty for a document.
    pub statement: String,
    pub renditions: Vec<String>,
    /// The jobs of the exports, or the translated file.
    pub files: Vec<String>,
    pub recording: bool,
}
fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_owned()
}
fn segment(n: i64, speaker: Option<&str>, text: &str) -> Value {
    let at = n * 1000;
    let mut words: Vec<Value> =
        text.split(' ').enumerate().map(|(i, t)| json!({"t": t, "s": at + i as i64 * 100, "e": at + i as i64 * 100 + 90})).collect();
    if n == 0 {
        // The models disagree on two places.
        for i in [0, 2] {
            words[i]["d"] = true.into();
        }
    }
    json!({"start_ms": at, "end_ms": at + 900, "speaker": speaker, "language": "ms", "text": text, "words": words, "flags": []})
}
impl Case<'_> {
    pub async fn read(&self) {
        let warnings =
            json!([{"code": if self.recording { "media_incomplete" } else { "chart_text_skipped" }, "serious": true, "params": {}}]);
        let mut segments = vec![
            segment(0, Some("Speaker 1"), "bila anda bayar"),
            segment(1, Some("Speaker 1"), "invois itu"),
            segment(2, Some("Speaker 2"), "pada bulan Mac"),
            segment(3, None, "tidak pernah"),
        ];
        let kind = if self.recording { "ingest_media" } else { "ingest_document" };
        let mut result = json!({"languages": ["ms"], "warnings": warnings});
        if self.recording {
            result["duration_ms"] = 4000.into();
        } else {
            for (n, s) in segments.iter_mut().enumerate() {
                (s["speaker"], s["start_ms"], s["end_ms"], s["locator"]) =
                    (Value::Null, Value::Null, Value::Null, format!("line {n}").into());
            }
        }
        result["segments"] = segments.into();
        let (status, answer) = self.site.claim(&[kind]).await.unwrap().result(result).await;
        assert_eq!(status, 204, "{answer}");
    }
    pub fn path(&self, rest: &str) -> String {
        format!("/items/{}{rest}", self.item)
    }
    pub async fn render(&self, kind: &str) -> String {
        let made = id(&self.a.operator.post(&self.path("/renditions"), json!({"kind": kind, "language": "en"})).await.ok());
        let work = self.site.claim(&[if kind == "translation" { "translate" } else { kind }]).await.unwrap();
        let segments = work.context["segments"].as_array().unwrap();
        let first = json!([segments[0]["id"]]);
        let result = match kind {
            "translation" => {
                json!({"segments": segments.iter().map(|s| json!({"segment_id": s["id"], "text": "machine"})).collect::<Vec<_>>()})
            }
            "summary" => json!({"points": [{"text": "He paid", "segment_ids": first}]}),
            _ => json!({"entities": [{"type": "date", "text": "March", "segment_ids": first}], "gaps": []}),
        };
        assert_eq!(work.result(result).await.0, 204);
        made
    }
    pub async fn translated_file(&self) -> String {
        let ask = json!({"kind": "translated_file", "language": "en"});
        let made = id(&self.a.operator.post(&self.path("/renditions"), ask).await.ok());
        let work = self.site.claim(&["translate_file"]).await.unwrap();
        let blob = work.blob("translated_file", b"one").await;
        assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
        made
    }
    async fn export(&self, body: Value) -> String {
        let job = id(&self.a.operator.post(&self.path("/exports"), body.clone()).await.ok());
        let work = self.site.claim(&["export"]).await.unwrap();
        if body["format"] == "evidence_pack" {
            assert_eq!(packs::deliver(&work).await.0, 204);
        } else {
            let blob = work.blob("export", b"%PDF").await;
            assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
        }
        job
    }
    fn exports(&self) -> Vec<Value> {
        let mut all: Vec<Value> = TRANSCRIPTS.iter().map(|f| json!({"format": f})).collect();
        for (r, format) in self.renditions.iter().zip(["docx", "txt", "pdf"]) {
            all.push(json!({"format": format, "rendition_id": r, "allow_stale": true}));
        }
        all.push(json!({"format": "pdf", "statement_id": self.statement}));
        all.push(json!({"format": "section90a_pdf"}));
        all.push(json!({"format": "evidence_pack"}));
        all
    }
    pub async fn new<'a>(site: &'a Site, root: &'a Person, a: &'a Office, template: &'a str, recording: bool) -> Case<'a> {
        let v = match recording {
            true => a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok(),
            false => a.operator.upload_as(&a.workspace, "Notes", "internal", "notes.txt", b"satu").await.ok(),
        };
        let mut c = Case { site, root, a, item: id(&v), template, statement: String::new(), renditions: vec![], files: vec![], recording };
        c.read().await;
        c.renditions.push(c.render("translation").await);
        if recording {
            c.renditions.push(c.render("summary").await);
            c.renditions.push(c.render("extraction").await);
            let made = a.operator.post(&c.path("/statements"), json!({"template_id": template, "language": "en"})).await.ok();
            c.statement = id(&made);
            c.save("In March.", 1).await;
        }
        c
    }
    async fn make(&mut self) {
        if !self.recording {
            self.files = vec![self.translated_file().await];
            return;
        }
        for body in self.exports() {
            self.files.push(self.export(body).await);
        }
    }
    pub async fn segments(&self) -> Vec<Value> {
        self.a.viewer.get(&self.path("/segments")).await.ok()["items"].as_array().unwrap().clone()
    }
    pub async fn change(&self, n: usize, mut body: Value) -> Reply {
        let s = &self.segments().await[n];
        body["expected_revision"] = s["revision"].clone();
        self.a.operator.patch(&format!("/segments/{}", id(s)), body).await
    }
    pub async fn part(&self, n: usize, action: &str, mut body: Value) -> Reply {
        let s = &self.segments().await[n];
        body["expected_revision"] = s["revision"].clone();
        self.a.operator.post(&format!("/segments/{}/{action}", id(s)), body).await
    }
    pub async fn correct(&self, n: usize) {
        let path = format!("/renditions/{}/segments/{}", self.renditions[0], id(&self.segments().await[n]));
        self.a.operator.patch(&path, json!({"text": "by hand", "expected_revision": 1})).await.ok();
    }
    pub async fn save(&self, answer: &str, version: i64) {
        let ids: Vec<Value> = self.segments().await.iter().map(|s| s["id"].clone()).collect();
        let blocks = json!([{"id": "b1", "type": "qa", "question": "When?", "answer": answer, "segment_ids": [ids[0], ids[1]]},
            {"id": "b2", "type": "qa", "question": "Never?", "answer": "Never.", "segment_ids": [ids[3]]}]);
        let body = json!({"header": {"name": "Ali"}, "blocks": blocks, "expected_version": version});
        self.a.operator.put(&format!("/statements/{}", self.statement), body).await.ok();
    }
    /// Takes the statement this many steps on: confirmed, submitted, read back, signed, locked.
    pub async fn steps(&self, from: usize, to: usize) {
        if !self.recording {
            return;
        }
        for n in from..to {
            let path = format!("/statements/{}", self.statement);
            let version = self.a.viewer.get(&path).await.ok()["version"].as_i64().unwrap();
            let (who, action, mut body) = match n {
                0 => (&self.a.operator, "confirm-speaker", json!({"block_id": "b2"})),
                1 => (&self.a.operator, "submit", json!({})),
                2 => (
                    &self.a.operator,
                    "readback",
                    json!({"language": "ms", "method": "officer_read", "corrections": [], "confirmed": true}),
                ),
                3 => {
                    for role in ["witness", "officer"] {
                        self.a.operator.sign(&self.statement, version, role).await;
                    }
                    continue;
                }
                _ => (&self.a.admin, "lock", json!({})),
            };
            body["expected_version"] = version.into();
            who.post(&format!("{path}/{action}"), body).await.ok();
        }
    }
    pub async fn acknowledge(&self) {
        let warning = id(&self.a.viewer.get(&self.path("")).await.ok()["warnings"][0]);
        let path = self.path(&format!("/warnings/{warning}/acknowledge"));
        self.a.operator.post(&path, json!({"note": "Compared with the notes"})).await.ok();
    }

    /// What has to be there before the files are made.
    async fn prepare(&self, change: &str) {
        match change {
            "go over a line whose source changed" => drop(self.change(2, json!({"text": "pada bulan April"})).await.ok()),
            "certify" => self.acknowledge().await,
            "reopen" | "rename an account" => {
                self.acknowledge().await;
                if change == "rename an account" {
                    self.steps(0, 5).await;
                }
                self.a.admin.certify(&self.item).await.ok();
            }
            "submit the statement" => self.steps(0, 1).await,
            "read it back" => self.steps(0, 2).await,
            "sign it" => self.steps(0, 3).await,
            "send it back" | "lock it" => self.steps(0, 4).await,
            "begin a supplementary statement" => self.steps(0, 5).await,
            _ => {}
        }
    }
    /// False when that cannot be done with a document.
    async fn done(&self, change: &str) -> bool {
        let a = self.a;
        let patch = async |body: Value| drop(a.operator.patch(&self.path(""), body).await.ok());
        let new = json!({"template_id": self.template, "language": "en"});
        // On a document nothing of this is possible, and the API says so.
        let of_recordings = [
            ("give a part to another speaker", 400),
            ("give it to another speaker and back", 400),
            ("edit the words and the speaker", 400),
            ("say who the unknown speaker is", 400),
            ("split a part", 409),
            ("split a cited part", 409),
            ("join two cited parts", 409),
        ];
        if let (false, Some((_, status))) = (self.recording, of_recordings.iter().find(|r| r.0 == change)) {
            let reply = match change {
                c if c.starts_with("split") => self.part(2, "split", json!({"at_char": 5})).await,
                c if c.starts_with("join") => self.part(0, "merge-next", json!({})).await,
                _ => self.change(2, json!({"speaker": "Speaker 1"})).await,
            };
            assert_eq!(reply.status, *status, "{change}: {}", reply.json());
            return false;
        }
        match change {
            "look at everything" => {
                self.segments().await;
                for r in &self.renditions {
                    a.operator.get(&format!("/renditions/{r}")).await.ok();
                }
                if self.recording {
                    a.operator.get(&format!("/exports/{}/file", self.files[0])).await.file();
                    a.operator.get(&format!("/statements/{}", self.statement)).await.ok();
                }
            }
            "edit the words" => drop(self.change(2, json!({"text": "pada bulan April"})).await.ok()),
            "edit the words of a cited part" => drop(self.change(0, json!({"text": "bila dia bayar"})).await.ok()),
            "give a part to another speaker" => drop(self.change(2, json!({"speaker": "Speaker 1"})).await.ok()),
            "give it to another speaker and back" => {
                self.change(2, json!({"speaker": "Speaker 1"})).await.ok();
                self.change(2, json!({"speaker": "Speaker 2"})).await.ok();
            }
            "edit the words and the speaker" => {
                drop(self.change(2, json!({"text": "pada bulan April", "speaker": "Speaker 1", "accept_words": true})).await.ok())
            }
            "keep the words in dispute" => drop(self.change(0, json!({"accept_words": true})).await.ok()),
            "settle one place in dispute" => drop(self.change(0, json!({"accept_at": [2]})).await.ok()),
            "say who the unknown speaker is" => drop(self.change(3, json!({"speaker": "Speaker 2"})).await.ok()),
            "send the same words and speaker" => {
                let body = if self.recording {
                    json!({"text": "pada bulan Mac", "speaker": "Speaker 2"})
                } else {
                    json!({"text": "pada bulan Mac"})
                };
                self.change(2, body).await.ok();
            }
            "split a part" => drop(self.part(2, "split", json!({"at_char": 5})).await.ok()),
            "split a cited part" => drop(self.part(0, "split", json!({"at_char": 5})).await.ok()),
            "join two cited parts" => drop(self.part(0, "merge-next", json!({})).await.ok()),
            "name a speaker" => {
                if !self.recording {
                    return false;
                }
                a.operator.put(&self.path("/speakers"), json!([{"label": "Speaker 1", "name": "Ali", "role": "witness"}])).await.ok();
            }
            "transcribe again" => {
                a.operator.post(&self.path("/reprocess"), json!({})).await.ok();
                self.read().await;
            }
            "correct a translation" => self.correct(0).await,
            "go over a line whose source changed" => self.correct(2).await,
            "translate anew" => drop(self.render("translation").await),
            "make another summary" => drop(self.render("summary").await),
            "make another extraction" => drop(self.render("extraction").await),
            "make another translated file" if self.recording => {
                let ask = json!({"kind": "translated_file", "language": "en"});
                a.operator.post(&self.path("/renditions"), ask).await.refused(400, "unsupported_type");
            }
            "make another translated file" => drop(self.translated_file().await),
            "change the title" => patch(json!({"title": "Another title"})).await,
            "change the classification" => patch(json!({"classification": "confidential"})).await,
            "hold, restrict, keep longer" => {
                let body =
                    json!({"legal_hold": true, "restricted": true, "retention_until": "2099-01-01T00:00:00Z", "reason": "a case is open"});
                a.admin.patch(&self.path(""), body).await.ok();
            }
            "choose who may open it" => {
                a.admin.put(&self.path("/acl"), json!({"user_ids": [a.viewer.id]})).await.ok();
                assert_eq!(a.admin.get(&self.path("")).await.ok()["acl"][0]["id"], *a.viewer.id);
            }
            "rename the workspace" => {
                drop(a.admin.patch(&format!("/workspaces/{}", a.workspace), json!({"name": format!("Case {}", self.item)})).await.ok())
            }
            "rename the department" => {
                drop(self.root.patch(&format!("/departments/{}", a.department), json!({"name": format!("Unit {}", self.item)})).await.ok())
            }
            "rename an account" => {
                for who in [&a.operator, &a.admin] {
                    let name = json!({"display_name": format!("Somebody {}", self.item)});
                    self.root.patch(&format!("/users/{}", who.id), name).await.ok();
                }
            }
            "acknowledge a warning" => self.acknowledge().await,
            "certify" => drop(a.admin.certify(&self.item).await.ok()),
            "reopen" => drop(a.admin.post(&self.path("/reopen"), json!({"reason": "a name is wrong"})).await.ok()),
            _ if !self.recording => return false,
            "save the statement" => self.save("In April.", 2).await,
            "confirm words of an unknown speaker" => self.steps(0, 1).await,
            "submit the statement" => self.steps(1, 2).await,
            "read it back" => self.steps(2, 3).await,
            "sign it" => self.steps(3, 4).await,
            "send it back" => {
                let body = json!({"code": "signer_refused", "signer": "witness", "reason": "He will not"});
                a.operator.post(&format!("/statements/{}/return", self.statement), body).await.ok();
            }
            "lock it" => self.steps(4, 5).await,
            "begin another statement" => drop(a.operator.post(&self.path("/statements"), new).await.ok()),
            "begin a supplementary statement" => {
                drop(a.operator.post(&format!("/statements/{}/supplementary", self.statement), json!({})).await.ok())
            }
            "change the template" => drop(
                a.admin.patch(&format!("/templates/{}", self.template), json!({"closing": format!("End of {}", self.item)})).await.ok(),
            ),
            other => panic!("nobody knows how to do: {other}"),
        }
        true
    }

    /// The letters of what differs, and whether it is refused.
    fn cell(v: &Value) -> String {
        let differs: Vec<&str> = v["differs"].as_array().unwrap_or_else(|| panic!("{v}")).iter().map(|d| d.as_str().unwrap()).collect();
        assert_eq!(v["outdated"], !differs.is_empty(), "{v}");
        let mut out: String = PARTS.iter().filter(|p| differs.contains(&p.0)).map(|p| p.1).collect();
        assert_eq!(out.len(), differs.len(), "a part without a letter: {v}");
        if out.is_empty() {
            out.push('.');
        }
        if v["stale"] == true {
            out.push('!');
        }
        out
    }
    async fn told(&self) -> Vec<String> {
        let v = self.a.admin.get(&self.path("")).await.ok();
        let find = |list: &str, id: &String| v[list].as_array().unwrap().iter().find(|x| x["id"] == **id).unwrap().clone();
        let mut out = vec![];
        for r in self.renditions.iter().take(3) {
            let one = self.a.admin.get(&format!("/renditions/{r}")).await.ok();
            let listed = Self::cell(&find("renditions", r));
            assert_eq!(listed, Self::cell(&one));
            let asked = self.a.admin.post(&self.path("/exports"), json!({"format": "json", "rendition_id": r})).await;
            match listed.ends_with('!') {
                true => asked.refused(409, if one["earlier"] == true { "earlier_transcript" } else { "rendition_stale" }),
                false => drop(asked.ok()),
            }
            out.push(listed);
        }
        if !self.recording {
            let cell = Self::cell(&find("renditions", &self.files[0]));
            let status = self.a.admin.get(&format!("/renditions/{}/file", self.files[0])).await.status;
            assert_eq!(status, if cell.ends_with('!') { 409 } else { 200 });
            return vec![cell];
        }
        let mut files: Vec<String> = self.files.iter().map(|f| Self::cell(&find("jobs", f))).collect();
        assert!(files[..TRANSCRIPTS.len()].iter().all(|f| *f == files[0]), "{files:?}");
        files.drain(1..TRANSCRIPTS.len());
        files.extend(out);
        files
    }
}

#[tokio::test]
async fn every_change_against_every_kind_of_file() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let new = json!({"department_id": a.department, "name": "Ours", "language": "en", "style": "qa",
        "header_fields": [{"key": "name", "label": "Name", "required": true}], "opening": "I say:", "closing": "That is all."});
    let template = id(&a.admin.post("/templates", new).await.ok());
    let mut wrong = vec![];
    for row in table().0 {
        let mut said = vec![];
        for recording in [true, false] {
            let mut c = Case::new(&site, &root, &a, &template, recording).await;
            c.prepare(&row.change).await;
            c.make().await;
            let before = c.told().await;
            let files = if recording { 7 } else { 1 };
            assert!(before[..files].iter().all(|x| x == "."), "{}: made now, and old already: {before:?}", row.change);
            site.sql("UPDATE jobs SET status = 'cancelled' WHERE status = 'queued'").await;
            let done = c.done(&row.change).await;
            said.push(if done { c.told().await } else { vec!["-".to_owned(); before.len()] });
            site.sql("UPDATE jobs SET status = 'cancelled' WHERE status = 'queued'").await;
        }
        let (mut found, file) = (said.remove(0), said.remove(0).remove(0));
        found.insert(7, file);
        if found != row.want {
            wrong.push(format!("{}\n  wanted {}\n  found  {}", row.change, row.want.join(" "), found.join(" ")));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The sheet about a disposal says whether the files are gone, which can come later.
#[tokio::test]
async fn a_certificate_of_disposal_is_older_once_the_files_are_gone() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    site.sql("INSERT INTO backup_holds (id, until) VALUES (gen_random_uuid(), now() + interval '1 hour')").await;
    let step = site.step_up(&a.admin).await;
    a.admin.post(&format!("{path}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
    let job = id(&a.admin.post(&format!("{path}/exports"), json!({"format": "disposal_certificate"})).await.ok());
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["disposal"]["files_removed"], false);
    let blob = work.blob("export", b"%PDF").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    let told = async || {
        let v = a.admin.get(&path).await.ok()["jobs"].as_array().unwrap().iter().find(|j| j["id"] == *job).unwrap().clone();
        json!([v["outdated"], v["differs"]])
    };
    assert_eq!(told().await, json!([false, []]));
    site.sql("DELETE FROM backup_holds").await;
    echoes_api::blob::purge(&site.state).await.unwrap();
    assert_eq!(told().await, json!([true, ["disposal"]]));
}

/// A translation that lacks a line is not finished, whatever the counters say, and not because something changed.
#[tokio::test]
async fn a_translation_without_a_line_is_not_given_out_silently() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let made = id(&a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok());
    let work = site.claim(&["translate"]).await.unwrap();
    let line = json!({"segment_id": work.context["segments"][0]["id"], "text": "when"});
    assert_eq!(work.result(json!({"segments": [line]})).await.0, 204);
    let v = a.viewer.get(&format!("/renditions/{made}")).await.ok();
    assert_eq!(json!([v["stale"], v["outdated"], v["differs"]]), json!([true, true, ["missing"]]));
    a.operator
        .post(&format!("/items/{item}/exports"), json!({"format": "pdf", "rendition_id": made}))
        .await
        .refused(409, "rendition_stale");
}
