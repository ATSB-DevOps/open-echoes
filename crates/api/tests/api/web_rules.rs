//! What the web app relies on (CONTRACT section 22).

use crate::common::*;
use echoes_api::routes::uploads::{join_pending, purge_expired};
use serde_json::{Value, json};

#[tokio::test]
async fn a_finished_upload_answers_its_owner_for_a_week() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let data = b"RIFF a short file".to_vec();
    let ask = json!({"workspace_id": a.workspace, "filename": "a.wav", "size": data.len(), "classification": "internal"});
    let begin = async |body: &Value| {
        a.operator.send(a.operator.request("POST", "/uploads").header("idempotency-key", "one-and-only").json(body)).await
    };
    let first = begin(&ask).await.ok();
    assert_eq!(first["state"], "receiving");
    assert_eq!(begin(&ask).await.ok()["id"], first["id"]);
    let path = format!("/uploads/{}", first["id"].as_str().unwrap());
    a.operator.send(a.operator.request("PUT", &format!("{path}/parts/0")).header("x-part-sha256", sha256(&data)).body(data)).await.ok();
    assert_eq!(a.operator.get(&path).await.ok()["state"], "receiving");
    let done = a.operator.post(&format!("{path}/complete"), json!({})).await.ok();
    assert_eq!((done["state"].as_str(), done["item_id"].clone()), (Some("complete"), done["item"]["id"].clone()));
    // Whatever is asked again, before and after the parts are joined, names the same item.
    for joined in [false, true] {
        if joined {
            assert_eq!(join_pending(&site.state).await.unwrap(), 1);
            assert_eq!(purge_expired(&site.state).await.unwrap(), 0);
        }
        for again in
            [a.operator.get(&path).await.ok(), a.operator.post(&format!("{path}/complete"), json!({})).await.ok(), begin(&ask).await.ok()]
        {
            assert_eq!((again["state"].as_str(), &again["item_id"]), (Some("complete"), &done["item_id"]));
        }
    }
    assert_eq!(site.count("SELECT count(*) FROM items").await, 1);
    a.admin.get(&path).await.refused(404, "not_found");
    let week = "SELECT count(*) FROM uploads WHERE expires_at BETWEEN now() + interval '167 hours' AND now() + interval '169 hours'";
    assert_eq!(site.count(week).await, 1);
    // An item that is now for named people only is named and not described.
    let item = done["item_id"].as_str().unwrap();
    a.admin.patch(&format!("/items/{item}"), json!({"restricted": true})).await.ok();
    let open = a.operator.get(&format!("/items/{item}")).await.status == 200;
    let v = a.operator.get(&path).await.ok();
    assert_eq!((v["item_id"].as_str(), v.get("item").is_some()), (Some(item), open));
    site.sql("UPDATE uploads SET expires_at = now() - interval '1 minute'").await;
    a.operator.get(&path).await.refused(404, "not_found");
}

#[tokio::test]
async fn a_translated_line_is_saved_over_what_was_seen() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let made = a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let id = work.context["segments"][0]["id"].clone();
    assert_eq!(work.result(json!({"segments": [{"segment_id": id, "text": "when do you pay"}]})).await.0, 204);
    let path = format!("/renditions/{}", made["id"].as_str().unwrap());
    let line = format!("{path}/segments/{}", id.as_str().unwrap());
    let shown = async || a.viewer.get(&path).await.ok()["segments"][0]["revision"].as_i64().unwrap();
    let save = |text: &str, seen: i64| json!({"text": text, "expected_revision": seen});
    a.operator.patch(&line, json!({"text": "x"})).await.refused(400, "invalid_request");
    let seen = shown().await;
    // Two people with the same page open: one of them is told.
    let (one, two) = (save("one", seen), save("two", seen));
    let (x, y) = tokio::join!(a.operator.patch(&line, one), a.admin.patch(&line, two));
    let mut answers = [x.status, y.status];
    answers.sort();
    assert_eq!(answers, [200, 409]);
    a.operator.patch(&line, save("three", seen)).await.refused(409, "revision_conflict");
    a.operator.patch(&line, save("three", shown().await)).await.ok();
    assert_eq!(shown().await, seen + 2);
}

#[tokio::test]
async fn a_patch_changes_only_what_differs() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    a.admin.certify(&item).await.ok();
    let audited = async || site.count("SELECT count(*) FROM audit_log WHERE action = 'item.changed'").await;
    let before = audited().await;
    // The page sends back what it was given.
    let same = json!({"title": "One", "classification": "internal", "restricted": false, "legal_hold": false, "retention_until": null});
    a.operator.patch(&path, same).await.ok();
    a.operator.patch(&path, json!({})).await.ok();
    assert_eq!(audited().await, before);
    a.operator.patch(&path, json!({"title": "Two"})).await.refused(409, "item_certified");
    // Certified or not, a level may go up. Down takes an administrator and a reason.
    let v = a.operator.patch(&path, json!({"title": "One", "classification": "restricted"})).await.ok();
    assert_eq!((v["classification"].as_str(), v["status"].as_str()), (Some("restricted"), Some("certified")));
    let down = json!({"classification": "internal", "reason": "It was set by mistake"});
    a.operator.patch(&path, down.clone()).await.refused(403, "forbidden");
    a.admin.patch(&path, json!({"classification": "internal"})).await.refused(400, "invalid_request");
    assert_eq!(a.admin.patch(&path, down).await.ok()["classification"], "internal");
    // Absent leaves the date, null clears it.
    a.admin.patch(&path, json!({"retention_until": "2099-01-01T00:00:00Z"})).await.ok();
    a.admin.patch(&path, json!({"legal_hold": true})).await.ok();
    assert!(a.admin.get(&path).await.ok()["retention_until"].is_string());
    a.admin.patch(&path, json!({"retention_until": null, "reason": "Kept for good"})).await.ok();
    assert_eq!(a.admin.get(&path).await.ok()["retention_until"], Value::Null);
}

