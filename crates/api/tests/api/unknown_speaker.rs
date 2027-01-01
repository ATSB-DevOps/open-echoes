//! Words of which nobody knows who said them never pass for an answer of the person who signs. See CONTRACT section 28.

use crate::common::*;
use crate::packs::{ask, deliver, open};
use serde_json::{Value, json};

use crate::handover::PNG;

fn segment(at: i64, speaker: Option<&str>, text: &str) -> Value {
    let words: Vec<Value> =
        text.split(' ').enumerate().map(|(i, t)| json!({"t": t, "s": at + i as i64 * 100, "e": at + i as i64 * 100 + 90})).collect();
    json!({"start_ms": at, "end_ms": at + 900, "speaker": speaker, "language": "ms", "text": text, "words": words, "flags": []})
}
async fn ingest(site: &Site, a: &Office, segments: Value) -> String {
    let item = a.operator.upload(&a.workspace, "One", "internal", b"RIFFdata of a recording").await.ok()["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    assert_eq!(work.result(json!({"duration_ms": 6000, "languages": ["ms"], "segments": segments})).await.0, 204);
    item
}
/// The officer asks, somebody says "Tidak pernah", and the witness goes on.
fn interview() -> Value {
    json!([
        segment(0, Some("Speaker 1"), "Adakah anda bayar"),
        segment(1000, None, "Tidak pernah"),
        segment(2000, Some("Speaker 2"), "Saya bayar pada Mac")
    ])
}
async fn segments(a: &Office, item: &str) -> Vec<Value> {
    a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"].as_array().unwrap().clone()
}

struct Case {
    site: Site,
    root: Person,
    a: Office,
    item: String,
    path: String,
    header: Value,
}
impl Case {
    /// A draft by the model: one answer rests on the unknown words, one does not.
    async fn new() -> Self {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        let item = ingest(&site, &a, interview()).await;
        let mut case = Self { site, root, a, item, path: String::new(), header: json!({}) };
        (case.path, case.header) = case.draft().await;
        case
    }
    async fn draft(&self) -> (String, Value) {
        let templates = self.a.operator.get("/templates").await.ok();
        let template = templates["items"].as_array().unwrap().iter().find(|t| t["style"] == "qa").unwrap().clone();
        let new = json!({"template_id": template["id"], "language": "ms", "ai_draft": true});
        let s = self.a.operator.post(&format!("/items/{}/statements", self.item), new).await.ok();
        let work = self.site.claim(&["statement_draft"]).await.unwrap();
        assert_eq!(work.context["segments"][1]["speaker"], Value::Null, "the worker is told that nobody is known");
        let ids: Vec<Value> = work.context["segments"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
        let blocks = json!([
            {"type": "qa", "question": "Adakah anda bayar?", "answer": "Tidak pernah.", "segment_ids": [ids[0], ids[1]], "speaker_unknown": false},
            {"type": "qa", "question": "Bila?", "answer": "Pada bulan Mac.", "segment_ids": [ids[2]]}]);
        assert_eq!(work.result(json!({"blocks": blocks, "model_call_ids": []})).await.0, 204);
        let mut header = json!({});
        for f in template["header_fields"].as_array().unwrap() {
            header[f["key"].as_str().unwrap()] = "filled in".into();
        }
        (format!("/statements/{}", s["id"].as_str().unwrap()), header)
    }
    async fn now(&self) -> Value {
        self.a.operator.get(&self.path).await.ok()
    }
    async fn step(&self, who: &Person, action: &str, mut body: Value) -> Reply {
        body["expected_version"] = self.now().await["version"].clone();
        who.post(&format!("{}/{action}", self.path), body).await
    }
    async fn sign(&self, role: &str) {
        let now = self.now().await;
        self.a.operator.sign(now["id"].as_str().unwrap(), now["version"].as_i64().unwrap(), role).await;
    }
    async fn save(&self, blocks: Value) -> Value {
        let version = self.now().await["version"].clone();
        self.a.operator.put(&self.path, json!({"header": self.header, "blocks": blocks, "expected_version": version})).await.ok()
    }
    async fn confirm(&self) -> Value {
        let block = self.now().await["blocks"][0]["id"].clone();
        self.step(&self.a.operator, "confirm-speaker", json!({"block_id": block})).await.ok()
    }
    /// Somebody else corrects the unknown words.
    async fn change(&self, text: &str) {
        let s = segments(&self.a, &self.item).await[1].clone();
        let body = json!({"text": text, "expected_revision": s["revision"]});
        self.a.admin.patch(&format!("/segments/{}", s["id"].as_str().unwrap()), body).await.ok();
    }
    fn held(&self, answer: Reply, block: &Value) {
        let v = answer.json();
        assert_eq!((answer.status, v["error"]["code"].as_str()), (409, Some("speaker_unconfirmed")), "{v}");
        assert_eq!(v["error"]["blocks"], json!([block]));
    }
}
fn read() -> Value {
    json!({"language": "ms", "method": "officer_read", "corrections": [], "confirmed": true})
}
fn sign(role: &str) -> Value {
    json!({"signer_name": "Ali bin Abu", "signer_role": role, "method": "drawn", "image_png_base64": PNG, "consent_text": "This is true."})
}
fn marks(s: &Value) -> Vec<bool> {
    s["blocks"].as_array().unwrap().iter().map(|b| b["speaker_unknown"] == true).collect()
}

#[tokio::test]
async fn unknown_words_need_a_person_before_anybody_signs() {
    let c = Case::new().await;
    let (officer, block) = (&c.a.operator, c.now().await["blocks"][0]["id"].clone());
    assert_eq!(marks(&c.now().await), [true, false]);
    // Neither saving the same words, nor saying otherwise, nor leaving out the link clears it.
    let mut blocks = c.now().await["blocks"].clone();
    let link = blocks[0]["segment_ids"].clone();
    blocks[0]["speaker_unknown"] = false.into();
    blocks[0]["speaker_confirmed"] = json!({"by": officer.id, "at": "2026-01-01T00:00:00Z", "how": "confirmed", "sha256": "00"});
    let v = c.save(blocks.clone()).await;
    assert_eq!((marks(&v), &v["blocks"][0]["speaker_confirmed"]), (vec![true, false], &Value::Null));
    blocks[0]["segment_ids"] = json!([]);
    let v = c.save(blocks).await;
    assert_eq!((marks(&v), &v["blocks"][0]["segment_ids"]), (vec![true, false], &json!([link[1]])));

    c.step(officer, "submit", json!({})).await.ok();
    c.held(c.step(officer, "readback", read()).await, &block);
    // Whoever may not edit may not confirm.
    c.step(&c.a.viewer, "confirm-speaker", json!({"block_id": block})).await.refused(403, "forbidden");
    let key = crate::integration::system(&c.site, &c.root, &c.a, "admin", json!(["transcripts:read"]), json!({})).await;
    assert_eq!(marks(&key.client.get(&c.path).await.ok()), [true, false]);
    for (action, body) in [
        ("confirm-speaker", json!({"block_id": block, "expected_version": 4})),
        ("readback", json!({"expected_version": 4, "language": "ms", "method": "officer_read", "confirmed": true})),
        ("lock", json!({"expected_version": 4})),
    ] {
        assert_eq!(key.client.post(&format!("{}/{action}", c.path), body).await.status, 403, "{action}");
    }
    let other = c.now().await["blocks"][1]["id"].clone();
    c.step(officer, "confirm-speaker", json!({"block_id": other})).await.refused(409, "speaker_already_clear");
    c.step(officer, "confirm-speaker", json!({"block_id": "no such"})).await.refused(400, "invalid_request");
    let old = json!({"block_id": block, "expected_version": 1});
    officer.post(&format!("{}/confirm-speaker", c.path), old).await.refused(409, "version_conflict");

    let v = c.confirm().await;
    assert_eq!((marks(&v), v["version"].as_i64()), (vec![false, false], Some(5)));
    let said = &v["blocks"][0]["speaker_confirmed"];
    assert_eq!((&said["by"]["id"], &said["how"]), (&json!(officer.id), &json!("confirmed")));
    let entry: Value = serde_json::from_str(
        &c.site
            .text("SELECT jsonb_build_object('who', split_part(actor, ':', 2), 'detail', detail::json)::text FROM audit_log WHERE action = 'statement.speaker_confirmed'")
            .await,
    )
    .unwrap();
    assert_eq!((&entry["who"], &entry["detail"]["block_id"], &entry["detail"]["how"]), (&json!(officer.id), &block, &json!("confirmed")));
    assert_eq!((&entry["detail"]["segment_ids"], &entry["detail"]["version"]), (&json!([link[1]]), &json!(5)));

    // It holds for the words that were confirmed. The device was not handed over yet: not now either.
    c.step(officer, "readback", read()).await.ok();
    c.change("Tidak pernah sekali").await;
    let start = json!({"statement_id": v["id"], "expected_version": 5, "role": "witness"});
    c.held(officer.post("/me/handover", start.clone()).await, &block);
    c.held(officer.get(&format!("{}/signing", c.path)).await, &block);
    c.held(c.step(officer, "sign", sign("witness")).await, &block);
    c.step(officer, "return", json!({"code": "speaker_unclear"})).await.ok();
    assert_eq!(marks(&c.confirm().await), [false, false]);
    c.step(officer, "submit", json!({})).await.ok();
    c.step(officer, "readback", read()).await.ok();

    // The same while the witness holds the device, who is not told which part.
    let start = json!({"statement_id": v["id"], "expected_version": 7, "role": "witness"});
    officer.post("/me/handover", start).await.ok();
    officer.get(&format!("{}/signing", c.path)).await.ok();
    c.change("Tidak").await;
    let mut signature = sign("witness");
    signature["expected_version"] = 7.into();
    for answer in [officer.get(&format!("{}/signing", c.path)).await, officer.post(&format!("{}/sign", c.path), signature.clone()).await] {
        assert_eq!(answer.json()["error"]["blocks"], Value::Null);
        answer.refused(409, "speaker_unconfirmed");
    }
    // Naming the speaker is the other way out.
    let s = segments(&c.a, &c.item).await[1].clone();
    let named = json!({"speaker": "Speaker 2", "expected_revision": s["revision"]});
    c.a.admin.patch(&format!("/segments/{}", s["id"].as_str().unwrap()), named).await.ok();
    officer.post(&format!("{}/sign", c.path), signature).await.ok();
}

#[tokio::test]
async fn a_signed_statement_is_not_locked_when_the_words_behind_it_change() {
    let c = Case::new().await;
    let second = c.site.admin_of(&c.root, &c.a, "second").await;
    let officer = &c.a.operator;
    let blocks = c.now().await["blocks"].clone();
    let block = blocks[0]["id"].clone();
    c.save(blocks).await;
    c.confirm().await;
    let to_signed = async || {
        c.step(officer, "submit", json!({})).await.ok();
        c.step(officer, "readback", read()).await.ok();
        for role in ["witness", "officer"] {
            c.sign(role).await;
        }
    };
    to_signed().await;
    c.step(officer, "return", json!({"reason": "without a code"})).await.refused(400, "invalid_request");
    c.change("Tidak pernah sekali").await;
    c.held(c.step(&second, "lock", json!({})).await, &block);
    // The way back: it is confirmed, read and signed again. The earlier signatures were for another version.
    let v = c.step(officer, "return", json!({"code": "speaker_unclear", "reason": "the transcript changed"})).await.ok();
    assert_eq!((v["status"].as_str(), &v["signatures"], marks(&v)), (Some("draft"), &json!([]), vec![true, false]));
    c.confirm().await;
    c.step(officer, "submit", json!({})).await.ok();
    c.step(officer, "readback", read()).await.ok();
    c.sign("witness").await;
    c.step(&second, "lock", json!({})).await.refused(409, "signatures_missing");
    c.sign("officer").await;
    let v = c.step(&second, "lock", json!({})).await.ok();
    assert_eq!((&v["lock_valid"], v["signatures"].as_array().unwrap().len()), (&json!(true), 2));
    // What was signed says who stood for the part, and later changes to the transcript do not reopen it.
    c.change("Ya").await;
    let v = c.now().await;
    assert_eq!((&v["lock_valid"], marks(&v)), (&json!(true), vec![false, false]));
    let job = ask(&c.a.admin, &c.item).await;
    assert_eq!(deliver(&c.site.claim(&["export"]).await.unwrap()).await.0, 204);
    let mut pack = open(&c.site, &c.a.admin, &job).await;
    let document: Value = serde_json::from_str(pack.json("statements.json")["statements"][0]["document"].as_str().unwrap()).unwrap();
    assert_eq!(
        (&document["blocks"][0]["speaker_confirmed"]["by"], &document["blocks"][0]["speaker_unknown"]),
        (&json!(officer.id), &Value::Null)
    );

    // A further statement starts from nothing: the same words have to be confirmed again.
    let next = c.step(officer, "supplementary", json!({})).await.ok();
    let path = format!("/statements/{}", next["id"].as_str().unwrap());
    let blocks = json!([{"id": "n1", "type": "para", "text": "Tidak pernah.", "segment_ids": [segments(&c.a, &c.item).await[1]["id"]]}]);
    let v = officer.put(&path, json!({"header": c.header, "blocks": blocks, "expected_version": 1})).await.ok();
    assert_eq!(marks(&v), [true]);
    officer.post(&format!("{path}/submit"), json!({"expected_version": 2})).await.ok();
    let mut body = read();
    body["expected_version"] = 2.into();
    c.held(officer.post(&format!("{path}/readback"), body).await, &json!("n1"));
}

#[tokio::test]
async fn rewriting_a_part_confirms_it_and_taking_that_back_does_not() {
    let c = Case::new().await;
    let count = async || c.site.count("SELECT count(*) FROM audit_log WHERE action = 'statement.speaker_confirmed'").await;
    let drafted = c.now().await["blocks"].clone();
    let with = |field: &str, words: &str| {
        let mut b = drafted.clone();
        b[0][field] = words.into();
        b
    };
    assert_eq!(marks(&c.save(with("question", "Pernahkah anda bayar?")).await), [true, false], "not the answer");
    assert_eq!(marks(&c.save(with("answer", "tidak pernah")).await), [true, false], "not other words");
    assert_eq!(count().await, 0);
    let v = c.save(with("answer", "Saksi menggeleng.")).await;
    assert_eq!((marks(&v), &v["blocks"][0]["speaker_confirmed"]["how"]), (vec![false, false], &json!("rewritten")));
    assert_eq!(c.site.text("SELECT detail::json->>'how' FROM audit_log WHERE action = 'statement.speaker_confirmed'").await, "rewritten");
    let v = c.save(with("answer", "Saksi menggeleng.")).await;
    assert_eq!((marks(&v), count().await), (vec![false, false], 1), "nothing new was said");
    assert_eq!(marks(&c.save(drafted.clone()).await), [true, false]);
    // A correction while it is read back is the word of the person whose statement it is.
    c.confirm().await;
    c.step(&c.a.operator, "submit", json!({})).await.ok();
    let mut body = read();
    body["corrections"] = json!([{"block_id": drafted[0]["id"], "before": "Tidak pernah.", "after": "Tidak."}]);
    let v = c.step(&c.a.operator, "readback", body).await.ok();
    assert_eq!((marks(&v), &v["blocks"][0]["speaker_confirmed"]["how"]), (vec![false, false], &json!("readback")));
    c.sign("witness").await;
}

#[tokio::test]
async fn nobody_takes_over_the_words_of_an_unknown_speaker() {
    let c = Case::new().await;
    let (a, officer) = (&c.a, &c.a.operator);
    let of = |list: &[Value]| list.iter().map(|s| s["speaker"].as_str().unwrap_or("-").to_owned()).collect::<Vec<_>>();
    let list = segments(a, &c.item).await;
    assert_eq!(of(&list), ["Speaker 1", "-", "Speaker 2"]);
    let path = |s: &Value, action: &str| format!("/segments/{}{action}", s["id"].as_str().unwrap());
    // Joining would give the words to the neighbour, in both directions.
    for s in &list[..2] {
        officer.post(&path(s, "/merge-next"), json!({"expected_revision": 1})).await.refused(409, "speaker_unknown");
    }
    c.change("Tidak pernah sekali").await;
    let halves = officer.post(&path(&list[1], "/split"), json!({"at_char": 5, "expected_revision": 2})).await.ok();
    assert_eq!(of(halves["items"].as_array().unwrap()), ["-", "-"]);
    assert_eq!(of(&segments(a, &c.item).await), ["Speaker 1", "-", "-", "Speaker 2"]);
    // The part of the statement rests on both halves, also when it names only the first.
    officer.patch(&path(&list[1], ""), json!({"speaker": "Speaker 2", "expected_revision": 3})).await.ok();
    assert_eq!(marks(&c.now().await), [true, false]);

    let found = officer.post("/search", json!({"q": "pernah sekali"})).await.ok();
    assert_eq!((found["items"].as_array().unwrap().len(), &found["items"][0]["segment_id"]), (1, &halves["items"][1]["id"]));
    // The draft as PDF and the pack carry the mark; the transcript in them names nobody.
    let id = c.now().await["id"].clone();
    officer.post(&format!("/items/{}/exports", c.item), json!({"format": "pdf", "statement_id": id})).await.ok();
    let work = c.site.claim(&["export"]).await.unwrap();
    assert_eq!((work.context["format"].as_str(), marks(&work.context["statement"])), (Some("statement_pdf"), vec![true, false]));
    assert!(work.context["statement"]["blocks"][1].get("speaker_unknown").is_none());
    assert_eq!(of(work.context["segments"].as_array().unwrap()), ["Speaker 1", "Speaker 2", "-", "Speaker 2"]);
    let file = work.blob("export", b"%PDF").await;
    assert_eq!(work.result(json!({"blob_id": file})).await.0, 204);
    let job = ask(&a.admin, &c.item).await;
    let work = c.site.claim(&["export"]).await.unwrap();
    assert_eq!(marks(&work.context["statements"][0]), [true, false]);
    assert_eq!(deliver(&work).await.0, 204);
    let mut pack = open(&c.site, &a.admin, &job).await;
    let transcript = pack.json("transcript.canonical.json").to_string();
    assert!(transcript.contains(r#"null,null,null,"pernah sekali""#), "{transcript}");
    officer.post(&format!("/items/{}/renditions", c.item), json!({"kind": "summary", "language": "en"})).await.ok();
    let work = c.site.claim(&["summary"]).await.unwrap();
    assert_eq!(of(work.context["segments"].as_array().unwrap()), ["Speaker 1", "Speaker 2", "-", "Speaker 2"]);

    // The other half gets a speaker too, and nothing is left to ask.
    officer.patch(&path(&halves["items"][1], ""), json!({"speaker": "Speaker 1", "expected_revision": 1})).await.ok();
    assert_eq!(marks(&c.now().await), [false, false]);
}

#[tokio::test]
async fn joining_never_puts_words_under_another_name() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item =
        ingest(&site, &a, json!([segment(0, Some("Speaker 1"), "Adakah anda bayar"), segment(1000, Some("Speaker 2"), "Tidak pernah")]))
            .await;
    let path = |s: &Value, action: &str| format!("/segments/{}{action}", s["id"].as_str().unwrap());
    let before = segments(&a, &item).await;
    a.operator.post(&path(&before[0], "/merge-next"), json!({"expected_revision": 1})).await.refused(409, "speakers_differ");
    assert_eq!(segments(&a, &item).await, before, "nothing has changed");
    // Names do not matter, only the labels do: two labels with one name are still two voices.
    let names = json!([{"label": "Speaker 1", "name": "Ali", "role": "witness"}, {"label": "Speaker 2", "name": "Ali", "role": "witness"}]);
    a.operator.put(&format!("/items/{item}/speakers"), names).await.ok();
    a.operator.post(&path(&before[0], "/merge-next"), json!({"expected_revision": 1})).await.refused(409, "speakers_differ");
    // A half that was given to somebody else does not come back by joining.
    let halves = a.operator.post(&path(&before[0], "/split"), json!({"at_char": 6, "expected_revision": 1})).await.ok();
    let second = halves["items"][1].clone();
    a.operator.patch(&path(&second, ""), json!({"speaker": "Speaker 2", "expected_revision": 1})).await.ok();
    a.operator.post(&path(&before[0], "/merge-next"), json!({"expected_revision": 2})).await.refused(409, "speakers_differ");
    // With the same speaker, which is a change in the log, they are joined.
    a.operator.patch(&path(&second, ""), json!({"speaker": "Speaker 1", "expected_revision": 2})).await.ok();
    let whole = a.operator.post(&path(&before[0], "/merge-next"), json!({"expected_revision": 2})).await.ok();
    assert_eq!((&whole["text"], &whole["speaker"]), (&json!("Adakah anda bayar"), &json!("Speaker 1")));
    let sql = format!(
        "SELECT count(*) FROM audit_log WHERE action = 'segment.edited' AND detail::json->>'segment_id' = '{}' AND detail::json->'speaker'->>'to' = 'Speaker 1'",
        second["id"].as_str().unwrap()
    );
    assert_eq!(site.count(&sql).await, 1);
}

#[tokio::test]
async fn a_recording_without_any_labels_marks_nothing() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = ingest(&site, &a, json!([segment(0, None, "Adakah anda bayar"), segment(1000, None, "Tidak")])).await;
    let list = segments(&a, &item).await;
    let mut c = Case { site, root, a, item, path: String::new(), header: json!({}) };
    let templates = c.a.operator.get("/templates").await.ok();
    let new = json!({"template_id": templates["items"][0]["id"], "language": "ms"});
    let s = c.a.operator.post(&format!("/items/{}/statements", c.item), new).await.ok();
    c.path = format!("/statements/{}", s["id"].as_str().unwrap());
    let v = c.save(json!([{"id": "b1", "type": "para", "text": "Tidak.", "segment_ids": [list[1]["id"]]}])).await;
    assert_eq!(marks(&v), [false]);
    // Two parts that both name nobody can be joined.
    let path = format!("/segments/{}/merge-next", list[0]["id"].as_str().unwrap());
    c.a.operator.post(&path, json!({"expected_revision": 1})).await.ok();
    assert_eq!(marks(&c.now().await), [false]);
}

/// What the log says about the parts that lost their mark.
async fn removed(c: &Case) -> Vec<Value> {
    let sql = "SELECT coalesce(jsonb_agg(detail::jsonb || jsonb_build_object('actor', split_part(actor, ':', 2)) ORDER BY seq), '[]')::text FROM audit_log WHERE action = 'statement.speaker_mark_removed'";
    serde_json::from_str(&c.site.text(sql).await).unwrap()
}
async fn to_signed(c: &Case) {
    let blocks = c.now().await["blocks"].clone();
    c.save(blocks).await;
    c.step(&c.a.operator, "submit", json!({})).await.ok();
    c.step(&c.a.operator, "readback", read()).await.ok();
    for role in ["witness", "officer"] {
        c.sign(role).await;
    }
}

/// The road that the audit found: a new id, one more word and no link.
#[tokio::test]
async fn a_mark_does_not_go_with_the_id_of_its_part() {
    let c = Case::new().await;
    let (officer, drafted) = (&c.a.operator, c.now().await["blocks"].clone());
    let unknown = segments(&c.a, &c.item).await[1]["id"].clone();
    let fresh = |id: &str, answer: &str| json!([{"id": id, "type": "qa", "question": drafted[0]["question"], "answer": answer, "segment_ids": []}, drafted[1]]);
    let v = c.save(fresh("fresh", "Tidak pernah, tuan.")).await;
    assert_eq!(
        (marks(&v), &v["blocks"][0]["segment_ids"]),
        (vec![true, false], &json!([unknown])),
        "the words are still those of the unknown speaker"
    );
    let told = &v["marks_removed"][0];
    assert_eq!((&told["block_id"], &told["segment_ids"], &told["how"]), (&drafted[0]["id"], &json!([unknown]), &json!("block_removed")));
    assert_eq!(
        (&told["by"]["id"], &told["version"], &told["moved_to"], &told["confirmed"]),
        (&json!(officer.id), &json!(3), &json!(["fresh"]), &json!(false))
    );
    let log = removed(&c).await;
    assert_eq!(log.len(), 1);
    for field in ["block_id", "segment_ids", "how", "version", "moved_to", "confirmed"] {
        assert_eq!(log[0][field], told[field], "{field}");
    }
    assert_eq!((&log[0]["actor"], &log[0]["statement_id"]), (&json!(officer.id), &v["id"]));
    c.step(officer, "submit", json!({})).await.ok();
    c.held(c.step(officer, "readback", read()).await, &json!("fresh"));

    // Other words altogether: the mark goes, and that stays with the statement, its lock and the pack.
    let v = c.save(fresh("other", "Saksi menggeleng.")).await;
    assert_eq!((marks(&v), v["marks_removed"].as_array().unwrap().len()), (vec![false, false], 2));
    assert_eq!((&v["marks_removed"][1]["block_id"], &v["marks_removed"][1]["moved_to"]), (&json!("fresh"), &json!([])));
    // It comes back with the words.
    assert_eq!(marks(&c.save(fresh("again", "Tuan, tidak pernah.")).await), [true, false]);
    let v = c.save(fresh("last", "Saksi menggeleng.")).await;
    let kept = v["marks_removed"].clone();
    assert_eq!((marks(&v), kept.as_array().unwrap().len()), (vec![false, false], 3));
    assert_eq!(removed(&c).await.len(), 3);
    c.a.operator
        .post(
            &format!("{}/readback", c.path),
            json!({"expected_version": 6, "language": "ms", "method": "officer_read", "corrections": [], "confirmed": true}),
        )
        .await
        .ok();
    for role in ["witness", "officer"] {
        c.sign(role).await;
    }
    let second = c.site.admin_of(&c.root, &c.a, "second").await;
    let v = c.step(&second, "lock", json!({})).await.ok();
    assert_eq!((&v["lock_valid"], &v["marks_removed"]), (&json!(true), &kept));
    let job = ask(&c.a.admin, &c.item).await;
    let work = c.site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["statements"][0]["marks_removed"], kept);
    assert_eq!(deliver(&work).await.0, 204);
    let s = open(&c.site, &c.a.admin, &job).await.json("statements.json")["statements"][0].clone();
    assert_eq!(s["marks_removed"], kept);
    let document: Value = serde_json::from_str(s["document"].as_str().unwrap()).unwrap();
    assert_eq!((&document["marks_removed"][0]["block_id"], &document["marks_removed"][0]["by"]), (&drafted[0]["id"], &json!(officer.id)));
}

/// The same words in a new part: the mark is still there, and so is what happened to it.
#[tokio::test]
async fn a_mark_that_moved_with_its_words_is_told() {
    let c = Case::new().await;
    let drafted = c.now().await["blocks"].clone();
    let mut blocks = drafted.clone();
    blocks[0]["id"] = "fresh".into();
    let v = c.save(blocks.clone()).await;
    assert_eq!(marks(&v), [true, false]);
    let told = &v["marks_removed"][0];
    assert_eq!((&told["block_id"], &told["moved_to"], &told["confirmed"]), (&drafted[0]["id"], &json!(["fresh"]), &json!(false)));
    assert_eq!(removed(&c).await.len(), 1);
    // What a person confirmed goes along with the same words, and that is told too.
    c.confirm().await;
    blocks[0]["id"] = "again".into();
    let v = c.save(blocks.clone()).await;
    assert_eq!((marks(&v), &v["blocks"][0]["speaker_confirmed"]["how"]), (vec![false, false], &json!("confirmed")));
    let told = &v["marks_removed"][1];
    assert_eq!((&told["block_id"], &told["moved_to"], &told["confirmed"]), (&json!("fresh"), &json!(["again"]), &json!(true)));
    // Nothing new when it stays where it is.
    assert_eq!(c.save(blocks).await["marks_removed"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn whoever_names_the_speaker_under_a_statement_does_not_lock_it() {
    let c = Case::new().await;
    let (second, third) = (c.site.admin_of(&c.root, &c.a, "second").await, c.site.admin_of(&c.root, &c.a, "third").await);
    let (list, block) = (segments(&c.a, &c.item).await, c.now().await["blocks"][0]["id"].clone());
    let name = async |who: &Person, at: usize, speaker: &str| {
        let revision = segments(&c.a, &c.item).await[at]["revision"].clone();
        let path = format!("/segments/{}", list[at]["id"].as_str().unwrap());
        who.patch(&path, json!({"speaker": speaker, "expected_revision": revision})).await.ok();
    };
    // No part rests on this one, whose speaker was known.
    name(&third, 0, "Speaker 2").await;
    assert_eq!(c.now().await["speaker_named"], json!([]));
    name(&second, 1, "Speaker 2").await;
    let v = second.get(&c.path).await.ok();
    assert_eq!((marks(&v), &v["worked_on_by_me"]), (vec![false, false], &json!(true)));
    let named = &v["speaker_named"][0];
    assert_eq!((&named["segment_id"], &named["block_ids"], &named["speaker"]), (&list[1]["id"], &json!([block]), &json!("Speaker 2")));
    assert_eq!((&named["by"]["id"], &named["version"]), (&json!(second.id), &json!(2)));
    let sql = "SELECT detail FROM audit_log WHERE action = 'statement.speaker_named'";
    let entry: Value = serde_json::from_str(&c.site.text(sql).await).unwrap();
    assert_eq!(
        entry,
        json!({"statement_id": v["id"], "version": 2, "segment_id": list[1]["id"], "block_ids": [block], "speaker": "Speaker 2"})
    );
    to_signed(&c).await;
    let who: Vec<Value> = c.now().await["lockers"].as_array().unwrap().iter().map(|p| p["id"].clone()).collect();
    assert!(!who.contains(&json!(second.id)) && who.contains(&json!(third.id)), "{who:?}");
    c.step(&second, "lock", json!({})).await.refused(403, "self_certify");
    let v = c.step(&third, "lock", json!({})).await.ok();
    assert_eq!(v["lock_valid"], true);
    let job = ask(&c.a.admin, &c.item).await;
    assert_eq!(deliver(&c.site.claim(&["export"]).await.unwrap()).await.0, 204);
    let s = open(&c.site, &c.a.admin, &job).await.json("statements.json")["statements"][0].clone();
    let document: Value = serde_json::from_str(s["document"].as_str().unwrap()).unwrap();
    assert_eq!((&s["speaker_named"], &document["speaker_named"][0]["by"]), (&v["speaker_named"], &json!(second.id)));
}

#[tokio::test]
async fn a_department_may_let_the_one_who_named_the_speaker_lock() {
    let c = Case::new().await;
    let second = c.site.admin_of(&c.root, &c.a, "second").await;
    let segment = segments(&c.a, &c.item).await[1].clone();
    second
        .patch(&format!("/segments/{}", segment["id"].as_str().unwrap()), json!({"speaker": "Speaker 2", "expected_revision": 1}))
        .await
        .ok();
    to_signed(&c).await;
    c.step(&second, "lock", json!({})).await.refused(403, "self_certify");
    c.site.sql("UPDATE departments SET settings = settings || '{\"allow_self_certify\": true}'").await;
    assert_eq!(c.step(&second, "lock", json!({})).await.ok()["lock_valid"], true);
}
