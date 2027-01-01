//! The other reading of words in dispute, from the worker to the evidence pack. See CONTRACT section 25.

use crate::common::*;
use crate::packs::{ask, deliver, open};
use serde_json::{Value, json};
use std::io::Read;

/// Two segments. In the first "RM 8,000.00" is in dispute, in the second a word that the other model did not hear.
fn segments() -> Value {
    let word = |t: &str, s: i64, more: Value| {
        let mut w = json!({"t": t, "s": s, "e": s + 300});
        w.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        w
    };
    json!([
        {"start_ms": 0, "end_ms": 1900, "speaker": "Speaker 1", "language": "ms", "text": "bayar RM 8,000.00 sahaja", "flags": ["disagreement", "second_request", "from_a_newer_worker"], "words": [
            word("bayar", 0, json!({})), word("RM", 400, json!({"d": true, "alt": "RM 3,000.00", "alt_from": "second_model"})),
            word("8,000.00", 800, json!({"d": true, "alt_span": true})), word("sahaja", 1200, json!({}))]},
        {"start_ms": 2000, "end_ms": 3900, "speaker": "Speaker 1", "language": "ms", "text": "memang lulus", "flags": ["disagreement"], "words": [
            word("memang", 2000, json!({"d": true, "alt": "", "alt_from": "second_model"})), word("lulus", 2400, json!({}))]},
    ])
}
async fn ingested(site: &Site, a: &Office) -> String {
    let item = a.operator.upload(&a.workspace, "One", "internal", b"RIFFdata of a recording").await.ok()["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    assert_eq!(work.result(json!({"duration_ms": 4000, "languages": ["ms"], "segments": segments()})).await.0, 204);
    item
}
async fn read(who: &Person, item: &str) -> Value {
    who.get(&format!("/items/{item}/segments")).await.ok()
}
fn path(segment: &Value) -> String {
    format!("/segments/{}", segment["id"].as_str().unwrap())
}
/// The places with another reading, as at, count, text, disputed, alt.
fn readings(list: &Value) -> Value {
    list.as_array().unwrap().iter().map(|r| json!([r["at"], r["count"], r["text"], r["disputed"], r["alt"]])).collect()
}

#[tokio::test]
async fn the_other_reading_is_kept_from_the_worker_to_the_history() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    // What cannot be right is refused as a whole.
    a.operator.upload(&a.workspace, "Zero", "internal", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    for (field, value) in
        [("alt", json!("x".repeat(201))), ("alt", json!("RM\u{1b}[2J")), ("alt_from", json!("somebody")), ("alt", Value::Null)]
    {
        let mut bad = segments();
        bad[0]["words"][1][field] = value;
        let r = work.result(json!({"duration_ms": 4000, "segments": bad})).await;
        assert!(r.0 == 400 && r.1.to_string().contains("invalid_result"), "{field}: {} {}", r.0, r.1);
    }
    site.sql("DELETE FROM jobs").await;

    let item = ingested(&site, &a).await;
    let v = read(&a.viewer, &item).await;
    let (first, second) = (v["items"][0].clone(), v["items"][1].clone());
    assert_eq!(v["open_marks"], 3);
    assert_eq!(first["words"][1], json!({"t": "RM", "s": 400, "e": 700, "d": true, "alt": "RM 3,000.00", "alt_from": "second_model"}));
    assert_eq!((&first["words"][2]["alt_span"], &second["words"][0]["alt"]), (&json!(true), &json!("")));
    assert!(first["words"][0].get("alt").is_none());
    assert_eq!(first["flags"], json!(["disagreement", "second_request", "from_a_newer_worker"]));
    assert_eq!(site.count("SELECT count(*) FROM segment_revisions r WHERE position('3,000.00'::bytea IN words_sealed) > 0").await, 0);

    // A cut beside the disputed words leaves the reading alone.
    let apart = a.operator.post(&format!("{}/split", path(&first)), json!({"at_char": 5, "expected_revision": 1})).await.ok();
    assert_eq!((&apart["items"][1]["words"][0]["alt"], &apart["items"][1]["words"][1]["alt_span"]), (&json!("RM 3,000.00"), &json!(true)));
    let first = a.operator.post(&format!("{}/merge-next", path(&first)), json!({"expected_revision": 2})).await.ok();
    assert_eq!(
        (&first["words"][1]["alt"], &first["flags"]),
        (&json!("RM 3,000.00"), &json!(["second_request", "from_a_newer_worker", "disagreement"]))
    );
    // Through them it would stand on half of a run, so the words stay in dispute without it.
    let cut = a.operator.post(&format!("{}/split", path(&first)), json!({"at_char": 8, "expected_revision": 3})).await.ok();
    for half in [&cut["items"][0]["words"][1], &cut["items"][1]["words"][0]] {
        assert!(half["d"] == true && half.get("alt").is_none() && half.get("alt_span").is_none(), "{half}");
    }
    let whole = a.operator.post(&format!("{}/merge-next", path(&first)), json!({"expected_revision": 4})).await.ok();
    assert_eq!((whole["words"][1].get("alt"), &whole["words"][2]["d"], &whole["flags"]), (None, &json!(true), &first["flags"]));
    assert_eq!(read(&a.viewer, &item).await["open_marks"], 3);

    a.operator.patch(&path(&first), json!({"accept_words": true, "expected_revision": 5})).await.ok();
    // Keeping what stands settles it as well.
    let kept = a.operator.patch(&path(&second), json!({"accept_words": true, "expected_revision": 1})).await.ok();
    assert_eq!((kept["words"][0].get("alt"), kept["words"][0].get("d")), (None, None));
    assert_eq!(read(&a.viewer, &item).await["open_marks"], 0);
    // The history still shows both.
    let lineage = a.viewer.get(&format!("{}/lineage", path(&first))).await.ok();
    assert_eq!(readings(&lineage["revisions"][0]["other_readings"]), json!([[1, 2, "RM 8,000.00", true, "RM 3,000.00"]]));
    let last = lineage["revisions"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((&last["source"], &last["action"], &last["other_readings"]), (&json!("human"), &json!("accepted"), &json!([])));
    let lineage = a.viewer.get(&format!("{}/lineage", path(&second))).await.ok();
    assert_eq!(readings(&lineage["revisions"][0]["other_readings"]), json!([[0, 1, "memang", true, ""]]));
}

#[tokio::test]
async fn one_place_is_settled_or_edited_and_the_others_stay() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = ingested(&site, &a).await;
    let v = read(&a.operator, &item).await;
    let first = a.operator.post(&format!("{}/merge-next", path(&v["items"][0])), json!({"expected_revision": 1})).await.ok();
    // The run of the amount begins at 1, the single word at 4.
    let place = path(&first);
    let send = |body: Value| a.operator.patch(&place, body);
    for (at, more) in [
        (json!([0]), json!({})),
        (json!([2]), json!({})),
        (json!([4, 9]), json!({})),
        (json!([4]), json!({"text": "x"})),
        (json!([4]), json!({"accept_words": true})),
    ] {
        let mut body = json!({"accept_at": at, "expected_revision": 2});
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        send(body).await.refused(400, "invalid_request");
    }
    let kept = send(json!({"accept_at": [4], "expected_revision": 2})).await.ok();
    assert_eq!((kept["revision"].clone(), &kept["words"][1]["alt"], kept["words"][4].get("d")), (json!(3), &json!("RM 3,000.00"), None));
    assert!(kept["flags"].as_array().unwrap().contains(&json!("disagreement")));
    assert_eq!(read(&a.viewer, &item).await["open_marks"], 2);
    let detail: String = site.text("SELECT detail FROM audit_log WHERE action = 'segment.accepted'").await;
    assert_eq!(serde_json::from_str::<Value>(&detail).unwrap()["accept_at"], json!([4]));

    // Changing a part of the run says nothing about the rest of it.
    let edited = send(json!({"text": "bayar RM 5,000.00 sahaja memang lulus", "expected_revision": 3})).await.ok();
    assert_eq!(a.viewer.post("/search", json!({"q":"5,000.00"})).await.ok()["items"][0]["item_id"], item);
    assert_eq!(a.viewer.post("/search", json!({"q":"8,000.00"})).await.ok()["items"], json!([]));
    assert_eq!((&edited["words"][1]["d"], edited["words"][1].get("alt"), edited["words"][2].get("d")), (&json!(true), None, None));
    assert_eq!(read(&a.viewer, &item).await["open_marks"], 1);
    let lineage = a.viewer.get(&format!("{}/lineage", path(&first))).await.ok();
    let revisions = lineage["revisions"].as_array().unwrap();
    assert_eq!(readings(&revisions[1]["other_readings"]), json!([[1, 2, "RM 8,000.00", true, "RM 3,000.00"], [4, 1, "memang", true, ""]]));
    assert_eq!((&revisions[2]["action"], &revisions[2]["source"]), (&json!("accepted"), &json!("human")));
    assert_eq!(readings(&revisions[2]["other_readings"]), json!([[1, 2, "RM 8,000.00", true, "RM 3,000.00"]]));

    // Taking the other reading as a whole is an ordinary edit that settles it.
    let item = ingested(&site, &a).await;
    let first = read(&a.operator, &item).await["items"][0].clone();
    let taken = a.operator.patch(&path(&first), json!({"text": "bayar RM 3,000.00 sahaja", "expected_revision": 1})).await.ok();
    assert!(taken["words"].as_array().unwrap().iter().all(|w| w.get("d").is_none()), "{taken}");
    assert_eq!(taken["flags"], json!(["second_request", "from_a_newer_worker"]));
}

#[tokio::test]
async fn models_get_the_main_reading_and_exports_get_both() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = ingested(&site, &a).await;
    for (kind, job) in [("translation", "translate"), ("summary", "summary"), ("extraction", "extraction")] {
        a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": kind, "language": "en"})).await.ok();
        let context = site.claim(&[job]).await.unwrap().context;
        let all = context.to_string();
        assert!(!all.contains("3,000.00") && !all.contains("\"alt"), "{all}");
        assert_eq!(context["segments"][0]["text"], "bayar RM 8,000.00 sahaja");
        assert_eq!(
            (&context["segments"][0]["disputed"], &context["segments"][1]["disputed"]),
            (&json!(["RM 8,000.00"]), &json!(["memang"]))
        );
    }
    a.admin.post(&format!("/items/{item}/exports"), json!({"format": "txt"})).await.ok();
    let context = site.claim(&["export"]).await.unwrap().context;
    let mut shown = read(&a.viewer, &item).await["items"].clone();
    // Who edited last is for the page. Exports have the history where it belongs.
    for s in shown.as_array_mut().unwrap() {
        s.as_object_mut().unwrap().remove("last_edit");
    }
    assert_eq!(context["segments"], shown);
}

