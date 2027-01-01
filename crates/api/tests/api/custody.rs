//! Only a department's own administrators give access to it.

use crate::common::*;
use serde_json::{Value, json};

fn grant(user: &str, office: &Office, role: &str) -> Value {
    json!({"user_id": user, "scope": "department", "scope_id": office.department, "role": role})
}

#[tokio::test]
async fn a_platform_administrator_gives_nobody_access_to_a_department() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let account = root.post("/service-accounts", json!({"name": "Helper"})).await.ok()["id"].as_str().unwrap().to_owned();
    let friend = site.person(&root, "friend").await;
    for who in [&account, &friend.id, &root.id] {
        for role in ["viewer", "admin"] {
            root.post("/grants", grant(who, &a, role)).await.refused(403, "department_admin_only");
        }
        root.post("/grants", json!({"user_id": who, "scope": "workspace", "scope_id": a.workspace, "role": "viewer"}))
            .await
            .refused(404, "not_found");
    }
    friend.get(&format!("/items/{item}")).await.refused(404, "not_found");
    // Nor by way of a key for an account that the department trusts.
    a.admin.post("/grants", grant(&account, &a, "viewer")).await.ok();
    let key = json!({"name": "k", "expires_days": 1, "scopes": ["items:read"], "step_up": site.step_up(&root).await});
    root.post(&format!("/service-accounts/{account}/keys"), key).await.refused(403, "department_admin_only");
    // Taking access away opens nothing, so that is still possible.
    let grants = root.get(&format!("/grants?scope=department&id={}", a.department)).await.ok();
    let viewer = grants["items"].as_array().unwrap().iter().find(|g| g["user"]["id"] == a.viewer.id.as_str()).unwrap().clone();
    assert_eq!(root.delete(&format!("/grants/{}", viewer["id"].as_str().unwrap())).await.status, 204);
}

#[tokio::test]
async fn keys_made_before_an_account_was_trusted_stop() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let account = root.post("/service-accounts", json!({"name": "Helper"})).await.ok()["id"].as_str().unwrap().to_owned();
    let make = async |who: &Person| {
        let key = json!({"name": "k", "expires_days": 1, "scopes": ["items:read"], "step_up": site.step_up(who).await});
        who.post(&format!("/service-accounts/{account}/keys"), key).await
    };
    let mut early = site.browser();
    early.bearer = Some(make(&root).await.ok()["key"].as_str().unwrap().to_owned());
    assert_eq!(early.get("/items").await.status, 200);
    a.admin.post("/grants", grant(&account, &a, "viewer")).await.ok();
    early.get(&format!("/items/{item}")).await.refused(401, "unauthenticated");
    let mut own = site.browser();
    own.bearer = Some(make(&a.admin).await.ok()["key"].as_str().unwrap().to_owned());
    own.get(&format!("/items/{item}")).await.ok();
    // Another department does not see it, unless it is used there too: then not where else it goes and not its keys.
    assert_eq!(b.admin.get("/service-accounts").await.ok()["items"], json!([]));
    let seen = a.admin.get("/service-accounts").await.ok()["items"][0].clone();
    assert_eq!(seen["keys"].as_array().unwrap().len(), 2);
    a.viewer.get("/service-accounts").await.refused(403, "forbidden");
    // Alpha's key must not open Beta as well.
    b.admin.post("/grants", grant(&account, &b, "viewer")).await.ok();
    let seen = b.admin.get("/service-accounts").await.ok()["items"][0].clone();
    assert_eq!((seen["name"].as_str(), &seen["keys"], seen["grants"].as_array().unwrap().len()), (Some("Helper"), &json!([]), 1));
    own.get(&format!("/items/{item}")).await.refused(401, "unauthenticated");
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    make(&a.admin).await.refused(403, "department_admin_only");
}

