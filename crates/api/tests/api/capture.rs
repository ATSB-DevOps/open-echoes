//! What the recording device reports about interruptions becomes part of the evidence. See CONTRACT section 29.

use crate::common::*;
use crate::packs::{ask, deliver, locked_statement, open};
use echoes_api::routes::uploads::join_pending;
use serde_json::{Value, json};

const SOUND: &[u8] = b"RIFFdata of a recording";

pub fn start(a: &Office, name: &str, capture: Option<Value>) -> Value {
    let mut body = json!({"workspace_id": a.workspace, "filename": name, "size": SOUND.len(), "title": "Interview", "classification": "internal", "source": "recording"});
    if let Some(c) = capture {
        body["capture"] = c;
    }
    body
}
/// Muted for a while, then a stretch that was lost, then the microphone was gone.
pub fn interrupted() -> Value {
    json!({"started_at": "2026-12-26T09:00:00+08:00", "ended_at": "2026-12-26T10:00:00+08:00", "ended_by": "itself", "reason": "microphone_lost",
        "missing": [{"start_ms": 60_000, "end_ms": 90_000, "reason": "storing_behind"}, {"start_ms": 120_000, "end_ms": 125_000, "reason": "microphone_muted"}]})
}
fn whole() -> Value {
    json!({"started_at": "2026-12-26T01:00:00Z", "ended_at": "2026-12-26T02:00:00Z", "ended_by": "person", "missing": []})
}
/// Returns the item as complete answers it.
pub async fn send(site: &Site, who: &Client, body: Value) -> String {
    let up = who.post("/uploads", body).await.ok()["id"].as_str().unwrap().to_owned();
    who.send(who.request("PUT", &format!("/uploads/{up}/parts/0")).header("x-part-sha256", sha256(SOUND)).body(SOUND)).await.ok();
    let first = who.post(&format!("/uploads/{up}/complete"), json!({})).await;
    assert_eq!(first.status, 202, "{}", first.json());
    let item = first.json()["item"]["id"].as_str().unwrap().to_owned();
    // Asked again, nothing is kept or raised twice.
    assert_eq!(who.post(&format!("/uploads/{up}/complete"), json!({})).await.ok()["item_id"], item.as_str());
    assert_eq!(join_pending(&site.state).await.unwrap(), 1);
    item
}
fn codes(item: &Value) -> Vec<&str> {
    item["warnings"].as_array().unwrap().iter().map(|w| w["code"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn an_interrupted_recording_says_so_everywhere() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let item = send(&site, &a.operator, start(&a, "one.wav", Some(interrupted()))).await;
    let path = format!("/items/{item}");
    let reported = json!({"reported_by": "device", "started_at": "2026-12-26T01:00:00Z", "ended_at": "2026-12-26T02:00:00Z", "ended_by": "itself", "reason": "microphone_lost",
        "missing": [{"start_ms": 60_000, "end_ms": 90_000, "at_ms": 60_000, "reason": "storing_behind"},
            {"start_ms": 120_000, "end_ms": 125_000, "at_ms": 90_000, "reason": "microphone_muted"}],
        "missing_ms": 35_000, "paused_ms": null});
    // It is there before the worker has looked at the file, and stays through every pass.
    let v = a.viewer.get(&path).await.ok();
    assert_eq!((&v["capture"], codes(&v), v["open_warnings"].as_i64()), (&reported, vec!["recording_interrupted"], Some(1)));
    let params = json!({"missing": 2, "missing_ms": 35_000, "ended_by_itself": true});
    assert_eq!((&v["warnings"][0]["serious"], &v["warnings"][0]["params"]), (&json!(true), &params));
    let warning = v["warnings"][0]["id"].as_str().unwrap().to_owned();
    for who in [&b.admin, &root] {
        who.get(&path).await.refused(404, "not_found");
    }
    site.transcribed_with(&item, json!([{"code": "low_audio", "serious": false}])).await;
    let v = a.viewer.get(&path).await.ok();
    assert_eq!((codes(&v), &v["warnings"][0]["id"]), (vec!["recording_interrupted", "low_audio"], &json!(warning)));

    a.admin.certify(&item).await.refused(409, "warnings_open");
    let note = json!({"note": "The witness left the room, see the paper notes"});
    a.operator.post(&format!("{path}/warnings/{warning}/acknowledge"), note.clone()).await.ok();
    a.admin.post(&format!("{path}/reprocess"), json!({"options": {"diarize": true}})).await.ok();
    site.transcribed(&item).await;
    let v = a.viewer.get(&path).await.ok();
    assert_eq!(
        (codes(&v), &v["warnings"][0]["note"], v["open_warnings"].as_i64()),
        (vec!["recording_interrupted"], &note["note"], Some(0))
    );
    assert_eq!(v["capture"], reported);

    // The log has numbers and codes, no times.
    let log = a.admin.get(&format!("/audit?department_id={}&action=item.created", a.department)).await.ok();
    let mut told = log["items"][0]["detail"]["capture"].clone();
    let sha = told.as_object_mut().unwrap().remove("sha256").unwrap();
    assert_eq!(
        told,
        json!({"reported_by": "device", "ended_by": "itself", "reason": "microphone_lost", "missing": 2, "missing_reasons": {"microphone_muted": 1, "storing_behind": 1}})
    );

    let statement = locked_statement(&site, &root, &a, &item).await;
    a.admin.certify(&item).await.ok();
    for body in [json!({"format": "pdf"}), json!({"format": "pdf", "statement_id": statement}), json!({"format": "section90a_pdf"})] {
        a.operator.post(&format!("{path}/exports"), body.clone()).await.ok();
        let work = site.claim(&["export"]).await.unwrap();
        assert_eq!((&work.context["item"]["capture"], &work.context["warnings"][0]["params"]), (&reported, &params), "{body}");
        site.sql("UPDATE jobs SET status = 'failed', finished_at = now() WHERE kind = 'export'").await;
    }
    let job = ask(&a.admin, &item).await;
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(deliver(&work).await.0, 204);
    let mut pack = open(&site, &a.admin, &job).await;
    let facts = pack.json("item.json");
    assert_eq!(facts["capture"], reported);
    assert_eq!(sha256(facts["capture_document"].as_str().unwrap().as_bytes()), sha.as_str().unwrap());
    let kept = pack.json("warnings.json").to_string();
    assert!(kept.contains("recording_interrupted") && kept.contains("35000"), "{kept}");
}

#[tokio::test]
async fn a_whole_recording_and_a_plain_file_raise_nothing() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let id = send(&site, &a.operator, start(&a, "one.wav", Some(whole()))).await;
    let v = a.viewer.get(&format!("/items/{id}")).await.ok();
    assert_eq!(
        (&v["capture"]["ended_by"], &v["capture"]["reason"], &v["capture"]["missing"], v["warnings"].as_array().unwrap().len()),
        (&json!("person"), &Value::Null, &json!([]), 0)
    );
    let plain = send(&site, &a.operator, start(&a, "two.wav", None)).await;
    let v = a.viewer.get(&format!("/items/{plain}")).await.ok();
    assert_eq!((&v["capture"], v["warnings"].as_array().unwrap().len()), (&Value::Null, 0));
    let log = a.admin.get(&format!("/audit?department_id={}&action=item.created", a.department)).await.ok();
    assert_eq!(log["items"][0]["detail"]["capture"], Value::Null);

    // One of the two is enough.
    let mut gap = whole();
    gap["missing"] = json!([{"start_ms": 0, "end_ms": 400, "reason": "crashed"}]);
    let key = crate::integration::system(&site, &root, &a, "operator", json!(["items:write", "items:read"]), json!({})).await;
    let id = send(&site, &key.client, start(&a, "three.wav", Some(gap))).await;
    let v = key.client.get(&format!("/items/{id}")).await.ok();
    assert_eq!(v["warnings"][0]["params"], json!({"missing": 1, "missing_ms": 400, "ended_by_itself": false}));
    let mut ended = whole();
    (ended["ended_by"], ended["reason"]) = (json!("itself"), json!("storage_failed"));
    let id = send(&site, &a.operator, start(&a, "four.wav", Some(ended))).await;
    let v = a.viewer.get(&format!("/items/{id}")).await.ok();
    assert_eq!(codes(&v), ["recording_interrupted", "earlier_interruption_reported"], "the same file came with another report before");
    assert_eq!(v["warnings"][0]["params"], json!({"missing": 0, "missing_ms": 0, "ended_by_itself": true}));
}

/// The way round that the audit found: give up the upload that carries the report and send the file again without one.
#[tokio::test]
async fn a_report_does_not_go_with_the_upload_that_was_given_up() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let begin = async |sha: Option<String>, part: bool| {
        let mut body = start(&a, "one.wav", Some(interrupted()));
        if let Some(sha) = sha {
            body["client_sha256"] = sha.into();
        }
        let up = a.operator.post("/uploads", body).await.ok()["id"].as_str().unwrap().to_owned();
        if part {
            let r = a.operator.request("PUT", &format!("/uploads/{up}/parts/0")).header("x-part-sha256", sha256(SOUND)).body(SOUND);
            a.operator.send(r).await.ok();
        }
        up
    };
    let told = json!({"reported_by": "device", "ended_by": "itself", "reason": "microphone_lost", "missing": 2, "missing_reasons": {"microphone_muted": 1, "storing_behind": 1}});
    let log = async |action: &str| {
        let v = a.admin.get(&format!("/audit?department_id={}&action={action}", a.department)).await.ok();
        v["items"][0]["detail"]["capture"].clone()
    };
    let warned = |report_given: bool| json!({"earlier": 1, "missing": 2, "missing_ms": 35_000, "ended_by_itself": true, "report_given": report_given});
    // Known by the hash that the browser gave, or by the part that arrived.
    for (sha, part) in [(Some(sha256(SOUND)), false), (None, true)] {
        let up = begin(sha, part).await;
        assert_eq!(log("upload.started").await, told);
        a.operator.delete(&format!("/uploads/{up}")).await.ok();
        assert_eq!(log("upload.cancelled").await, told);
        let item = send(&site, &a.operator, start(&a, "other-name.wav", None)).await;
        let v = a.viewer.get(&format!("/items/{item}")).await.ok();
        assert_eq!((codes(&v), &v["capture"]), (vec!["earlier_interruption_reported"], &Value::Null));
        assert_eq!((&v["warnings"][0]["serious"], &v["warnings"][0]["params"]), (&json!(true), &warned(false)));
        let raised = a.admin.get(&format!("/audit?department_id={}&action=item.warning_raised", a.department)).await.ok();
        let entry = &raised["items"][0]["detail"];
        assert_eq!(
            (&entry["warning_id"], &entry["code"], &entry["params"]),
            (&v["warnings"][0]["id"], &json!("earlier_interruption_reported"), &warned(false))
        );
        // It stands in the way like any serious warning, and stays through a new pass.
        site.transcribed(&item).await;
        a.admin.certify(&item).await.refused(409, "warnings_open");
        site.sql("DELETE FROM capture_reports").await;
    }
    begin(Some(sha256(SOUND)), false).await;
    // Another report, the same one again, and the way of one request.
    let item = send(&site, &a.operator, start(&a, "two.wav", Some(whole()))).await;
    let v = a.viewer.get(&format!("/items/{item}")).await.ok();
    assert_eq!((codes(&v), &v["warnings"][0]["params"]), (vec!["earlier_interruption_reported"], &warned(true)));
    let item = send(&site, &a.operator, start(&a, "three.wav", Some(interrupted()))).await;
    assert_eq!(codes(&a.viewer.get(&format!("/items/{item}")).await.ok()), ["recording_interrupted"]);
    let v = a.operator.upload(&a.workspace, "Four", "internal", SOUND).await.ok();
    assert_eq!(codes(&a.viewer.get(&format!("/items/{}", v["id"].as_str().unwrap())).await.ok()), ["earlier_interruption_reported"]);
    // Another department learns nothing of it, and another file has nothing to do with it.
    let item = send(&site, &b.operator, start(&b, "one.wav", None)).await;
    assert!(codes(&b.viewer.get(&format!("/items/{item}")).await.ok()).is_empty());
    let v = a.operator.upload(&a.workspace, "Five", "internal", b"RIFFdata of another recording").await.ok();
    assert!(codes(&a.viewer.get(&format!("/items/{}", v["id"].as_str().unwrap())).await.ok()).is_empty());
    // An upload that nobody finished says it when it runs out.
    begin(None, true).await;
    site.sql("UPDATE uploads SET expires_at = now() - interval '1 minute' WHERE status = 'open'").await;
    echoes_api::routes::uploads::purge_expired(&site.state).await.unwrap();
    assert_eq!(log("upload.expired").await, told);
}

