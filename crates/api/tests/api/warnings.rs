//! Warnings about a source: stored, settled by a person, in the way of certifying, and part of the evidence.

use crate::common::*;
use serde_json::{Value, json};
use std::io::Read;

fn damaged() -> Value {
    json!([
        {"code": "media_incomplete", "serious": true, "params": {"expected_ms": 120000, "decoded_ms": 74000, "title": "words of the witness"}},
        {"code": "join_uncertain", "serious": true, "params": {"at_ms": [1000, 2000]}},
        {"code": "low_audio", "serious": false},
    ])
}
async fn upload(site: &Site, by: &Person, workspace: &str, warnings: Value) -> String {
    let id = by.upload(workspace, "Interview", "internal", b"RIFF").await.ok()["id"].as_str().unwrap().to_owned();
    site.transcribed_with(&id, warnings).await;
    id
}
fn id_of<'a>(item: &'a Value, code: &str) -> &'a str {
    item["warnings"].as_array().unwrap().iter().find(|w| w["code"] == code).unwrap()["id"].as_str().unwrap()
}

#[tokio::test]
async fn serious_warnings_must_be_settled_before_certifying() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let id = upload(&site, &a.operator, &a.workspace, damaged()).await;
    let path = format!("/items/{id}");
    let item = a.viewer.get(&path).await.ok();
    assert_eq!((item["open_warnings"].as_i64(), item["warnings"].as_array().unwrap().len()), (Some(2), 3));
    assert_eq!(a.viewer.get("/items").await.ok()["items"][0]["open_warnings"], 2);
    let first = &item["warnings"][0];
    // Only numbers are kept, and it shows that something was left out.
    assert_eq!(first["params"], json!({"expected_ms": 120000, "decoded_ms": 74000, "shortened": true}));
    assert_eq!((first["acknowledged_by"].clone(), first["note"].clone()), (Value::Null, Value::Null));
    a.admin.certify(&id).await.refused(409, "warnings_open");

    let ack = |code: &str| format!("{path}/warnings/{}/acknowledge", id_of(&item, code));
    let note = json!({"note": "Compared with the paper notes of Puan Lim"});
    a.viewer.post(&ack("media_incomplete"), note.clone()).await.refused(403, "forbidden");
    b.admin.post(&ack("media_incomplete"), note.clone()).await.refused(404, "not_found");
    root.post(&ack("media_incomplete"), note.clone()).await.refused(404, "not_found");
    a.operator.post(&ack("media_incomplete"), json!({"note": " "})).await.refused(400, "invalid_request");
    // A warning of another item is not found under this one.
    let other = upload(&site, &a.operator, &a.workspace, json!([])).await;
    a.operator.post(&ack("media_incomplete").replace(&id, &other), note.clone()).await.refused(404, "not_found");
    let v = a.operator.post(&ack("media_incomplete"), note.clone()).await.ok();
    assert_eq!((v["open_warnings"].as_i64(), v["warnings"][0]["acknowledged_by"]["id"].as_str()), (Some(1), Some(a.operator.id.as_str())));
    assert_eq!(v["warnings"][0]["note"], note["note"]);
    a.admin.post(&ack("media_incomplete"), note.clone()).await.refused(409, "already_acknowledged");
    a.admin.certify(&id).await.refused(409, "warnings_open");
    a.admin.post(&ack("join_uncertain"), json!({"note": "Listened to both joins"})).await.ok();
    // The informational one may stay open. Acknowledging is not an edit, so the second-person rule is untouched.
    a.admin.certify(&id).await.ok();

    // The log has code and numbers, never the note.
    let log = a.admin.get(&format!("/audit?department_id={}&action=item.warning_acknowledged", a.department)).await.ok();
    let detail = &log["items"][1]["detail"];
    assert_eq!((detail["code"].as_str(), detail["params"]["decoded_ms"].as_i64()), (Some("media_incomplete"), Some(74000)));
    for table in ["audit_log", "item_warnings", "system_events", "jobs"] {
        for word in ["Puan Lim", "words of the witness"] {
            assert_eq!(site.count(&format!("SELECT count(*) FROM {table} t WHERE t::text LIKE '%{word}%'")).await, 0, "{word} in {table}");
        }
    }
    // The application cannot rewrite what the worker found.
    let app = sqlx::PgPool::connect(&site.app_url).await.unwrap();
    let error = sqlx::raw_sql("UPDATE item_warnings SET serious = false").execute(&app).await.unwrap_err();
    assert!(error.to_string().contains("permission denied"), "{error}");
}