#[tokio::test]
async fn a_reset_closes_the_departments_until_they_agree() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    // The administrator of the platform resets both steps and signs in as the person.
    assert!(root.post(&format!("/users/{}/reset-mfa", a.operator.id), json!({})).await.status < 300);
    let link = root.post(&format!("/users/{}/reset-password", a.operator.id), json!({})).await.ok();
    let token = link["reset_url"].as_str().unwrap().split_once('#').unwrap().1;
    let guest = site.browser();
    assert!(guest.post("/auth/reset/complete", json!({"token": token, "password": "another long password"})).await.status < 300);
    let thief = site.sign_in(&a.operator.email, "another long password").await;
    thief.get(&path).await.refused(404, "not_found");
    let me = thief.get("/me").await.ok();
    assert_eq!((me["grants"].clone(), me["suspended"][0]["department"].as_str()), (json!([]), Some("Alpha")));
    // Someone else in the department decides.
    let list = root.get("/access-restorations").await.ok();
    assert_eq!(list["total"].as_u64().unwrap() as usize, list["items"].as_array().unwrap().len());
    let list = list["items"].clone();
    assert_eq!((list[0]["may_approve"].clone(), list[0]["reset_by"]["id"].as_str()), (json!(false), Some(root.id.as_str())));
    let approve = format!("/access-restorations/{}/approve", list[0]["id"].as_str().unwrap());
    root.post(&approve, json!({})).await.refused(403, "forbidden");
    thief.post(&approve, json!({})).await.refused(404, "not_found");
    assert_eq!(a.admin.get("/access-restorations").await.ok()["items"][0]["may_approve"], true);
    a.viewer.get("/access-restorations").await.refused(403, "forbidden");
    assert_eq!(a.admin.post(&approve, json!({})).await.status, 204);
    thief.get(&path).await.ok();
    assert_eq!(a.admin.get("/access-restorations").await.ok()["items"], json!([]));
    for chain in [a.department.as_str(), "00000000-0000-0000-0000-000000000000"] {
        let n = site
            .count(&format!("SELECT count(*) FROM audit_log WHERE chain = '{chain}' AND action IN ('access.suspended', 'access.restored')"))
            .await;
        assert_eq!(n, 3, "{chain}");
    }
}

#[tokio::test]
async fn an_invitation_for_an_account_in_use_counts_as_a_reset() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    // Someone who has only ever come in through single sign-on has no password.
    site.sql(&format!("UPDATE users SET password_hash = NULL, oidc_issuer = 'x', oidc_subject = 'y' WHERE id = '{}'", a.operator.id)).await;
    let link = root.post(&format!("/users/{}/invite", a.operator.id), json!({})).await.ok();
    let token = site.invited(&link, &a.operator.email).await;
    let mut thief = site.browser();
    let v = thief.post("/auth/invite/accept", json!({"token": token, "password": "another long password"})).await.ok();
    let code = site.code_for(&a.operator.email).await;
    thief.sign_in(json!({"ticket": v["ticket"], "code": code})).await;
    thief.get(&format!("/items/{item}")).await.refused(404, "not_found");
    assert_eq!(thief.get("/me").await.ok()["suspended"][0]["reason"], "password_reset");
}

#[tokio::test]
async fn an_empty_department_gets_its_first_administrator_and_no_more() {
    let site = Site::new().await;
    let root = site.setup().await;
    let d = root.post("/departments", json!({"name": "Alpha"})).await.ok();
    assert_eq!((d["admin_state"].as_str(), d["proposal"].clone()), (Some("empty"), Value::Null));
    let name = |id: &str, role: &str| json!({"user_id": id, "scope": "department", "scope_id": d["id"], "role": role});
    let account = root.post("/service-accounts", json!({"name": "Helper"})).await.ok()["id"].as_str().unwrap().to_owned();
    root.post("/grants", name(&account, "admin")).await.refused(403, "department_admin_only");
    root.post("/grants", name(&root.id, "viewer")).await.refused(403, "department_admin_only");
    let first = json!({"email": root.email, "scope": "department", "scope_id": d["id"], "role": "admin"});
    root.post("/grants", first).await.ok();
    assert_eq!(root.get("/departments").await.ok()["items"][0]["admin_state"], "ok");
    let admins = root.get("/governance/overview").await.ok()["departments"][0]["admins"].clone();
    assert_eq!((admins[0]["id"].as_str(), admins[0]["platform_admin"].clone()), (Some(root.id.as_str()), json!(true)));
}

