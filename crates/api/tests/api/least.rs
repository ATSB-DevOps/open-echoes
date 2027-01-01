//! What the roles below administrator do not get: the log, and what is drawn from it. And who can sign off a piece of
//! work. See CONTRACT section 27.

use crate::common::*;
use crate::integration::system;
use serde_json::{Value, json};

#[tokio::test]
async fn the_log_of_a_department_is_for_its_administrators() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.admin.certify(&item).await.ok();
    let d = &a.department;
    let paths = ["/audit", "/audit/export", "/audit/verify", "/audit/heads", "/model-calls"].map(|p| format!("{p}?department_id={d}"));
    let mark = json!({"department_id": d});
    let report = json!({"department_id": d, "format": "csv"});
    let own = |v: &Value| v["break_glass"].as_array().unwrap().len();
    for p in [&a.viewer, &a.operator] {
        for path in &paths {
            p.get(path).await.refused(403, "forbidden");
        }
        p.get(&format!("/model-calls?item_id={item}")).await.refused(403, "forbidden");
        p.post("/audit/checkpoint", mark.clone()).await.refused(403, "forbidden");
        let listed = p.get("/reports").await.ok();
        for kind in ["audit_activity", "security_events"] {
            p.post(&format!("/reports/{kind}/run"), report.clone()).await.refused(403, "forbidden");
            let schedule = json!({"kind": kind, "params": {"department_id": d}, "cadence": "weekly", "format": "csv"});
            p.post("/reports/schedules", schedule).await.refused(403, "forbidden");
            assert!(!listed.to_string().contains(kind), "{listed}");
        }
        for path in [format!("/dashboards/department?department_id={d}"), format!("/dashboards/workspace?workspace_id={}", a.workspace)] {
            assert_eq!(p.get(&path).await.ok()["reviewers"], json!([]), "who did how much");
        }
    }
    for path in &paths {
        assert_eq!(a.admin.get(path).await.status, 200, "{path}");
    }
    a.admin.post("/audit/checkpoint", mark).await.ok();
    let v = a.admin.get(&format!("/dashboards/department?department_id={d}")).await.ok();
    assert_eq!((&v["reviewers"][0]["user"]["id"], &v["reviewers_total"]), (&json!(a.admin.id), &json!(1)));

    // Emergency access opens the items, not the log. The department's administrators see that it was used.
    let step = site.step_up(&root).await;
    root.post(
        "/break-glass",
        json!({"department_id": d, "reason": "The officer on duty cannot be reached", "minutes": 5, "step_up": step}),
    )
    .await
    .ok();
    root.get(&format!("/items/{item}")).await.ok();
    for path in &paths[..4] {
        root.get(path).await.refused(403, "forbidden");
    }
    root.get(&format!("/model-calls?item_id={item}")).await.refused(403, "forbidden");
    let calls = root.get(&paths[4]).await.ok();
    assert_eq!(
        (calls["items"].as_array().unwrap().len(), &calls["items"][0]["item_id"], &calls["items"][0]["user"]),
        (1, &Value::Null, &Value::Null)
    );
    root.get("/audit?platform=true").await.ok();
    let overview = format!("/governance/overview?department_id={d}");
    assert_eq!(own(&a.admin.get(&overview).await.ok()), 1);
    let seen = a.viewer.get(&overview).await.ok();
    assert_eq!((own(&seen), &seen["chains"]), (0, &json!([])));
    let used = a.admin.get(&format!("/audit?department_id={d}&action=break_glass.opened")).await.ok();
    assert_eq!(used["items"][0]["actor"]["id"], root.id.as_str());

    // The scope of a key decides for another system, and only an administrator of the department can give it.
    let reads = system(&site, &root, &a, "viewer", json!(["audit:read", "reports:read"]), json!({})).await;
    reads.client.get(&paths[0]).await.ok();
    reads.client.get(&paths[4]).await.ok();
    reads.client.post("/reports/audit_activity/run", report.clone()).await.ok();
    let blind = system(&site, &root, &a, "viewer", json!(["items:read", "reports:read"]), json!({})).await;
    blind.client.get(&paths[0]).await.refused(403, "key_scope");
    blind.client.post("/reports/audit_activity/run", report).await.refused(403, "key_scope");
}

#[tokio::test]
async fn files_drawn_from_the_log_go_with_the_role() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let second = site.admin_of(&root, &a, "second").await;
    second.post("/reports/audit_activity/run", json!({"department_id": a.department, "format": "csv"})).await.ok();
    let file = format!("/reports/runs/{}/file", second.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap());
    assert_eq!(second.get(&file).await.status, 200);
    let grant = json!({"user_id": second.id, "scope": "department", "scope_id": a.department, "role": "viewer"});
    a.admin.post("/grants", grant).await.ok();
    second.get(&file).await.refused(403, "forbidden");
    // An evidence pack holds the history of its item.
    let job = a.operator.post(&format!("/items/{item}/exports"), json!({"format": "evidence_pack"})).await.ok();
    let file = format!("/exports/{}/file", job["id"].as_str().unwrap());
    a.viewer.get(&file).await.refused(403, "forbidden");
    a.operator.get(&file).await.refused(404, "not_found");
}