#[tokio::test]
async fn a_new_pass_replaces_warnings_and_the_log_keeps_the_old_ones() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let id = upload(&site, &a.operator, &a.workspace, damaged()).await;
    let path = format!("/items/{id}");
    let old = a.viewer.get(&path).await.ok();
    a.operator.post(&format!("{path}/reprocess"), json!({"options": {"diarize": true}})).await.ok();
    // While the new pass runs, the old text and its warnings are still what people see.
    assert_eq!(a.viewer.get(&path).await.ok()["open_warnings"], 2);
    site.transcribed_with(&id, json!([{"code": "other_audio_tracks", "params": {"tracks": 2}}])).await;
    let v = a.viewer.get(&path).await.ok();
    assert_eq!(
        (v["warnings"].as_array().unwrap().len(), v["warnings"][0]["code"].as_str(), v["warnings"][0]["serious"].clone()),
        (1, Some("other_audio_tracks"), json!(true))
    );
    let gone = format!("{path}/warnings/{}/acknowledge", id_of(&old, "media_incomplete"));
    a.operator.post(&gone, json!({"note": "too late"})).await.refused(404, "not_found");
    let log = a.admin.get(&format!("/audit?department_id={}&action=item.processed", a.department)).await.ok();
    assert_eq!(
        log["items"][1]["detail"]["warnings"][0],
        json!({"warning_id": id_of(&old, "media_incomplete"), "code": "media_incomplete", "serious": true, "params": {"expected_ms": 120000, "decoded_ms": 74000, "shortened": true}})
    );
}

#[tokio::test]
async fn translated_files_carry_their_own_warnings() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let v = a.operator.upload_as(&a.workspace, "Notes", "internal", "notes.txt", b"satu").await.ok();
    let id = v["id"].as_str().unwrap();
    let work = site.claim(&["ingest_document"]).await.unwrap();
    // Bare codes, as workers sent them before, count as information.
    let text = json!({"segments": [{"text": "satu", "language": "ms", "locator": "line 1", "words": [], "flags": []}], "languages": ["ms"], "warnings": ["chart_text_skipped"]});
    assert_eq!(work.result(text).await.0, 204);
    let made = a.operator.post(&format!("/items/{id}/renditions"), json!({"kind": "translated_file", "language": "en"})).await.ok();
    let segment = a.viewer.get(&format!("/items/{id}/segments")).await.ok()["items"][0]["id"].clone();
    let work = site.claim(&["translate_file"]).await.unwrap();
    let told = &work.context["warnings"];
    assert_eq!((told.as_array().unwrap().len(), told[0]["code"].as_str()), (1, Some("chart_text_skipped")), "the file says it as well");
    let blob = work.blob("translated_file", b"one").await;
    let result = json!({"blob_id": blob, "not_written": [segment], "warnings": [{"code": "formula_results_missing", "serious": true, "params": {"cells": 3}}]});
    assert_eq!(work.result(result).await.0, 204);
    let rendition = format!("/renditions/{}", made["id"].as_str().unwrap());
    let r = a.viewer.get(&rendition).await.ok();
    assert_eq!(r["not_written"], json!([segment]));
    assert_eq!(
        (r["warnings"][0]["code"].as_str(), r["warnings"][0]["params"]["cells"].as_i64()),
        (Some("formula_results_missing"), Some(3))
    );
    assert_eq!(a.viewer.get(&format!("{rendition}/file")).await.body.as_ref(), b"one");
    // They are about the translation, so they do not stand in the way of certifying the text.
    let item = a.viewer.get(&format!("/items/{id}")).await.ok();
    assert_eq!(
        (item["open_warnings"].as_i64(), item["warnings"][0]["code"].as_str(), item["warnings"].as_array().unwrap().len()),
        (Some(0), Some("chart_text_skipped"), 1)
    );
    assert_eq!(item["renditions"][0]["warnings"], r["warnings"]);
    a.admin.certify(id).await.ok();
    let ack = format!("/items/{id}/warnings/{}/acknowledge", id_of(&r, "formula_results_missing"));
    a.operator.post(&ack, json!({"note": "Cells are empty in the original too"})).await.ok();
    assert_eq!(a.viewer.get(&rendition).await.ok()["warnings"][0]["acknowledged_by"]["id"], a.operator.id.as_str());
}