#[tokio::test]
async fn setup_can_make_the_first_department() {
    let site = Site::new().await;
    let mut c = site.browser();
    let mut body = json!({"setup_token": SETUP_TOKEN, "organisation": "X", "email": "root@echoes.test", "display_name": "R", "password": PASSWORD, "department_admin": true});
    c.post("/setup", body.clone()).await.refused(400, "invalid_request");
    body["department"] = "Legal".into();
    let v = c.post("/setup", body).await.ok();
    let code = site.code_for("root@echoes.test").await;
    c.sign_in(json!({"ticket": v["ticket"], "code": code})).await;
    let d = c.get("/departments").await.ok()["items"][0].clone();
    assert_eq!((d["name"].as_str(), d["my_role"].as_str(), d["admin_state"].as_str()), (Some("Legal"), Some("admin"), Some("ok")));
    c.post("/workspaces", json!({"department_id": d["id"], "name": "Cases", "kind": "case"})).await.ok();
}

// The tests below use functions that came with the fixes.

/// An office with content whose only administrator has left.
async fn orphan(site: &Site, root: &Person) -> (Office, String) {
    let a = site.office(root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    root.patch(&format!("/users/{}", a.admin.id), json!({"disabled": true})).await.ok();
    // Long enough ago that waiting is a way again.
    site.sql("UPDATE departments SET admins_lost_at = admins_lost_at - interval '91 days'").await;
    (a, item)
}

#[tokio::test]
async fn one_administrator_alone_waits_and_the_department_can_object() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, item) = orphan(&site, &root).await;
    let b = site.office(&root, "Beta").await;
    assert_eq!(root.get("/departments").await.ok()["items"][0]["admin_state"], "orphaned");
    root.post("/grants", grant(&root.id, &a, "admin")).await.refused(403, "department_admin_only");
    let path = format!("/departments/{}/admin-proposals", a.department);
    let ask = json!({"email": root.email, "reason": "The head of the department has left"});
    a.operator.post(&path, ask.clone()).await.refused(403, "forbidden");
    root.post(&format!("/departments/{}/admin-proposals", b.department), ask.clone()).await.refused(409, "has_admin");
    let p = root.post(&path, ask.clone()).await.ok();
    assert_eq!((p["takes_effect_at"].is_string(), p["may_approve"].clone(), p["needs"].as_str()), (true, json!(false), Some("wait")));
    root.post(&path, ask.clone()).await.refused(409, "proposal_open");
    // Everyone in the department sees it and may stop it; nobody else.
    assert_eq!(a.viewer.get("/me").await.ok()["admin_proposals"][0]["may_object"], true);
    assert_eq!(b.viewer.get("/me").await.ok()["admin_proposals"], json!([]));
    let object = format!("/admin-proposals/{}/object", p["id"].as_str().unwrap());
    b.viewer.post(&object, json!({"reason": "I do not like it"})).await.refused(404, "not_found");
    assert_eq!(a.viewer.post(&object, json!({"reason": "Nobody asked us"})).await.status, 204);
    a.viewer.post(&object, json!({"reason": "Nobody asked us"})).await.refused(404, "not_found");
    // Without an objection it takes effect after the waiting time, and not before.
    let p = root.post(&path, ask).await.ok();
    root.post(&format!("/admin-proposals/{}/approve", p["id"].as_str().unwrap()), json!({})).await.refused(403, "forbidden");
    echoes_api::custody::run_due(&site.state).await.unwrap();
    root.get(&format!("/items/{item}")).await.refused(404, "not_found");
    site.sql("UPDATE admin_proposals SET takes_effect_at = now() - interval '1 minute' WHERE closed_at IS NULL").await;
    echoes_api::custody::run_due(&site.state).await.unwrap();
    root.get(&format!("/items/{item}")).await.ok();
    let d = root.get("/departments").await.ok()["items"][0].clone();
    assert_eq!((d["admin_state"].as_str(), d["proposal"].clone()), (Some("ok"), Value::Null));
    let n =
        site.count(&format!("SELECT count(*) FROM audit_log WHERE chain = '{}' AND action LIKE 'admin_proposal.%'", a.department)).await;
    assert_eq!(n, 4);
}

