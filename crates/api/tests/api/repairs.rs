//! Repairs after the first outside audit that belong to no other part: what the provider allows, empty results, papers on an
//! out-of-date basis, the text of the templates, signatures that show nothing, files that are not gone, and packs that lack one.

use crate::common::*;
use crate::packs::{ask, deliver, deliver_without};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

async fn office() -> (Site, Office) {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    (site, a)
}
fn meta(language: &str) -> Value {
    json!({"start_ms": 0, "duration_ms": 4000, "language_hints": [language], "diarize": true, "pass": "primary"})
}
/// The job of this kind that was asked for last, as the people see it.
async fn job(who: &Person, item: &str, kind: &str) -> Value {
    let v = who.get(&format!("/items/{item}")).await.ok();
    v["jobs"].as_array().unwrap().iter().find(|j| j["kind"] == kind).unwrap().clone()
}

#[tokio::test]
async fn a_job_waits_as_long_as_the_provider_says_and_loses_no_attempt() {
    let (site, a) = office().await;
    let item = a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok()["id"].as_str().unwrap().to_owned();
    for _ in 0..5 {
        let work = site.claim(&["ingest_media"]).await.expect("it is handed out again");
        assert_eq!(work.job["attempt"], 1, "waiting is not trying");
        site.google.answer(429, json!({"error": {"code": 429, "message": "x", "details": [{"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "1800s"}]}}));
        let (status, v) = work.transcribe(meta("ms")).await;
        assert_eq!((status, v["error"]["code"].as_str()), (429, Some("model_busy")), "{v}");
        assert_eq!(work.call("fail", json!({"code": "model_busy", "message": "x", "retryable": true})).await.0, 204);
        let v = job(&a.operator, &item, "ingest_media").await;
        assert!(v["status"] == "queued" && v["waits_until"].is_string(), "{v}");
        let wait = site.count("SELECT extract(epoch FROM run_after - now())::bigint FROM jobs WHERE kind = 'ingest_media'").await;
        assert!((1700..=1800).contains(&wait), "{wait}");
        assert!(site.claim(&["ingest_media"]).await.is_none());
        site.sql("UPDATE jobs SET run_after = now(), provider_until = now()").await;
        site.state.places.resume();
    }
}

#[tokio::test]
async fn tamil_goes_to_the_general_model_however_it_is_written() {
    let (site, a) = office().await;
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    for (language, timing) in [("ta-IN", "segment"), ("tam", "segment"), ("TA", "segment"), ("ms-MY", "word")] {
        let (status, v) = work.transcribe(meta(language)).await;
        assert_eq!((status, v["timing"].as_str()), (200, Some(timing)), "{language}: {v}");
    }
}

#[tokio::test]
async fn an_empty_result_is_no_success_without_a_reason() {
    let (site, a) = office().await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let ours = a.operator.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].clone();
    let run = async |kind: &str, language: &str, result: Value| {
        let body = json!({"kind": kind, "language": language});
        let made = a.operator.post(&format!("/items/{item}/renditions"), body).await.ok()["id"].as_str().unwrap().to_owned();
        site.sql("UPDATE jobs SET attempt = 2 WHERE status = 'queued'").await;
        assert_eq!(site.claim(&[kind_of(kind)]).await.unwrap().result(result).await.0, 204);
        let j = job(&a.operator, &item, kind_of(kind)).await;
        let v = a.operator.get(&format!("/renditions/{made}")).await.ok();
        site.sql("UPDATE jobs SET status = 'cancelled' WHERE status = 'queued'").await;
        site.sql("UPDATE renditions SET status = 'failed' WHERE status = 'queued' OR status = 'running'").await;
        (j, v)
    };
    fn kind_of(kind: &str) -> &str {
        if kind == "translation" { "translate" } else { kind }
    }
    let nowhere = json!([{"text": "He paid", "segment_ids": ["00000000-0000-4000-8000-000000000000"]}]);
    for (kind, result, code) in [
        ("summary", json!({"points": []}), "model_empty"),
        ("summary", json!({"points": nowhere}), "invalid_citations"),
        ("extraction", json!({"entities": [], "gaps": []}), "model_empty"),
        ("translation", json!({"segments": []}), "model_empty"),
    ] {
        let (j, v) = run(kind, "en", result).await;
        assert_eq!((j["status"].as_str(), j["error"]["code"].as_str()), (Some("failed"), Some(code)), "{kind}: {j}");
        assert_eq!(v["status"], "failed", "{kind}");
    }
    let (j, v) = run("summary", "ms", json!({"points": [], "empty_reason": "nothing_relevant"})).await;
    assert_eq!((j["status"].as_str(), v["status"].as_str()), (Some("done"), Some("done")), "{j}");
    // What named no place in the source is counted, not passed over in silence.
    let points = json!([{"text": "He paid", "segment_ids": [ours]}, nowhere[0]]);
    let (j, v) = run("summary", "en", json!({"points": points, "invented": 3})).await;
    assert_eq!((j["status"].as_str(), &j["discarded"], &v["discarded"]), (Some("done"), &json!(1), &json!(1)), "{j} {v}");
    assert_eq!((&j["invented"], &v["invented"]), (&json!(3), &json!(3)));
    // Without a word from the worker about the numbers nothing is said about them.
    let (_, v) = run("translation", "en", json!({"segments": [{"segment_id": ours, "text": "x"}]})).await;
    assert!(v["status"] == "done" && v.get("numbers_differ").is_none(), "{v}");
}

#[tokio::test]
async fn an_out_of_date_translation_leaves_only_when_somebody_asks_for_it() {
    let (site, a) = office().await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let made = a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let ids: Vec<Value> = work.context["segments"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
    let lines: Vec<Value> = ids.iter().map(|id| json!({"segment_id": id, "text": "in March"})).collect();
    // Numbers that differ: only lines of this item, and only as long as they are the machine's.
    let differ = json!([ids[0], "00000000-0000-4000-8000-000000000000"]);
    assert_eq!(work.result(json!({"segments": lines, "numbers_differ": differ})).await.0, 204);
    let shown = format!("/renditions/{}", made["id"].as_str().unwrap());
    assert_eq!(a.viewer.get(&shown).await.ok()["numbers_differ"], json!([ids[0]]));
    let exports = format!("/items/{item}/exports");
    let body = |allow: bool| json!({"format": "docx", "rendition_id": made["id"], "allow_stale": allow});
    // Asked for while it was up to date, and out of date when the worker takes it.
    let early = a.operator.post(&exports, body(false)).await.ok();
    let segment = format!("/segments/{}", ids[0].as_str().unwrap());
    a.operator.patch(&segment, json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    assert!(site.claim(&["export"]).await.is_none());
    let v = a.operator.get(&format!("/jobs/{}", early["id"].as_str().unwrap())).await.ok();
    assert_eq!((v["status"].as_str(), v["error"]["code"].as_str()), (Some("failed"), Some("rendition_stale")), "{v}");

    a.operator.post(&exports, body(false)).await.refused(409, "rendition_stale");
    a.operator.post(&exports, json!({"format": "docx", "rendition_id": made["id"]})).await.refused(409, "rendition_stale");
    a.operator.post(&exports, body(true)).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["rendition"]["stale"], true, "the paper can say so");
    let audited = site.text("SELECT detail FROM audit_log WHERE action = 'export.requested' ORDER BY seq DESC LIMIT 1").await;
    assert_eq!(serde_json::from_str::<Value>(&audited).unwrap()["out_of_date"], true);
    // Whoever goes over the lines whose source changed makes it current again.
    let line = format!("/renditions/{}/segments/{}", made["id"].as_str().unwrap(), ids[0].as_str().unwrap());
    a.operator.patch(&line, json!({"text": "when do you pay the invoice", "expected_revision": 1})).await.ok();
    a.operator.post(&exports, body(false)).await.ok();
    assert_eq!(a.viewer.get(&shown).await.ok()["numbers_differ"], json!([]));
}

/// Finding C-5 of the audit was about the worker: what it sends is kept with the first revision and shown.
#[tokio::test]
async fn both_calls_behind_a_segment_are_kept() {
    let (site, a) = office().await;
    let item = a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok()["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    let first = work.transcribe(meta("ms")).await.1["model_call_id"].clone();
    let mut again = meta("ms");
    again["pass"] = "second".into();
    let second = work.transcribe(again).await.1["model_call_id"].clone();
    let segment = json!({"start_ms": 0, "end_ms": 900, "speaker": "Speaker 1", "language": "ms", "text": "satu", "words": [], "flags": [],
        "model_call_id": first, "second_model_call_id": second});
    assert_eq!(work.result(json!({"duration_ms": 4000, "languages": ["ms"], "segments": [segment]})).await.0, 204);
    let id = a.operator.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    let v = a.operator.get(&format!("/segments/{id}/lineage")).await.ok();
    let one = &v["revisions"][0];
    assert_eq!((&one["model_call"]["id"], &one["second_model_call"]["id"]), (&first, &second), "{v}");
}

#[tokio::test]
async fn no_closing_says_that_something_was_read_back() {
    let (site, a) = office().await;
    let v = a.operator.get("/templates").await.ok();
    let claims = |closing: &str| {
        let closing = closing.to_lowercase();
        ["has been read back", "telah dibacakan semula"].iter().any(|c| closing.contains(c))
    };
    for t in v["items"].as_array().unwrap() {
        assert!(!claims(t["closing"].as_str().unwrap()), "{t}");
    }
    let old = "Pernyataan ini telah dibacakan semula kepada saya dalam bahasa yang saya fahami. Saya telah diberi peluang membetulkannya dan ia adalah rekod yang benar tentang apa yang saya katakan.";
    // A statement from before that goes back to draft gets the new text, and an own text stays.
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let neutral =
        async |text: &str| site.text(&format!("SELECT neutral_template(jsonb_build_object('closing', '{text}'))->>'closing'")).await;
    assert!(!claims(&neutral(old).await) && claims(old));
    assert_eq!(neutral("Sekian, terima kasih").await, "Sekian, terima kasih");
    let made =
        a.operator.post(&format!("/items/{item}/statements"), json!({"template_id": v["items"][0]["id"], "language": "ms"})).await.ok();
    assert!(!claims(made["template"]["closing"].as_str().unwrap()));
}

#[tokio::test]
async fn a_signature_has_to_be_seen() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = crate::handover::room(&site, &root).await;
    let mut body = crate::handover::signature("officer", 2);
    let sign = async |body: &Value| r.a.operator.post(&r.path("sign"), body.clone()).await;
    let blank = {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, 200, 80);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&[255; 200 * 80]).unwrap();
        out
    };
    let mut cut = B64.decode(crate::handover::PNG).unwrap();
    cut.truncate(cut.len() / 2);
    for (image, code) in [(blank, "signature_not_visible"), (cut, "signature_unreadable"), (b"no picture".to_vec(), "signature_unreadable")]
    {
        body["image_png_base64"] = B64.encode(image).into();
        sign(&body).await.refused(400, code);
    }
    body["image_png_base64"] = crate::handover::PNG.into();
    sign(&body).await.ok();
    // A picture from before that nobody can open does not stop a pack.
    ask(&r.a.admin, &r.item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
}

#[tokio::test]
async fn a_disposal_says_whether_the_files_are_gone() {
    let (site, a) = office().await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    let file = site.blob_path(&site.text("SELECT original_blob_id::text FROM items").await);
    a.admin.patch(&path, json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
    // Something is in the way of removing it.
    let kept = std::fs::read(&file).unwrap();
    let step = site.step_up(&a.admin).await;
    a.admin.post(&format!("{path}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
    assert_eq!(a.admin.get(&path).await.ok()["disposal"]["files_removed"], true);
    std::fs::write(&file, kept).unwrap();
    let v = a.admin.get(&path).await.ok();
    assert_eq!((&v["disposal"]["files_removed"], &v["disposal"]["valid"]), (&json!(false), &json!(true)));
    a.admin.post(&format!("{path}/exports"), json!({"format": "disposal_certificate"})).await.ok();
    let context = site.claim(&["export"]).await.unwrap().context;
    assert_eq!(context["disposal"]["files_removed"], false);
    assert_eq!(context["audit_check"]["department"]["valid"], true);
}

#[tokio::test]
async fn a_pack_that_lacks_a_file_is_not_made_and_not_confirmed() {
    let (site, a) = office().await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    ask(&a.admin, &item).await;
    let work = site.claim(&["export"]).await.unwrap();
    for name in ["transcript.pdf", "transcript.docx", "transcript.json", "section-90a-particulars.pdf"] {
        let (status, v) = deliver_without(&work, &[name]).await;
        assert!(status == 400 && v["error"]["message"].as_str().unwrap().contains(name), "{name}: {v}");
    }
    assert_eq!(deliver(&work).await.0, 204);
    let id = job(&a.admin, &item, "export").await["id"].as_str().unwrap().to_owned();
    let pack = a.admin.get(&format!("/exports/{id}/file")).await.file();
    // As a faulty Echoes would have signed it: a file is neither there nor in the list, but the list of what must be there has it.
    let mut files = crate::records::members(&pack);
    files.retain(|f| f.0 != "transcript.pdf");
    let manifest = &mut files.iter_mut().find(|f| f.0 == "manifest.json").unwrap().1;
    let mut v: Value = serde_json::from_slice(manifest).unwrap();
    v["files"].as_array_mut().unwrap().retain(|f| f["path"] != "transcript.pdf");
    *manifest = serde_json::to_vec(&v).unwrap();
    let signature = site.state.signing.sign(manifest).into_bytes();
    files.iter_mut().find(|f| f.0 == "manifest.sig").unwrap().1 = signature;
    let zip = site.dir.path().join("lacking.zip");
    std::fs::write(&zip, crate::records::zipped(files)).unwrap();
    let said = crate::records::python(&site, &zip);
    assert_eq!(said, crate::records::page(&site, &zip));
    assert_eq!((said.verdict.as_str(), said.problems), ("Changed or damaged", vec!["Missing: transcript.pdf".to_owned()]));
}
