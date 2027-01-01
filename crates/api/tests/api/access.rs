use crate::common::*;
use serde_json::json;

#[tokio::test]
async fn departments_are_closed_to_each_other() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let item = site.recording(&a.operator, &a.workspace, "Interview one", "internal").await;
    let segment = a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    // Everything of Alpha looks missing to Beta's administrator, and to the platform administrator.
    for who in [&b.admin, &root] {
        for path in [
            format!("/items/{item}"),
            format!("/items/{item}/segments"),
            format!("/items/{item}/media"),
            format!("/items/{item}/original"),
            format!("/items/{item}/waveform"),
            format!("/segments/{segment}/lineage"),
        ] {
            who.get(&path).await.refused(404, "not_found");
        }
        who.patch(&format!("/items/{item}"), json!({"title": "x"})).await.refused(404, "not_found");
        who.patch(&format!("/segments/{segment}"), json!({"text": "x", "expected_revision": 1})).await.refused(404, "not_found");
        who.post(&format!("/items/{item}/exports"), json!({"format": "txt"})).await.refused(404, "not_found");
        who.post(&format!("/items/{item}/certify"), json!({"expected_transcript_version": 1})).await.refused(404, "not_found");
        assert_eq!(who.get("/items").await.ok()["items"], json!([]));
        assert_eq!(who.post("/search", json!({"q": "invois"})).await.ok()["items"], json!([]));
        assert_eq!(who.post("/search", json!({"q":"invois"})).await.ok(), who.post("/search", json!({"q":"absent"})).await.ok());
        assert_eq!(who.upload(&a.workspace, "x", "internal", b"RIFF").await.status, 404);
    }
    assert_eq!(b.admin.get(&format!("/workspaces?department_id={}", a.department)).await.ok()["items"], json!([]));
    b.admin.get(&format!("/audit?department_id={}", a.department)).await.refused(404, "not_found");
    b.admin.get(&format!("/dashboards/department?department_id={}", a.department)).await.refused(404, "not_found");
    // Roles within the department.
    assert_eq!(a.viewer.get("/items").await.ok()["items"].as_array().unwrap().len(), 1);
    a.viewer.patch(&format!("/segments/{segment}"), json!({"text": "x", "expected_revision": 1})).await.refused(403, "forbidden");
    a.viewer.upload(&a.workspace, "x", "internal", b"RIFF").await.refused(403, "forbidden");
    a.operator.post(&format!("/items/{item}/certify"), json!({"expected_transcript_version": 1})).await.refused(403, "forbidden");
}

#[tokio::test]
async fn sealed_workspaces_and_restricted_items_need_their_own_access() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    // Restricted: only the list and administrators.
    a.admin.patch(&path, json!({"restricted": true})).await.ok();
    a.viewer.get(&path).await.refused(404, "not_found");
    assert_eq!(a.viewer.get("/items").await.ok()["items"], json!([]));
    assert_eq!(a.viewer.post("/search", json!({"q": "invois"})).await.ok()["items"], json!([]));
    a.admin.put(&format!("{path}/acl"), json!({"user_ids": [a.viewer.id]})).await.ok();
    a.viewer.get(&path).await.ok();
    a.admin.put(&format!("{path}/acl"), json!({"user_ids": []})).await.ok();
    a.viewer.get(&path).await.refused(404, "not_found");
    a.admin.patch(&path, json!({"restricted": false})).await.ok();
    // Sealed: a department grant is no longer enough. The administrator made the workspace and keeps it.
    a.admin.patch(&format!("/workspaces/{}", a.workspace), json!({"sealed": true})).await.ok();
    a.viewer.get(&path).await.refused(404, "not_found");
    a.admin.get(&path).await.ok();
    a.admin.post("/grants", json!({"user_id": a.viewer.id, "scope": "workspace", "scope_id": a.workspace, "role": "viewer"})).await.ok();
    a.viewer.get(&path).await.ok();
}