#[tokio::test]
async fn a_second_platform_administrator_decides_and_cannot_be_made_up() {
    let site = Site::new().await;
    let root = site.setup().await;
    let second = site.person(&root, "second").await;
    root.post("/grants", json!({"user_id": second.id, "scope": "platform", "role": "admin"})).await.ok();
    site.sql("UPDATE grants SET created_at = now() - interval '80 hours' WHERE scope = 'platform'").await;
    let (a, item) = orphan(&site, &root).await;
    let new = site.person(&root, "new-head").await;
    let p = root
        .post(
            &format!("/departments/{}/admin-proposals", a.department),
            json!({"email": new.email, "reason": "The head of the department has left"}),
        )
        .await
        .ok();
    assert_eq!((p["takes_effect_at"].clone(), p["needs"].as_str()), (Value::Null, Some("second_admin")));
    let approve = format!("/admin-proposals/{}/approve", p["id"].as_str().unwrap());
    root.post(&approve, json!({})).await.refused(403, "forbidden");
    // An account that was made just now to approve with does not count, and neither does one that was just reset.
    let puppet = site.person(&root, "puppet").await;
    root.post("/grants", json!({"user_id": puppet.id, "scope": "platform", "role": "admin"})).await.ok();
    puppet.post(&approve, json!({})).await.refused(403, "forbidden");
    site.sql(&format!("UPDATE users SET last_reset_at = now() WHERE id = '{}'", second.id)).await;
    second.post(&approve, json!({})).await.refused(403, "forbidden");
    // With nobody left to approve, the waiting time starts.
    echoes_api::custody::run_due(&site.state).await.unwrap();
    assert!(second.get("/departments").await.ok()["items"][0]["proposal"]["takes_effect_at"].is_string());
    site.sql("UPDATE users SET last_reset_at = NULL").await;
    assert_eq!(second.get("/departments").await.ok()["items"][0]["proposal"]["may_approve"], true);
    assert_eq!(second.post(&approve, json!({})).await.status, 204);
    new.get(&format!("/items/{item}")).await.ok();
    second.get(&format!("/items/{item}")).await.refused(404, "not_found");
}

#[tokio::test]
async fn a_reset_in_a_department_with_one_administrator_is_not_the_end() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let second = site.person(&root, "second").await;
    root.post("/grants", json!({"user_id": second.id, "scope": "platform", "role": "admin"})).await.ok();
    assert!(root.post(&format!("/users/{}/reset-mfa", a.admin.id), json!({})).await.status < 300);
    let id = second.get("/access-restorations").await.ok()["items"][0].clone();
    let approve = format!("/access-restorations/{}/approve", id["id"].as_str().unwrap());
    assert_eq!(id["may_approve"], false, "made a platform administrator only just now");
    second.post(&approve, json!({})).await.refused(403, "forbidden");
    site.sql("UPDATE grants SET created_at = now() - interval '80 hours' WHERE scope = 'platform'").await;
    root.post(&approve, json!({})).await.refused(403, "forbidden");
    assert_eq!(second.post(&approve, json!({})).await.status, 204);
    // Someone who runs both the platform and the department, with nobody beside them, may do it after the waiting time.
    let d = root.post("/departments", json!({"name": "Small"})).await.ok()["id"].as_str().unwrap().to_owned();
    let access = |id: &str, role: &str| json!({"user_id": id, "scope": "department", "scope_id": d, "role": role});
    root.post("/grants", access(&root.id, "admin")).await.ok();
    let clerk = site.person(&root, "clerk").await;
    root.post("/grants", access(&clerk.id, "operator")).await.ok();
    root.patch(&format!("/users/{}", second.id), json!({"disabled": true})).await.ok();
    assert!(root.post(&format!("/users/{}/reset-mfa", clerk.id), json!({})).await.status < 300);
    let id = root.get("/access-restorations").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    root.post(&format!("/access-restorations/{id}/approve"), json!({})).await.refused(403, "forbidden");
    site.sql("UPDATE access_suspensions SET reset_at = now() - interval '73 hours' WHERE restored_at IS NULL").await;
    assert_eq!(root.post(&format!("/access-restorations/{id}/approve"), json!({})).await.status, 204);
}

