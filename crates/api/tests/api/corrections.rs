//! What people corrected in a translation, through changes of the source and new translations (C-2), answers with more than was
//! asked for (C-11), and several long refusals within one job (C-13).

use crate::common::*;
use serde_json::{Value, json};

struct Case {
    site: Site,
    a: Office,
    item: String,
    segments: Vec<String>,
}
impl Case {
    /// A text of three lines.
    async fn new() -> Self {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        let v = a.operator.upload_as(&a.workspace, "Notes", "internal", "notes.txt", b"satu\ndua\ntiga").await.ok();
        let item = v["id"].as_str().unwrap().to_owned();
        let work = site.claim(&["ingest_document"]).await.unwrap();
        let line = |n: usize, text: &str| json!({"text": text, "language": "ms", "locator": format!("line {n}"), "words": [], "flags": []});
        let text = json!({"segments": [line(1, "satu"), line(2, "dua"), line(3, "tiga")], "languages": ["ms"], "warnings": []});
        assert_eq!(work.result(text).await.0, 204);
        let all = a.viewer.get(&format!("/items/{item}/segments")).await.ok();
        let segments = all["items"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_owned()).collect();
        Self { site, a, item, segments }
    }
    /// Has the item translated; the machine says "<name> <number of the line>".
    async fn translated(&self, name: &str) -> String {
        let ask = json!({"kind": "translation", "language": "en"});
        let made = self.a.operator.post(&format!("/items/{}/renditions", self.item), ask).await.ok()["id"].as_str().unwrap().to_owned();
        let work = self.site.claim(&["translate"]).await.unwrap();
        let lines: Vec<Value> =
            self.segments.iter().enumerate().map(|(n, id)| json!({"segment_id": id, "text": format!("{name} {}", n + 1)})).collect();
        assert_eq!(work.result(json!({"segments": lines})).await.0, 204);
        made
    }
    async fn correct(&self, rendition: &str, line: usize, text: &str, seen: i32) {
        let path = format!("/renditions/{rendition}/segments/{}", self.segments[line]);
        self.a.operator.patch(&path, json!({"text": text, "expected_revision": seen})).await.ok();
    }
    async fn source(&self, line: usize, text: &str, seen: i32) {
        self.a.operator.patch(&format!("/segments/{}", self.segments[line]), json!({"text": text, "expected_revision": seen})).await.ok();
    }
    /// What the worker gets for a translated file: text, edited, stale and source_revision of each line.
    async fn for_file(&self) -> Vec<(String, bool, bool, i64)> {
        let ask = json!({"kind": "translated_file", "language": "en"});
        self.a.operator.post(&format!("/items/{}/renditions", self.item), ask).await.ok();
        let work = self.site.claim(&["translate_file"]).await.unwrap();
        let lines = work.context["translations"].as_array().unwrap().clone();
        assert!(lines.iter().map(|l| l["segment_id"].as_str().unwrap()).eq(self.segments.iter().map(String::as_str)), "{lines:?}");
        let blob = work.blob("translated_file", b"one").await;
        assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
        lines.iter().map(said).collect()
    }
}
fn said(l: &Value) -> (String, bool, bool, i64) {
    let flag = |f: &str| l[f].as_bool().unwrap();
    (l["text"].as_str().unwrap().to_owned(), flag("edited"), flag("stale"), l["source_revision"].as_i64().unwrap())
}
fn line(text: &str, edited: bool, stale: bool, source: i64) -> (String, bool, bool, i64) {
    (text.to_owned(), edited, stale, source)
}

#[tokio::test]
async fn corrections_go_with_the_line_and_not_with_the_whole_text() {
    let c = Case::new().await;
    let first = c.translated("first").await;
    c.correct(&first, 1, "PAID RM500.00", 1).await;
    // Another line of the source is changed: only that one is out of date.
    c.source(0, "satu lagi", 1).await;
    let wanted = [line("first 1", false, true, 1), line("PAID RM500.00", true, false, 1), line("first 3", false, false, 1)];
    assert_eq!(c.for_file().await, wanted);
    // The export of the translation says the same.
    let body = json!({"format": "docx", "rendition_id": first, "allow_stale": true});
    c.a.operator.post(&format!("/items/{}/exports", c.item), body).await.ok();
    let work = c.site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["rendition"]["segments"].as_array().unwrap().iter().map(said).collect::<Vec<_>>(), wanted);
    // The corrected line itself: the words of the person are kept, and named as out of date.
    c.source(1, "dua lagi", 1).await;
    assert_eq!(c.for_file().await[1], line("PAID RM500.00", true, true, 1));
}