#[tokio::test]
async fn break_glass_opens_a_department_for_reading_and_leaves_traces() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    root.get(&path).await.refused(404, "not_found");
    root.post("/grants", json!({"user_id": root.id, "scope": "department", "scope_id": a.department, "role": "admin"}))
        .await
        .refused(403, "department_admin_only");
    let reason = "Court order 12/2026 asks for this recording today";
    let step = site.step_up(&root).await;
    root.post("/break-glass", json!({"department_id": a.department, "reason": "too short", "minutes": 10, "step_up": step}))
        .await
        .refused(400, "invalid_request");
    let step = site.step_up(&root).await;
    assert_eq!(
        root.post("/break-glass", json!({"department_id": a.department, "reason": reason, "minutes": 61, "step_up": step})).await.status,
        400
    );
    root.post("/break-glass", json!({"department_id": a.department, "reason": reason, "minutes": 10}))
        .await
        .refused(403, "step_up_required");
    let step = site.step_up(&root).await;
    let glass =
        root.post("/break-glass", json!({"department_id": a.department, "reason": reason, "minutes": 10, "step_up": step})).await.ok();
    root.get(&path).await.ok();
    assert_eq!(root.post("/search", json!({"q":"invois"})).await.ok()["items"][0]["item_id"], item);
    assert_eq!(root.get("/me").await.ok()["break_glass"].as_array().unwrap().len(), 1);
    root.patch(&path, json!({"title": "x"})).await.refused(403, "forbidden");
    for chain in ["platform=true".to_owned(), format!("department_id={}", a.department)] {
        let who = if chain.starts_with('p') { &root } else { &a.admin };
        let v = who.get(&format!("/audit?{chain}&action=break_glass.opened")).await.ok();
        assert_eq!(v["items"].as_array().unwrap().len(), 1, "{chain}");
    }
    root.post(&format!("/break-glass/{}/end", glass["id"].as_str().unwrap()), json!({})).await.ok();
    root.get(&path).await.refused(404, "not_found");
}

#[tokio::test]
async fn the_last_platform_administrator_stays() {
    let site = Site::new().await;
    let root = site.setup().await;
    let grants = root.get("/grants?scope=platform").await.ok();
    let id = grants["items"][0]["id"].as_str().unwrap().to_owned();
    root.delete(&format!("/grants/{id}")).await.refused(409, "own_account");
    root.patch(&format!("/users/{}", root.id), json!({"disabled": true})).await.refused(409, "own_account");
    root.post("/grants", json!({"user_id": root.id, "scope": "platform", "role": "viewer"})).await.refused(409, "own_account");
}

#[tokio::test]
async fn people_and_access_can_be_managed() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    assert_eq!(root.get("/departments").await.ok()["items"].as_array().unwrap().len(), 1);
    // A session can be ended from another one, and only one's own.
    let mut second = site.browser();
    let v = second.post("/auth/login", json!({"email": a.viewer.email, "password": PASSWORD})).await.ok();
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    let code = site.code_for(&a.viewer.email).await;
    second.sign_in(json!({"ticket": v["ticket"], "code": code})).await;
    let sessions = a.viewer.get("/me/sessions").await.ok();
    let other = sessions["items"].as_array().unwrap().iter().find(|s| s["current"] == false).unwrap()["id"].as_str().unwrap().to_owned();
    assert_ne!(a.operator.delete(&format!("/me/sessions/{other}")).await.status, 204);
    second.get("/me").await.ok();
    assert_eq!(a.viewer.delete(&format!("/me/sessions/{other}")).await.status, 204);
    second.get("/me").await.refused(401, "unauthenticated");
    // A new password ends the other sessions and works at once.
    a.viewer
        .post("/me/password", json!({"current": "wrong wrong wrong", "new": "another long password"}))
        .await
        .refused(400, "wrong_password");
    let r = a.viewer.post("/me/password", json!({"current": PASSWORD, "new": "another long password"})).await;
    assert!(r.status < 300, "{}", r.json());
    second.post("/auth/login", json!({"email": a.viewer.email, "password": PASSWORD})).await.refused(401, "sign_in_failed");
    // Taking a grant away works at once.
    let grants = a.admin.get(&format!("/grants?scope=department&id={}", a.department)).await.ok();
    let grant = grants["items"].as_array().unwrap().iter().find(|g| g["user"]["id"] == a.operator.id.as_str()).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    a.operator.get(&format!("/dashboards/workspace?workspace_id={}", a.workspace)).await.ok();
    assert_eq!(a.admin.delete(&format!("/grants/{grant}")).await.status, 204);
    a.operator.get(&format!("/dashboards/workspace?workspace_id={}", a.workspace)).await.refused(404, "not_found");
    // Rules for groups from single sign-on.
    let rule = root
        .post("/oidc-rules", json!({"group": "officers", "scope": "department", "scope_id": a.department, "role": "viewer"}))
        .await
        .ok();
    assert_eq!(root.delete(&format!("/oidc-rules/{}", rule["id"].as_str().unwrap())).await.status, 204);
    // An authenticator can be reset by an administrator; the person then uses codes by mail again.
    let r = root.post(&format!("/users/{}/reset-mfa", a.admin.id), json!({})).await;
    assert!(r.status < 300, "{}", r.json());
    a.admin.get("/me").await.refused(401, "unauthenticated");
}