#[tokio::test]
async fn a_length_that_cannot_be_right_is_a_warning() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    // The recording that the worker reads is 4 seconds long.
    let reported = |seconds: i64, paused_ms: Option<i64>| {
        let mut c = json!({"started_at": "2026-12-26T01:00:00Z", "ended_at": format!("2026-12-26T01:{:02}:{:02}Z", seconds / 60, seconds % 60), "ended_by": "person", "missing": []});
        if let Some(ms) = paused_ms {
            c["paused_ms"] = ms.into();
        }
        c
    };
    let mut n = 0;
    let mut check = async |capture: Value| {
        n += 1;
        let sound = format!("RIFFdata of recording {n}");
        let mut body = start(&a, "one.wav", Some(capture));
        body["size"] = sound.len().into();
        let up = a.operator.post("/uploads", body).await.ok()["id"].as_str().unwrap().to_owned();
        let part =
            a.operator.request("PUT", &format!("/uploads/{up}/parts/0")).header("x-part-sha256", sha256(sound.as_bytes())).body(sound);
        a.operator.send(part).await.ok();
        let item = a.operator.post(&format!("/uploads/{up}/complete"), json!({})).await.json()["item"]["id"].as_str().unwrap().to_owned();
        join_pending(&site.state).await.unwrap();
        site.transcribed(&item).await;
        a.viewer.get(&format!("/items/{item}")).await.ok()
    };
    assert!(codes(&check(reported(4, Some(0))).await).is_empty());
    assert!(codes(&check(reported(60, Some(0))).await).is_empty(), "the slack of the clocks");
    assert!(codes(&check(reported(1800, None)).await).is_empty(), "it may have been paused, and the device does not say");
    assert!(codes(&check(reported(1800, Some(1_796_000))).await).is_empty(), "it was paused");
    let v = check(reported(1800, Some(60_000))).await;
    assert_eq!((codes(&v), &v["capture"]["paused_ms"]), (vec!["recording_length_differs"], &json!(60_000)));
    assert_eq!(
        (&v["warnings"][0]["serious"], &v["warnings"][0]["params"]),
        (&json!(true), &json!({"reported_ms": 1_740_000, "measured_ms": 4000, "pauses_known": true}))
    );
    // More pause than time.
    let bad = start(&a, "one.wav", Some(reported(60, Some(200_000))));
    a.operator.post("/uploads", bad).await.refused(400, "invalid_request");
}