#[tokio::test]
async fn null_clears_and_absent_leaves() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let w = format!("/workspaces/{}", a.workspace);
    assert_eq!(a.admin.patch(&w, json!({"reference": "KES 12"})).await.ok()["reference"], "KES 12");
    assert_eq!(a.admin.patch(&w, json!({"name": "Renamed"})).await.ok()["reference"], "KES 12");
    assert_eq!(a.admin.patch(&w, json!({"reference": null})).await.ok()["reference"], Value::Null);
    let t = a.admin.post("/templates", json!({"department_id": a.department, "name": "Ours", "language": "ms", "style": "narrative", "header_fields": [{"key": "name", "label": "Nama", "required": true}], "opening": "Saya", "closing": "Sekian"})).await.ok();
    let v = a.admin.patch(&format!("/templates/{}", t["id"].as_str().unwrap()), json!({"opening": null, "header_fields": null})).await.ok();
    assert_eq!((v["opening"].as_str(), v["closing"].as_str(), v["header_fields"].clone()), (Some(""), Some("Sekian"), json!([])));
    // The level that is already chosen for a new file: none, unless the department says so.
    let d = format!("/departments/{}", a.department);
    let shown = async || a.admin.get("/departments").await.ok()["items"][0]["settings"].clone();
    assert!(shown().await.as_object().unwrap().contains_key("default_classification"));
    assert_eq!(shown().await["default_classification"], Value::Null);
    a.admin.patch(&d, json!({"settings": {"default_classification": "confidential"}})).await.ok();
    a.admin.patch(&d, json!({"settings": {"retention_days": 30}})).await.ok();
    assert_eq!(
        (shown().await["default_classification"].as_str(), shown().await["retention_days"].as_i64()),
        (Some("confidential"), Some(30))
    );
    a.admin.patch(&d, json!({"settings": {"default_classification": null}})).await.ok();
    assert_eq!(shown().await["default_classification"], Value::Null);
    assert_eq!(a.admin.patch(&d, json!({"settings": {"default_classification": "terhad"}})).await.status, 400);
    // A department from before this setting existed can be changed too.
    site.sql("UPDATE departments SET settings = (settings::jsonb - 'default_classification')::json").await;
    a.admin.patch(&d, json!({"settings": {"default_classification": "public"}})).await.ok();
    assert_eq!(shown().await["default_classification"], "public");
}

#[tokio::test]
async fn typed_words_stay_out_of_addresses() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let v = a.viewer.post("/search", json!({"q": "invois", "workspace_id": a.workspace})).await.ok();
    assert_eq!(v["items"][0]["item_id"], item.as_str());
    let r = a.viewer.get("/search?q=invois").await;
    assert!(r.status == 404 || r.status == 405, "{}", r.status);
    a.viewer.get("/items?q=invois").await.refused(400, "invalid_request");
}

#[tokio::test]
async fn levels_are_named_and_never_called_restricted() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings": {"max_ai_classification": "restricted"}})).await.ok();
    let item = site.recording(&a.operator, &a.workspace, "One", "restricted").await;
    a.operator.post(&format!("/items/{item}/exports"), json!({"format": "docx"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert!(
        work.context.to_string().contains(r#""classification_label":{"en":"Highly confidential","ms":"Sangat sulit"}"#),
        "{}",
        work.context
    );
    for (locale, word) in [("en", "Highly confidential"), ("ms", "Sangat sulit")] {
        a.admin.patch("/me", json!({"locale": locale})).await.ok();
        a.admin
            .post("/reports/ai_register_and_use/run", json!({"department_id": a.department, "format": "csv", "locale": locale}))
            .await
            .ok();
        let run = a.admin.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
        let text = String::from_utf8(a.admin.get(&format!("/reports/runs/{run}/file")).await.body.to_vec()).unwrap();
        assert!(text.contains(word) && !text.to_lowercase().contains("restricted"), "{text}");
    }
    let document = site.browser().get("/openapi.json").await.ok();
    for ops in document["paths"].as_object().unwrap().values() {
        for op in ops.as_object().unwrap().values() {
            assert!(!op["summary"].as_str().unwrap().to_lowercase().contains("restricted"), "{}", op["summary"]);
        }
    }
}