#[tokio::test]
async fn a_new_translation_keeps_what_people_corrected() {
    let c = Case::new().await;
    let first = c.translated("first").await;
    c.correct(&first, 1, "two, by hand", 1).await;
    c.correct(&first, 2, "three, by hand", 1).await;
    c.source(0, "satu lagi", 1).await;
    c.source(2, "tiga lagi", 1).await;
    let second = c.translated("second").await;
    let v = c.a.operator.get(&format!("/renditions/{second}")).await.ok();
    let wanted = [line("second 1", false, false, 2), line("two, by hand", true, false, 1), line("second 3", false, false, 2)];
    assert_eq!(v["segments"].as_array().unwrap().iter().map(said).collect::<Vec<_>>(), wanted);
    assert_eq!((&v["stale"], &v["corrections_left"]), (&json!(false), &json!([c.segments[2]])), "{v}");
    assert_eq!(c.for_file().await, wanted);
    // Who wrote it, and what the machine said this time.
    let history = c.a.operator.get(&format!("/renditions/{second}/segments/{}/history", c.segments[1])).await.ok()["items"].clone();
    assert_eq!((&history[0]["text"], &history[1]["text"]), (&json!("second 2"), &json!("two, by hand")), "{history}");
    assert_eq!(history[1]["author"]["id"], c.a.operator.id.as_str());
    let detail = c
        .site
        .text("SELECT detail FROM audit_log WHERE action = 'rendition.created' AND detail LIKE '%translation%' ORDER BY seq DESC LIMIT 1")
        .await;
    assert_eq!(serde_json::from_str::<Value>(&detail).unwrap()["corrections"], json!({"kept": 1, "left": 1}), "{detail}");
    // Corrected again in the new one: that is the latest.
    c.correct(&second, 1, "two, once more", 2).await;
    assert_eq!(c.for_file().await[1], line("two, once more", true, false, 1));
    let third = c.translated("third").await;
    let v = c.a.operator.get(&format!("/renditions/{third}")).await.ok();
    assert_eq!(said(&v["segments"][1]), line("two, once more", true, false, 1));
    // Another language has corrections of its own.
    let ask = json!({"kind": "translated_file", "language": "ta"});
    c.a.operator.post(&format!("/items/{}/renditions", c.item), ask).await.ok();
    assert_eq!(c.site.claim(&["translate_file"]).await.unwrap().context["translations"], json!([]));
    // The records still say what the log says.
    let body = json!({"format": "docx", "rendition_id": third});
    c.a.operator.post(&format!("/items/{}/exports", c.item), body).await.ok();
    assert_eq!(c.site.claim(&["export"]).await.unwrap().context["rendition"]["id"], third.as_str());
}

/// From before corrections went into the next translation: the later one is of a machine only.
#[tokio::test]
async fn an_earlier_correction_goes_before_a_later_machine() {
    let c = Case::new().await;
    let first = c.translated("first").await;
    c.correct(&first, 1, "two, by hand", 1).await;
    let second = c.translated("second").await;
    let sql = "SET edited = false, edited_by = NULL, edited_at = NULL, text_sealed = NULL, revision = 1";
    c.site.tamper(&format!("DELETE FROM rendition_line_revisions WHERE rendition_id = '{second}'; UPDATE rendition_segments {sql} WHERE rendition_id = '{second}'")).await;
    let wanted = [line("second 1", false, false, 1), line("two, by hand", true, false, 1), line("second 3", false, false, 1)];
    assert_eq!(c.for_file().await, wanted);
}

#[tokio::test]
async fn what_was_not_asked_for_is_dropped() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let more = json!({"gaps": [{"question": "Who?", "why": "x", "score": 1}], "points": [], "entities": [], "blocks": [], "note": "x"});
    for (kind, purpose, wanted) in [
        ("summary", "summary", json!({"points": []})),
        ("extraction", "extract", json!({"entities": [], "gaps": [{"question": "Who?", "why": "x"}]})),
    ] {
        a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": kind, "language": "en"})).await.ok();
        let work = site.claim(&[kind]).await.unwrap();
        site.google.answer(200, google_text(&more.to_string()));
        let ask = json!({"purpose": purpose, "input": {"language": "en", "segments": [{"id": "s1", "text": "bayar invois"}]}});
        let (status, v) = work.call("generate", ask).await;
        assert_eq!((status, &v["output"]), (200, &wanted), "{v}");
    }
}

#[tokio::test]
async fn several_long_refusals_within_one_job_cost_no_attempt() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok();
    let meta = |start: i64| json!({"start_ms": start, "duration_ms": 4000, "language_hints": ["ms"], "diarize": true, "pass": "primary"});
    let wait = |code: i64, seconds: i64| json!({"error": {"code": code, "message": "x", "details": [{"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": format!("{seconds}s")}]}});
    // All three are sent before the first of them is refused.
    site.google.pause(300);
    for round in 0..6 {
        let work = site.claim(&["ingest_media"]).await.expect("it is handed out again");
        assert_eq!(work.job["attempt"], 1, "round {round}");
        // Parts of the recording side by side, each refused for another time. The longest counts, in whatever order they come.
        let waits = if round % 2 == 0 { [(429, 121), (503, 3600), (429, 600)] } else { [(503, 3600), (429, 600), (429, 121)] };
        for (code, seconds) in waits {
            site.google.answer(code, wait(code.into(), seconds));
        }
        let (x, y, z) = tokio::join!(work.transcribe(meta(0)), work.transcribe(meta(4000)), work.transcribe(meta(8000)));
        for (status, v) in [x, y, z] {
            assert!(
                matches!((status, v["error"]["code"].as_str()), (429, Some("model_busy")) | (503, Some("model_unavailable"))),
                "{status} {v}"
            );
        }
        let code = if round % 2 == 0 { "model_busy" } else { "model_unavailable" };
        assert_eq!(work.call("fail", json!({"code": code, "message": "x", "retryable": true})).await.0, 204);
        // The other parts say the same once more; the job is not theirs any longer.
        assert_eq!(work.call("fail", json!({"code": code, "message": "x", "retryable": true})).await.0, 410);
        let left = site.count("SELECT extract(epoch FROM run_after - now())::bigint FROM jobs WHERE kind = 'ingest_media'").await;
        assert!((3500..=3600).contains(&left), "{left}");
        assert!(site.claim(&["ingest_media"]).await.is_none());
        site.sql("UPDATE jobs SET run_after = now(), provider_until = now()").await;
        site.state.places.resume();
    }
    assert_eq!(site.count("SELECT attempt::bigint FROM jobs WHERE kind = 'ingest_media'").await, 0);
}
