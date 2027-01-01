//! What people read in a report file. See CONTRACT section 17, "Reports for people".

use crate::common::*;
use serde_json::{Value, json};

async fn run(p: &Client, kind: &str, body: Value) -> (String, String) {
    let job = p.post(&format!("/reports/{kind}/run"), body).await.ok();
    assert_eq!(job["status"], "done", "{job}");
    let id = p.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    let file = p.get(&format!("/reports/runs/{id}/file")).await;
    assert_eq!(file.status, 200);
    (id, String::from_utf8(file.body.to_vec()).unwrap())
}

#[tokio::test]
async fn a_csv_is_for_people_and_json_for_programs() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "=Interview of Ali", "internal").await;
    a.admin.certify(&item).await.ok();
    let body = |format: &str| json!({"department_id": a.department, "format": format, "from": "2026-12-01", "to": "2027-12-31"});
    let (_, csv) = run(&a.admin, "usage_and_cost", body("csv")).await;
    for part in [
        "\"First day\",\"2026-12-01\"",
        "\"Last day\",\"2027-12-31\"",
        "\"Time zone\",\"Asia/Kuala_Lumpur (UTC+08:00)\"",
        "(USD)\"",
        "\"Transcription\"",
        "(h:mm:ss)\"",
    ] {
        assert!(csv.contains(part), "{part} is missing in\n{csv}");
    }
    assert!(!csv.contains("\"transcribe\"") && !csv.contains("(ms)"), "{csv}");
    let (_, plain) = run(&a.admin, "usage_and_cost", body("json")).await;
    let cost =
        serde_json::from_str::<Value>(&plain).unwrap()["summary"].as_array().unwrap().iter().find(|f| f["type"] == "usd").unwrap()["value"]
            .as_f64()
            .unwrap();
    assert!(cost > 0.0 && csv.contains(&format!("(USD)\",\"{cost:.4}\"")), "{cost} in {csv}");
    assert!(plain.contains("\"transcribe\"") && plain.contains("duration_ms"), "{plain}");

    // Titles beside ids, never as a formula.
    let (_, csv) = run(&a.admin, "evidence_status", body("csv")).await;
    assert!(csv.contains(&format!("\"'=Interview of Ali\",\"{item}\"")), "{csv}");
    let (_, csv) = run(&a.admin, "access_review", body("csv")).await;
    assert!(csv.contains("\"Operator\"") && !csv.contains("\"operator\""), "{csv}");
    let (_, csv) = run(&a.admin, "audit_activity", body("csv")).await;
    assert!(!csv.contains("\"item.certified\""), "{csv}");

    // A key for reports may not open items, so it learns no titles.
    let key = crate::integration::system(&site, &root, &a, "admin", json!(["reports:read"]), json!({})).await;
    let (_, csv) = run(&key.client, "evidence_status", body("csv")).await;
    assert!(!csv.contains("Interview") && csv.contains(&item), "{csv}");
}

#[tokio::test]
async fn a_report_that_names_a_disposed_item_goes_with_it() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "Interview of Ali", "internal").await;
    a.admin.certify(&item).await.ok();
    let body = |format: &str| json!({"department_id": a.department, "format": format});
    let (csv, text) = run(&a.admin, "evidence_status", body("csv")).await;
    assert!(text.contains("Interview of Ali"));
    let (other, _) = run(&a.admin, "usage_and_cost", body("csv")).await;
    a.admin.post("/reports/evidence_status/run", body("pdf")).await.ok();
    let work = site.claim(&["report"]).await.unwrap();
    assert!(work.context["report"].to_string().contains("Interview of Ali"));
    let blob = work.blob("export", b"%PDF").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    let pdf = a.admin.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    // One that is being drawn while the item goes.
    a.admin.post("/reports/evidence_status/run", body("xlsx")).await.ok();
    let late = site.claim(&["report"]).await.unwrap();

    let step = site.step_up(&a.admin).await;
    a.admin.post(&format!("/items/{item}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
    let blob = late.blob("export", b"PK").await;
    assert_eq!(late.result(json!({"blob_id": blob})).await.0, 204);
    assert_eq!(site.count("SELECT count(*) FROM report_runs WHERE blob_id IS NOT NULL").await, 1);
    let again = a.admin.get(&format!("/reports/runs/{csv}/file")).await;
    assert!(again.status == 200 && !String::from_utf8_lossy(&again.body).contains("Interview of Ali"));
    a.admin.get(&format!("/reports/runs/{pdf}/file")).await.refused(409, "report_removed");
    assert_eq!(a.admin.get(&format!("/reports/runs/{other}/file")).await.status, 200);
    let detail = site.text("SELECT detail FROM audit_log WHERE action = 'item.disposed'").await;
    assert_eq!(serde_json::from_str::<Value>(&detail).unwrap()["reports"], 2, "{detail}");
}

#[tokio::test]
async fn quality_counts_what_a_machine_heard_or_read() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let heard = site.recording(&a.operator, &a.workspace, "Heard", "internal").await;
    let typed = a.operator.upload_as(&a.workspace, "Typed", "internal", "notes.txt", b"satu").await.ok()["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["ingest_document"]).await.unwrap();
    let text = json!({"segments": [{"text": "satu dua tiga", "language": "ms", "locator": "line 1", "words": [], "flags": []}], "languages": ["ms", "en"], "warnings": []});
    assert_eq!(work.result(text).await.0, 204);
    for item in [&heard, &typed] {
        a.admin.certify(item).await.ok();
    }
    let v = a.admin.get(&format!("/dashboards/department?department_id={}", a.department)).await.ok();
    let c = v["corrections_per_100_words"].as_array().unwrap();
    assert_eq!((c.len(), &c[0]["words"]), (1, &json!(8)), "{c:?}");
    let (_, report) = run(&a.admin, "transcription_quality", json!({"department_id": a.department, "format": "json"})).await;
    let report: Value = serde_json::from_str(&report).unwrap();
    let words = |title: &str| {
        let list = report["sections"].as_array().unwrap();
        list.iter().find(|s| s["title"] == title).unwrap()["rows"][0]["words"].clone()
    };
    assert_eq!((words("Recordings and scans, by language"), words("Typed text, by language")), (json!(8), json!(3)));

    // The languages of the item, also those of no whole part, go to whoever draws the transcript.
    a.admin.post(&format!("/items/{typed}/exports"), json!({"format": "pdf"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["item"]["languages"], json!(["ms", "en"]), "{}", work.context);
}

#[tokio::test]
async fn a_wordless_picture_has_no_rate_per_word() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (id, _) = with_picture(&site, &a.operator, &a.workspace, "Photo").await;
    let path = format!("/items/{id}");
    let w = a.admin.get(&path).await.ok()["warnings"][0]["id"].as_str().unwrap().to_owned();
    a.operator.post(&format!("{path}/warnings/{w}/acknowledge"), json!({"note":"Checked the photograph."})).await.ok();
    a.admin.certify(&id).await.ok();
    let (_, report) = run(&a.admin, "transcription_quality", json!({"department_id": a.department, "format":"json"})).await;
    let report: Value = serde_json::from_str(&report).unwrap();
    let summary = report["summary"].as_array().unwrap();
    assert_eq!(summary[0]["value"], 0);
    assert!(summary[1]["value"].is_null());
}