#[tokio::test]
async fn the_report_is_checked_and_sealed_and_goes_with_the_item() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let change = |field: &str, v: Value| {
        let mut c = interrupted();
        c[field] = v;
        c
    };
    for bad in [
        change("reason", json!("the witness left")),
        change("reason", Value::Null),
        change("ended_by", json!("person")),
        change("ended_at", json!("2026-12-26T08:00:00+08:00")),
        change("note", json!("the witness left")),
        change("missing", json!([{"start_ms": 9, "end_ms": 5, "reason": "unknown"}])),
        change("missing", json!([{"start_ms": 1, "end_ms": 5, "reason": "unknown", "text": "the witness left"}])),
        change("missing", (0..1001).map(|i| json!({"start_ms": i * 2, "end_ms": i * 2 + 1, "reason": "unknown"})).collect()),
        json!("the witness left"),
    ] {
        let answer = a.operator.post("/uploads", start(&a, "one.wav", Some(bad.clone()))).await;
        assert!(!answer.json().to_string().contains("witness"), "a refusal does not repeat what was sent");
        assert_eq!(answer.status, 400, "{bad}");
    }
    a.operator.post("/uploads", start(&a, "one.pdf", Some(whole()))).await.refused(400, "invalid_request");
    assert_eq!(site.count("SELECT count(*) FROM uploads").await, 0);

    // While it is on its way and afterwards, the database shows no more of it than the log does: codes and counts.
    let up = a.operator.post("/uploads", start(&a, "one.wav", Some(interrupted()))).await.ok()["id"].as_str().unwrap().to_owned();
    let clear = "%microphone_lost%";
    assert_eq!(
        site.count(&format!(
            "SELECT count(*) FROM uploads u WHERE (to_jsonb(u) - 'capture_log')::text LIKE '{clear}' OR capture_log::text LIKE '%09:00%' OR capture_log::text LIKE '%60000%' OR position('microphone_lost'::bytea IN detail_sealed) > 0"
        ))
        .await,
        0
    );
    a.operator.delete(&format!("/uploads/{up}")).await.ok();
    let item = send(&site, &a.operator, start(&a, "one.wav", Some(interrupted()))).await;
    let path = format!("/items/{item}");
    let file = site.text("SELECT id::text FROM blobs WHERE kind = 'capture'").await;
    let bytes = std::fs::read(site.blob_path(&file)).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("microphone_lost"));
    // No way to change it.
    a.admin.patch(&path, json!({"capture": whole()})).await;
    assert_eq!(a.admin.get(&path).await.ok()["capture"]["ended_by"], "itself");
    site.transcribed(&item).await;
    a.admin.patch(&path, json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
    let step = site.step_up(&a.admin).await;
    let v = a.admin.post(&format!("{path}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
    assert_eq!((&v["status"], &v["capture"]), (&json!("disposed"), &Value::Null));
    assert!(!site.blob_path(&file).exists());
}

#[tokio::test]
async fn the_list_of_segments_names_the_last_editor() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}/segments");
    let list = a.viewer.get(&path).await.ok();
    assert_eq!(
        (&list["items"][0]["last_edit"], &list["items"][1]["last_edit"]),
        (&Value::Null, &Value::Null),
        "the machine is not a person"
    );
    let id = list["items"][0]["id"].as_str().unwrap().to_owned();
    a.operator.patch(&format!("/segments/{id}"), json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    let v = a.admin.patch(&format!("/segments/{id}"), json!({"text": "bila anda bayar inbois itu", "expected_revision": 2})).await.ok();
    let list = a.viewer.get(&path).await.ok();
    let edit = &list["items"][0]["last_edit"];
    assert_eq!(
        (edit["by"]["id"].as_str(), edit, &list["items"][1]["last_edit"]),
        (Some(a.admin.id.as_str()), &v["last_edit"], &Value::Null)
    );
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'item.lineage_view'").await, 0);
    // The history says the same to the same person.
    let history = a.viewer.get(&format!("/segments/{id}/lineage")).await.ok();
    let last = history["revisions"].as_array().unwrap().iter().find(|r| r["rev"] == 3).unwrap();
    assert_eq!((&last["author"], &last["at"]), (&edit["by"], &edit["at"]));
    b.admin.get(&path).await.refused(404, "not_found");
}

#[tokio::test]
async fn the_statement_list_counts_signatures() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let count = async || {
        let v = a.viewer.get(&format!("/items/{item}")).await.ok();
        let s = &v["statements"][0];
        (s["status"].as_str().unwrap().to_owned(), s["signatures_done"].as_i64().unwrap(), s["signatures_needed"].as_i64().unwrap())
    };
    let segment = a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].clone();
    let templates = a.operator.get("/templates").await.ok();
    let template = templates["items"].as_array().unwrap().iter().find(|t| t["style"] == "qa").unwrap().clone();
    let new = json!({"template_id": template["id"], "language": "en"});
    let id = a.operator.post(&format!("/items/{item}/statements"), new).await.ok()["id"].as_str().unwrap().to_owned();
    let mut header = json!({});
    for f in template["header_fields"].as_array().unwrap() {
        header[f["key"].as_str().unwrap()] = "filled in".into();
    }
    let blocks = json!([{"id": "b1", "type": "qa", "question": "When?", "answer": "In March.", "segment_ids": [segment]}]);
    a.operator.put(&format!("/statements/{id}"), json!({"header": header, "blocks": blocks, "expected_version": 1})).await.ok();
    assert_eq!(count().await, ("draft".into(), 0, 2));
    let step = async |action: &str, mut body: Value| {
        body["expected_version"] = a.viewer.get(&format!("/statements/{id}")).await.ok()["version"].clone();
        a.operator.post(&format!("/statements/{id}/{action}"), body).await.ok();
    };
    step("submit", json!({})).await;
    step("readback", json!({"language": "ms", "method": "interpreter", "interpreter_name": "Siti", "corrections": [], "confirmed": true}))
        .await;
    assert_eq!(count().await, ("read_back".into(), 0, 3));
    a.operator.sign(&id, 2, "witness").await;
    assert_eq!(count().await, ("signed".into(), 1, 3));
    a.operator.sign(&id, 2, "officer").await;
    a.operator.sign(&id, 2, "interpreter").await;
    assert_eq!(count().await, ("signed".into(), 3, 3));
}