#[tokio::test]
async fn a_certificate_covers_the_other_readings_and_older_ones_still_hold() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = ingested(&site, &a).await;
    let v = read(&a.admin, &item).await;
    a.admin.certify(&item).await.ok();
    let job = ask(&a.admin, &item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
    let mut pack = open(&site, &a.admin, &job).await;
    let marks = [json!([[1, 2, "RM 8,000.00", true, "RM 3,000.00", "second_model"]]), json!([[0, 1, "memang", true, "", "second_model"]])];
    let lines = |marks: Option<&[Value; 2]>| -> Vec<Value> {
        let line = |(n, s): (usize, &Value)| {
            let mut l = json!([s["id"], 1, s["start_ms"], s["end_ms"], "Speaker 1", null, null, s["text"]]);
            marks.iter().for_each(|m| l.as_array_mut().unwrap().push(m[n].clone()));
            l
        };
        v["items"].as_array().unwrap().iter().enumerate().map(line).collect()
    };
    assert_eq!(pack.json("transcript.canonical.json"), json!({"format": "echoes-transcript-v2", "segments": lines(Some(&marks))}));
    let manifest = pack.json("manifest.json");
    assert_eq!((&manifest["certification"]["transcript_format"], &manifest["moment"]["transcript_format"]), (&json!(2), &json!(2)));
    assert_eq!(readings(&pack.json("revisions.json")["segments"][0]["revisions"][0]["other_readings"])[0][4], "RM 3,000.00");

    // A certificate from before this keeps the form it was made in, down to the last byte.
    let old = serde_json::to_string(&lines(None)).unwrap();
    site.tamper(&format!("UPDATE certifications SET transcript_format = NULL, transcript_sha256 = '{}'", sha256(old.as_bytes()))).await;
    let job = ask(&a.admin, &item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
    let bytes = a.admin.get(&format!("/exports/{job}/file")).await.file();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut text = |name: &str| {
        let mut out = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
        out
    };
    assert_eq!(text("transcript.canonical.json"), old);
    let manifest: Value = serde_json::from_str(&text("manifest.json")).unwrap();
    assert_eq!(manifest["certification"]["transcript_sha256"], manifest["moment"]["transcript_sha256"]);
    assert_eq!(manifest["certification"]["transcript_format"], 1);
}

#[tokio::test]
async fn the_end_of_a_key_is_shown_only_when_there_is_enough_of_it() {
    for (key, last) in [("short-key", Value::Null), ("AIzaSyA-long-enough-7788", json!("7788"))] {
        let site = Site::with(&[("GEMINI_API_KEY", key)]).await;
        let root = site.setup().await;
        let v = root.get("/settings/ai").await.ok();
        assert_eq!((&v["configured"], &v["source"], &v["last4"]), (&json!(true), &json!("environment"), &last));
    }
}