fn names(v: &Value) -> Vec<&str> {
    v.as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect()
}

/// Whoever is named can certify, and whoever is not is refused.
#[tokio::test]
async fn an_item_names_the_people_who_can_certify_it() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let second = site.admin_of(&root, &a, "second").await;
    let (blocked, reset) = (site.admin_of(&root, &a, "blocked").await, site.admin_of(&root, &a, "reset").await);
    let chief = site.person(&root, "chief").await;
    a.admin.post("/grants", json!({"user_id": chief.id, "scope": "workspace", "scope_id": a.workspace, "role": "admin"})).await.ok();
    let new = root.post("/users", json!({"email": "new@echoes.test", "display_name": "new"})).await.ok();
    let grant = json!({"user_id": new["id"], "scope": "department", "scope_id": a.department, "role": "admin"});
    a.admin.post("/grants", grant).await.ok();
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    let seen = a.operator.get(&path).await.ok();
    assert_eq!(names(&seen["certifiers"]), ["admin-alpha", "blocked", "chief", "reset", "second"], "not who never signed in");
    root.patch(&format!("/users/{}", blocked.id), json!({"disabled": true})).await.ok();
    root.post(&format!("/users/{}/reset-password", reset.id), json!({})).await.ok();
    // Four eyes: whoever corrected the text is out, and stays out when somebody else corrects it after them.
    for (who, text) in [(&a.admin, "bila anda bayar inbois"), (&a.operator, "bila anda bayar invois itu")] {
        let s = who.get(&format!("{path}/segments")).await.ok()["items"][0].clone();
        let change = json!({"text": text, "expected_revision": s["revision"]});
        who.patch(&format!("/segments/{}", s["id"].as_str().unwrap()), change).await.ok();
    }
    a.admin.patch(&path, json!({"restricted": true})).await.ok();
    let seen = chief.get(&path).await.ok();
    assert_eq!(names(&seen["certifiers"]), ["chief", "second"]);
    a.admin.certify(&item).await.refused(403, "self_certify");
    for who in [&second, &chief] {
        let done = who.certify(&item).await.ok();
        assert_eq!(done["certifiers"], json!([]), "nobody while it is certified");
        a.admin.post(&format!("{path}/reopen"), json!({"reason": "for the next one"})).await.ok();
    }
    let own = json!({"settings": {"allow_self_certify": true}});
    a.admin.patch(&format!("/departments/{}", a.department), own).await.ok();
    assert_eq!(names(&a.admin.get(&path).await.ok()["certifiers"]), ["admin-alpha", "chief", "second"]);
    a.admin.certify(&item).await.ok();

    // In a sealed case only those who were named for it.
    let sealed =
        second.post("/workspaces", json!({"department_id": a.department, "name": "Sealed", "kind": "case", "sealed": true})).await.ok();
    let hidden = site.recording(&second, sealed["id"].as_str().unwrap(), "Two", "internal").await;
    assert_eq!(names(&second.get(&format!("/items/{hidden}")).await.ok()["certifiers"]), ["second"]);
    a.admin.post(&format!("/items/{hidden}/certify"), json!({"expected_transcript_version": 1})).await.refused(404, "not_found");
}

#[tokio::test]
async fn who_can_sign_off_is_shown_to_those_who_see_who_has_access() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    assert_eq!(a.viewer.get(&path).await.ok()["certifiers"], Value::Null);
    let key = system(&site, &root, &a, "admin", json!(["items:read"]), json!({})).await;
    assert_eq!(key.client.get(&path).await.ok()["certifiers"], Value::Null);
    let listed = a.admin.get("/items").await.ok()["items"][0].clone();
    assert!(listed["id"].is_string() && listed.get("certifiers").is_none(), "{listed}");

    // A statement: everybody who may lock it but the people who wrote it.
    let locked = crate::packs::locked_statement(&site, &root, &a, &item).await;
    assert_eq!(a.operator.get(&format!("/statements/{locked}")).await.ok()["lockers"], json!([]));
    let author = site.admin_of(&root, &a, "author").await;
    let template = author.get("/templates").await.ok()["items"][0]["id"].clone();
    let s = author.post(&format!("{path}/statements"), json!({"template_id": template, "language": "en"})).await.ok();
    assert_eq!(names(&s["lockers"]), ["admin-alpha", "second"]);
    let s = format!("/statements/{}", s["id"].as_str().unwrap());
    assert_eq!(names(&a.operator.get(&s).await.ok()["lockers"]), ["admin-alpha", "second"]);
    assert_eq!(a.viewer.get(&s).await.ok()["lockers"], Value::Null);
}