#[tokio::test]
async fn one_request_takes_the_same_report() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let add = async |name: &'static str, capture: String| {
        let form = reqwest::multipart::Form::new()
            .text("workspace_id", a.workspace.clone())
            .text("classification", "internal")
            .text("capture", capture)
            .part("file", reqwest::multipart::Part::bytes(SOUND.to_vec()).file_name(name));
        a.operator.send(a.operator.request("POST", "/items").multipart(form)).await
    };
    let mut bad = interrupted();
    bad["reason"] = "the witness left".into();
    for (name, capture) in [("one.wav", bad), ("one.wav", json!({"ended_by": "person"})), ("one.wav", json!([])), ("one.pdf", whole())] {
        let answer = add(name, capture.to_string()).await;
        assert!(!answer.json().to_string().contains("the witness left"));
        answer.refused(400, "invalid_request");
    }
    assert_eq!(site.count("SELECT count(*) FROM items").await, 0);

    // As many stretches as are allowed fit into the form.
    let mut long = interrupted();
    long["missing"] = (0..1000).map(|i| json!({"start_ms": i * 3000, "end_ms": i * 3000 + 2000, "reason": "microphone_muted"})).collect();
    let id = add("one.wav", serde_json::to_string_pretty(&long).unwrap()).await.ok()["id"].as_str().unwrap().to_owned();
    let v = a.viewer.get(&format!("/items/{id}")).await.ok();
    assert_eq!((v["capture"]["reported_by"].as_str(), v["capture"]["missing"].as_array().unwrap().len()), (Some("device"), 1000));
    assert_eq!(v["warnings"][0]["params"], json!({"missing": 1000, "missing_ms": 2_000_000, "ended_by_itself": true}));
    let log = a.admin.get(&format!("/audit?department_id={}&action=item.created", a.department)).await.ok();
    assert_eq!(log["items"][0]["detail"]["capture"]["missing_reasons"], json!({"microphone_muted": 1000}));
}