#[tokio::test]
async fn whoever_removed_the_last_administrator_does_not_choose_the_next() {
    let site = Site::new().await;
    let root = site.setup().await;
    let ask = json!({"email": root.email, "reason": "The head of the department has left"});
    // Disabling the account, resetting it and taking the access away come to the same.
    for (n, name) in ["Alpha", "Beta", "Gamma"].iter().enumerate() {
        let a = site.office(&root, name).await;
        let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
        match n {
            0 => drop(root.patch(&format!("/users/{}", a.admin.id), json!({"disabled": true})).await.ok()),
            1 => assert!(root.post(&format!("/users/{}/reset-mfa", a.admin.id), json!({})).await.status < 300),
            _ => {
                let grants = root.get(&format!("/grants?scope=department&id={}", a.department)).await.ok();
                let grant = grants["items"].as_array().unwrap().iter().find(|g| g["role"] == "admin").unwrap()["id"].clone();
                assert_eq!(root.delete(&format!("/grants/{}", grant.as_str().unwrap())).await.status, 204);
            }
        }
        let lost = format!("SELECT count(*) FROM audit_log WHERE chain = '{}' AND action = 'department.admins_lost'", a.department);
        assert_eq!(site.count(&lost).await, 1, "{name}");
        let p = root.post(&format!("/departments/{}/admin-proposals", a.department), ask.clone()).await.ok();
        assert_eq!(
            (p["needs"].as_str(), p["takes_effect_at"].clone(), p["may_approve"].clone()),
            (Some("server"), Value::Null, json!(false))
        );
        // No waiting time helps, whatever the row says.
        site.sql("UPDATE admin_proposals SET proposed_at = now() - interval '80 hours', takes_effect_at = now() - interval '1 hour' WHERE closed_at IS NULL").await;
        echoes_api::custody::run_due(&site.state).await.unwrap();
        root.get(&format!("/items/{item}")).await.refused(404, "not_found");
        let (ok, text) = site.program(&["approve-admin-proposal", p["id"].as_str().unwrap()], &["DATABASE_OWNER_URL"]).await;
        assert!(ok, "{name}: {text}");
        root.get(&format!("/items/{item}")).await.ok();
        let (ok, _) = site.program(&["approve-admin-proposal", p["id"].as_str().unwrap()], &["DATABASE_OWNER_URL"]).await;
        assert!(!ok, "a proposal is used once");
    }
    assert!(site.count("SELECT count(*) FROM audit_log WHERE actor LIKE 'server:%'").await >= 3);
}

#[tokio::test]
async fn a_second_administrator_can_decide_at_once_after_the_first_removed_one() {
    let site = Site::new().await;
    let root = site.setup().await;
    let second = site.person(&root, "second").await;
    root.post("/grants", json!({"user_id": second.id, "scope": "platform", "role": "admin"})).await.ok();
    site.sql("UPDATE grants SET created_at = now() - interval '80 hours' WHERE scope = 'platform'").await;
    let a = site.office(&root, "Alpha").await;
    root.patch(&format!("/users/{}", a.admin.id), json!({"disabled": true})).await.ok();
    let ask = json!({"email": a.operator.email, "reason": "The head of the department has left"});
    let p = root.post(&format!("/departments/{}/admin-proposals", a.department), ask).await.ok();
    assert_eq!(p["needs"], "second_admin");
    // Losing the second one does not open the waiting way either.
    site.sql(&format!("UPDATE users SET last_reset_at = now() WHERE id = '{}'", second.id)).await;
    echoes_api::custody::run_due(&site.state).await.unwrap();
    let v = root.get("/departments").await.ok()["items"][0]["proposal"].clone();
    assert_eq!((v["needs"].as_str(), v["takes_effect_at"].clone()), (Some("server"), Value::Null));
    site.sql("UPDATE users SET last_reset_at = NULL").await;
    assert_eq!(second.post(&format!("/admin-proposals/{}/approve", p["id"].as_str().unwrap()), json!({})).await.status, 204);
    assert_eq!(a.operator.get("/me").await.ok()["grants"].as_array().unwrap().iter().filter(|g| g["role"] == "admin").count(), 1);
}
