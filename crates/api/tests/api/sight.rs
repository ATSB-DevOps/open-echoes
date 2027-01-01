//! Who sees what in reports, the register of model calls, the glossary and the alerts. See CONTRACT section 23.

use crate::common::*;
use serde_json::{Value, json};

const REASON: &str = "Operation Lalang is over";

/// Runs a report and returns the id of the run.
async fn run(who: &Client, kind: &str, body: Value) -> String {
    who.post(&format!("/reports/{kind}/run"), body).await.ok();
    who.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned()
}
async fn text(who: &Client, run: &str) -> String {
    let r = who.get(&format!("/reports/runs/{run}/file")).await;
    assert_eq!(r.status, 200, "{}", r.json());
    String::from_utf8_lossy(&r.body).into_owned()
}
/// One item that is certified, one that was disposed of and one that waits, and a report on each.
async fn busy_department(site: &Site, a: &Office) -> Vec<String> {
    let certified = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.admin.certify(&certified).await.ok();
    let gone = site.recording(&a.operator, &a.workspace, "Two", "internal").await;
    let step = site.step_up(&a.admin).await;
    a.admin.post(&format!("/items/{gone}/dispose"), json!({"reason": REASON, "step_up": step})).await.ok();
    let waits = site.recording(&a.operator, &a.workspace, "Three", "internal").await;
    a.admin.patch(&format!("/items/{waits}"), json!({"retention_until": "2027-01-02"})).await.ok();
    let mut secrets = vec![certified, gone, waits, REASON.to_owned()];
    secrets.push(site.text("SELECT sha256 FROM items LIMIT 1").await);
    for p in [&a.admin, &a.operator, &a.viewer] {
        secrets.extend([p.id.clone(), p.email.clone(), p.email.split('@').next().unwrap().to_owned()]);
    }
    secrets
}

#[tokio::test]
async fn reports_about_the_whole_system_hold_totals_only() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let secrets = busy_department(&site, &a).await;
    let auditor = site.person(&root, "auditor").await;
    root.post("/grants", json!({"user_id": auditor.id, "scope": "platform", "role": "viewer"})).await.ok();
    let kinds = auditor.get("/reports").await.ok();
    assert_eq!(kinds["items"].as_array().unwrap().len(), 9);
    for k in kinds["items"].as_array().unwrap() {
        let kind = k["kind"].as_str().unwrap();
        let id = run(&auditor, kind, json!({"format": "json"})).await;
        let all = text(&auditor, &id).await;
        // The report names who made it.
        let all = all.replace("\"generated_by\": \"auditor\"", "");
        for s in &secrets {
            assert!(!all.contains(s.as_str()), "{kind} shows {s}:\n{all}");
        }
    }
    let id = run(&auditor, "retention_and_disposal", json!({"format": "csv"})).await;
    let all = text(&auditor, &id).await;
    assert!(all.contains("\"Alpha\",\"1\"") && !all.contains("SHA-256"), "{all}");
    let overview = auditor.get("/governance/overview").await.ok();
    assert!(!overview["retention"].to_string().contains(&secrets[2]), "{overview}");
    // Inside the department the same report has its lists.
    let id = run(&a.admin, "retention_and_disposal", json!({"department_id": a.department, "format": "csv"})).await;
    assert!(text(&a.admin, &id).await.contains(REASON));
}

#[tokio::test]
async fn model_calls_follow_the_item() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let open = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let closed = site.recording(&a.operator, &a.workspace, "Two", "internal").await;
    a.admin.patch(&format!("/items/{closed}"), json!({"restricted": true})).await.ok();
    let own = format!("/model-calls?department_id={}", a.department);
    let list = async |p: &Person, path: &str| p.get(path).await.ok()["items"].as_array().unwrap().clone();
    let items = |l: &[Value]| l.iter().map(|c| c["item_id"].as_str().unwrap_or("-").to_owned()).collect::<Vec<_>>();
    assert_eq!(items(&list(&a.admin, &own).await), [closed.clone(), open.clone()]);
    a.viewer.get(&format!("/model-calls?item_id={closed}")).await.refused(404, "not_found");
    a.operator.get(&format!("/model-calls?item_id={open}")).await.refused(403, "forbidden");
    // The administrator of one case follows the calls of that case, and of nothing else.
    let chief = site.person(&root, "chief").await;
    a.admin.post("/grants", json!({"user_id": chief.id, "scope": "workspace", "scope_id": a.workspace, "role": "admin"})).await.ok();
    assert_eq!(items(&list(&chief, &format!("/model-calls?item_id={closed}")).await), std::slice::from_ref(&closed));
    chief.get(&own).await.refused(403, "forbidden");
    // A sealed case stays closed to the administrators of the department, also here.
    let second = site.admin_of(&root, &a, "second").await;
    let sealed =
        second.post("/workspaces", json!({"department_id": a.department, "name": "Sealed", "kind": "case", "sealed": true})).await.ok();
    let hidden = site.recording(&second, sealed["id"].as_str().unwrap(), "Three", "internal").await;
    assert_eq!(items(&list(&second, &own).await).len(), 3);
    assert_eq!(items(&list(&a.admin, &own).await), [closed.clone(), open.clone()]);
    a.admin.get(&format!("/model-calls?item_id={hidden}")).await.refused(404, "not_found");
    for path in ["/model-calls", own.as_str()] {
        let seen = list(&root, path).await;
        assert_eq!((seen.len(), seen[0]["model"].as_str()), (3, Some("gemini-transcribe-1")));
        for c in seen {
            for name in ["item_id", "job_id", "user", "input_sha256", "request_sha256", "output_sha256", "prompt_sha256"] {
                assert_eq!(c[name], Value::Null, "{name} of {c}");
            }
        }
    }
    root.get(&format!("/model-calls?item_id={open}")).await.refused(404, "not_found");
}