#[tokio::test]
async fn exports_packs_and_dashboards_include_warnings() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let id = upload(&site, &a.operator, &a.workspace, damaged()).await;
    let item = a.viewer.get(&format!("/items/{id}")).await.ok();
    let ack = format!("/items/{id}/warnings/{}/acknowledge", id_of(&item, "join_uncertain"));
    a.operator.post(&ack, json!({"note": "Both joins are fine"})).await.ok();
    a.operator.post(&format!("/items/{id}/exports"), json!({"format": "pdf"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    let w = &work.context["warnings"];
    assert_eq!(
        (w.as_array().unwrap().len(), w[0]["code"].as_str(), w[1]["note"].as_str()),
        (3, Some("media_incomplete"), Some("Both joins are fine"))
    );
    assert_eq!(w[1]["acknowledged_by"]["name"], "operator-alpha");

    let job = a.operator.post(&format!("/items/{id}/exports"), json!({"format": "evidence_pack"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["warnings"].as_array().unwrap().len(), 3);
    assert_eq!(crate::packs::deliver(&work).await.0, 204);
    let pack = a.operator.get(&format!("/exports/{}/file", job["id"].as_str().unwrap())).await;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(pack.body.to_vec())).unwrap();
    let mut read = |name: &str| {
        let mut s = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
        s
    };
    let (text, manifest): (String, Value) = (read("warnings.json"), serde_json::from_str(&read("manifest.json")).unwrap());
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (v["warnings"][0]["code"].as_str(), v["warnings"][1]["note"].as_str()),
        (Some("media_incomplete"), Some("Both joins are fine"))
    );
    assert!(manifest["files"].as_array().unwrap().iter().any(|f| f["path"] == "warnings.json" && f["sha256"] == sha256(text.as_bytes())));

    let count =
        |v: &Value, code: &str| v["source_warnings"].as_array().unwrap().iter().find(|w| w["code"] == code).cloned().unwrap_or_default();
    let d = a.viewer.get(&format!("/dashboards/department?department_id={}", a.department)).await.ok();
    assert_eq!(count(&d, "media_incomplete"), json!({"code": "media_incomplete", "serious": true, "count": 1, "open": 1}));
    assert_eq!((count(&d, "join_uncertain")["open"].as_i64(), count(&d, "low_audio")["open"].as_i64()), (Some(0), Some(0)));
    assert!(d["definitions"]["source_warnings"].is_string());
    assert_eq!(count(&root.get("/dashboards/platform").await.ok(), "media_incomplete")["count"], 1);

    // Disposal takes the notes along; the codes and numbers stay.
    let step = site.step_up(&a.admin).await;
    a.admin.patch(&format!("/items/{id}"), json!({"retention_until": "2020-01-01", "reason": "test"})).await.ok();
    a.admin.post(&format!("/items/{id}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
    assert_eq!(site.count("SELECT count(*) FROM item_warnings WHERE note_sealed IS NOT NULL").await, 0);
    assert_eq!(a.admin.get(&format!("/items/{id}")).await.ok()["warnings"], json!([]));
}

#[tokio::test]
async fn health_tells_whether_files_are_opened_in_a_complete_sandbox() {
    let site = Site::new().await;
    let root = site.setup().await;
    let http = reqwest::Client::new();
    for (worker, body) in [("w-full", json!({"landlock": true})), ("w-part", json!({"landlock": false})), ("w-silent", Value::Null)] {
        let mut ask = json!({"worker_id": worker, "kinds": ["export"]});
        if !body.is_null() {
            ask["capabilities"] = body;
        }
        let r = http.post(format!("{}/internal/jobs/claim", site.internal)).bearer_auth(WORKER_SECRET).json(&ask).send().await.unwrap();
        assert_eq!(r.status(), 204);
    }
    let v = root.get("/system/health").await.ok();
    let of = |id: &str| v["workers"].as_array().unwrap().iter().find(|w| w["id"] == id).cloned().unwrap();
    assert_eq!(of("w-full")["sandbox"], json!({"complete": true, "message": null}));
    let part = of("w-part");
    assert_eq!((part["ok"].clone(), part["sandbox"]["complete"].clone()), (json!(true), json!(false)), "a notice, not a failure");
    assert!(part["sandbox"]["message"].as_str().unwrap().contains("Landlock"));
    assert!(of("w-silent")["sandbox"].is_null());
}

#[tokio::test]
async fn forms_and_pictures_keep_their_place_and_their_warnings() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let id = a.operator.upload_as(&a.workspace, "Form", "internal", "form.pdf", b"%PDF-1.7").await.ok()["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["ingest_document"]).await.unwrap();
    let places = [
        "page2/field3@box",
        "page2/note1@box",
        "page2/picture1/p1",
        "body/p12/picture1/p1",
        "Sheet1!picture1/p1",
        "page2/p4@72,90,520,130",
    ];
    let segments: Vec<Value> = places.iter().map(|p| json!({"text": "Nama: Ali ☑", "locator": p, "words": [], "flags": []})).collect();
    let warnings = json!([{"code": "form_not_read", "serious": false}, {"code": "pictures_not_read", "serious": false, "params": {"count": 2, "slides": [1]}}]);
    assert_eq!(work.result(json!({"segments": segments, "warnings": warnings})).await.0, 204);
    let list = a.viewer.get(&format!("/items/{id}/segments")).await.ok();
    let kept: Vec<&str> = list["items"].as_array().unwrap().iter().map(|s| s["locator"].as_str().unwrap()).collect();
    assert_eq!(kept, places);
    // The server decides what is serious, whatever the worker says.
    let item = a.viewer.get(&format!("/items/{id}")).await.ok();
    assert_eq!(item["open_warnings"], 2, "{}", item["warnings"]);
    a.admin.certify(&id).await.refused(409, "warnings_open");
}