#[tokio::test]
async fn the_glossary_is_for_the_department_and_reading_it_is_on_record() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let guest = site.person(&root, "guest").await;
    a.admin.post("/grants", json!({"user_id": guest.id, "scope": "workspace", "scope_id": a.workspace, "role": "admin"})).await.ok();
    let path = format!("/glossary?department_id={}", a.department);
    assert!(guest.get(&path).await.status >= 403, "one workspace is not the department");
    a.viewer.get(&path).await.ok();
    a.viewer.get(&path).await.ok();
    let seen = format!("SELECT count(*) FROM audit_log WHERE action = 'glossary.viewed' AND actor = 'user:{}'", a.viewer.id);
    assert_eq!(site.count(&seen).await, 1);
}

#[tokio::test]
async fn a_report_file_shows_what_its_reader_may_open() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let second = site.admin_of(&root, &a, "second").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.admin.certify(&item).await.ok();
    // Sealed: the other administrator of the department has no access to it.
    a.admin.patch(&format!("/workspaces/{}", a.workspace), json!({"sealed": true})).await.ok();
    second.get(&format!("/items/{item}")).await.refused(404, "not_found");
    let body = |format: &str| json!({"department_id": a.department, "format": format});
    let csv = run(&a.admin, "evidence_status", body("csv")).await;
    assert!(text(&a.admin, &csv).await.contains(&item));
    let theirs = text(&second, &csv).await;
    assert!(!theirs.contains(&item) && theirs.contains("Items certified"), "{theirs}");
    assert_eq!(
        site.count("SELECT count(*) FROM audit_log WHERE action = 'report.download' AND detail LIKE '%\"built_again\":true%'").await,
        1
    );
    // The hash of the stored file is not theirs either.
    let listed = second.get("/reports/runs").await.ok()["items"][0].clone();
    assert_eq!((listed["id"].as_str(), &listed["sha256"]), (Some(csv.as_str()), &Value::Null));
    // A drawn file cannot be built again at once.
    let pdf = run(&a.admin, "evidence_status", body("pdf")).await;
    let work = site.claim(&["report"]).await.unwrap();
    let blob = work.blob("export", b"%PDF").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    assert_eq!(a.admin.get(&format!("/reports/runs/{pdf}/file")).await.status, 200);
    second.get(&format!("/reports/runs/{pdf}/file")).await.refused(409, "run_it_yourself");
}

#[tokio::test]
async fn a_key_for_reports_does_not_read_the_audit_log_or_who_has_access() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let body = json!({"department_id": a.department, "format": "csv"});
    let all = ["usage_and_cost", "security_events", "audit_activity", "access_review"];
    for (scopes, allowed) in [(json!(["reports:read"]), 1), (json!(["reports:read", "audit:read"]), 3)] {
        let s = crate::integration::system(&site, &root, &a, "admin", scopes, json!({})).await;
        for (n, kind) in all.iter().enumerate() {
            let r = s.client.post(&format!("/reports/{kind}/run"), body.clone()).await;
            if n < allowed {
                r.ok();
            } else {
                r.refused(403, "key_scope");
            }
        }
        let listed = s.client.get("/reports").await.ok().to_string();
        assert!(!listed.contains("access_review") && listed.contains("audit_activity") == (allowed == 3), "{listed}");
        // Nor what a person ran.
        let person = run(&a.admin, "access_review", body.clone()).await;
        assert!(s.client.get(&format!("/reports/runs/{person}/file")).await.status >= 403);
    }
}

#[tokio::test]
async fn a_review_of_a_workspace_shows_that_workspace() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (chief, helper) = (site.person(&root, "chief").await, site.person(&root, "helper").await);
    for (p, role) in [(&chief, "admin"), (&helper, "operator")] {
        a.admin.post("/grants", json!({"user_id": p.id, "scope": "workspace", "scope_id": a.workspace, "role": role})).await.ok();
    }
    let body = json!({"workspace_id": a.workspace, "format": "csv"});
    helper.post("/reports/access_review/run", body.clone()).await.refused(403, "forbidden");
    let id = run(&chief, "access_review", body).await;
    let seen = text(&chief, &id).await;
    assert!(seen.contains("helper@echoes.test") && !seen.contains("operator-alpha@"), "{seen}");
}

#[tokio::test]
async fn nobody_outside_silences_an_alert_of_a_department() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings": {"daily_cost_cap_usd": 0.0001}})).await.ok();
    echoes_api::measures::alerts::evaluate(&site.state).await.unwrap();
    let list = root.get("/alerts").await.ok();
    let alert = list["items"].as_array().unwrap().iter().find(|x| x["department_id"] == a.department.as_str()).unwrap().clone();
    assert_eq!(alert["can_acknowledge"], false);
    let path = format!("/alerts/{}/acknowledge", alert["id"].as_str().unwrap());
    root.post(&path, json!({"note": "nothing to see here"})).await.refused(403, "forbidden");
    a.admin.post(&path, json!({"note": "I am looking"})).await.ok();
}
