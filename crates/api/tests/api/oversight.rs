//! Dashboards, governance, health, alerts, reports, and the smaller administrative routes.

use crate::common::*;
use echoes_api::{background, measures, reports};
use serde_json::{Value, json};

#[tokio::test]
async fn dashboards_count_what_the_person_may_open() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let one = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let two = site.recording(&a.operator, &a.workspace, "Two", "internal").await;
    let segment = a.viewer.get(&format!("/items/{one}/segments")).await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    a.operator.patch(&format!("/segments/{segment}"), json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    a.admin.certify(&one).await.ok();
    a.admin.patch(&format!("/items/{two}"), json!({"restricted": true})).await.ok();
    let path = format!("/dashboards/department?department_id={}", a.department);
    let v = a.admin.get(&path).await.ok();
    let count = |v: &Value, list: &str, key: &str, name: &str| {
        v[list].as_array().unwrap().iter().find(|x| x[key] == name).map_or(0, |x| x["count"].as_i64().unwrap())
    };
    assert_eq!((count(&v, "items_by_status", "status", "certified"), count(&v, "items_by_status", "status", "needs_review")), (1, 1));
    assert_eq!((v["backlog"].as_array().unwrap().len(), count(&v, "backlog", "bucket", "0-1d")), (4, 1));
    // One of eight words of the certified item was changed.
    let c = &v["corrections_per_100_words"][0];
    assert_eq!((c["words"].as_i64(), c["value"].as_f64()), (Some(8), Some(12.5)));
    assert!(v["cost"]["today_usd"].as_f64().unwrap() > 0.0 && v["turnaround"]["upload_to_draft"]["median_s"].is_number());
    for key in ["items_by_status", "audio_hours", "cost", "reviewers", "disagree_rate"] {
        assert!(v["definitions"][key].is_string());
    }
    // The restricted item is not counted for people who cannot open it.
    let v = a.viewer.get(&path).await.ok();
    assert_eq!(count(&v, "items_by_status", "status", "needs_review"), 0);
    let v = a.viewer.get(&format!("/dashboards/workspace?workspace_id={}", a.workspace)).await.ok();
    assert_eq!(count(&v, "items_by_status", "status", "certified"), 1);
    b.viewer.get(&format!("/dashboards/workspace?workspace_id={}", a.workspace)).await.refused(404, "not_found");
    // The platform view has totals only, and nobody else may see it.
    let v = root.get("/dashboards/platform").await.ok();
    assert_eq!(
        (v["departments"].as_i64(), v["items_by_day"][0]["count"].as_i64(), v["ai"][0]["calls"].as_i64()),
        (Some(2), Some(2), Some(2))
    );
    assert!(v["active_users"].as_i64().unwrap() >= 7 && v["storage_bytes"].as_i64().unwrap() > 0);
    assert!(a.admin.get("/dashboards/platform").await.status >= 403);
    let g = root.get("/governance/overview").await.ok();
    assert_eq!(
        (g["departments"].as_array().unwrap().len(), g["review"]["certified"].as_i64(), g["review"]["segments_edited"].as_i64()),
        (2, Some(1), Some(1))
    );
    let g = a.admin.get(&format!("/governance/overview?department_id={}", a.department)).await.ok();
    assert_eq!((g["departments"].as_array().unwrap().len(), g["chains"].as_array().unwrap().len()), (1, 1));
    assert_eq!(a.viewer.get("/governance/prompts").await.ok()["items"].as_array().unwrap().len(), 7);
    let calls = root.get("/model-calls").await.ok();
    assert_eq!(calls["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn every_report_runs_for_every_scope_it_offers() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let item = site.recording(&a.operator, &a.workspace, "Words of a title", "internal").await;
    a.admin.certify(&item).await.ok();
    let list = a.admin.get("/reports").await.ok();
    assert_eq!(list["items"].as_array().unwrap().len(), 9);
    assert!(list["items"].as_array().unwrap().iter().all(|r| !r["scopes"].as_array().unwrap().contains(&json!("platform"))));
    b.admin.post("/reports/audit_activity/run", json!({"department_id": a.department, "format": "csv"})).await.refused(404, "not_found");
    a.admin
        .post("/reports/audit_activity/run", json!({"workspace_id": a.workspace, "format": "csv"}))
        .await
        .refused(400, "invalid_request");
    a.admin.post("/reports/usage_and_cost/run", json!({"format": "csv"})).await.refused(403, "forbidden");
    // The limit on reports per minute is not what is tested here.
    let run = async |who: &Person, kind: &str, body: &Value| loop {
        let r = who.post(&format!("/reports/{kind}/run"), body.clone()).await;
        if r.status != 429 {
            break r.ok();
        }
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
    };
    let mut n = 0;
    for r in root.get("/reports").await.ok()["items"].as_array().unwrap().iter().chain(list["items"].as_array().unwrap()) {
        for scope in r["scopes"].as_array().unwrap() {
            let (who, mut body) = match scope.as_str().unwrap() {
                "platform" => (&root, json!({})),
                "department" => (&a.admin, json!({"department_id": a.department})),
                _ => (&a.admin, json!({"workspace_id": a.workspace})),
            };
            if who.id == root.id && scope != "platform" {
                continue;
            }
            for format in ["csv", "json"] {
                body["format"] = format.into();
                let job = run(who, r["kind"].as_str().unwrap(), &body).await;
                assert_eq!(job["status"], "done");
                n += 1;
            }
        }
    }
    assert_eq!(n, (9 + 9 + 6) * 2);
    let runs = a.admin.get("/reports/runs?limit=100").await.ok();
    let mut texts = String::new();
    for run in runs["items"].as_array().unwrap() {
        let f = a.admin.get(&format!("/reports/runs/{}/file", run["id"].as_str().unwrap())).await;
        assert_eq!(sha256(&f.body), run["sha256"].as_str().unwrap());
        texts.push_str(&String::from_utf8_lossy(&f.body));
    }
    assert!(texts.contains("Words of a title") && !texts.contains("bila anda"));
    assert!(!texts.contains("Whole system") && texts.contains("operator-alpha"));
    // Others see neither the list nor the file.
    assert_eq!(b.admin.get("/reports/runs").await.ok()["items"], json!([]));
    let id = runs["items"][0]["id"].as_str().unwrap();
    b.admin.get(&format!("/reports/runs/{id}/file")).await.refused(404, "not_found");
    // A drawn report goes through the worker.
    let job =
        run(&a.admin, "usage_and_cost", &json!({"department_id": a.department, "format": "pdf", "from": "2026-12-01", "to": "2026-12-31"}))
            .await;
    assert_eq!(job["status"], "queued");
    let work = site.claim(&["report"]).await.unwrap();
    let r = &work.context["report"];
    assert_eq!(
        (work.context["format"].as_str(), r["scope"].as_str(), r["period"]["from"].as_str()),
        (Some("pdf"), Some("Alpha"), Some("2026-12-01"))
    );
    assert_eq!((&r["period"]["to"], &r["period"]["ends_before"]), (&json!("2026-12-31"), &json!("2026-12-31T16:00:00Z")));
    assert!(r["summary"].as_array().unwrap().iter().any(|f| f["type"] == "usd" && f["label"].as_str().unwrap().ends_with("(USD)")), "{r}");
    for s in r["sections"].as_array().unwrap() {
        for row in s["rows"].as_array().unwrap() {
            assert_eq!(row.as_object().unwrap().len(), s["columns"].as_array().unwrap().len());
        }
    }
    let blob = work.blob("export", b"%PDF").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    let run = a.admin.get("/reports/runs").await.ok()["items"][0].clone();
    assert_eq!((run["status"].as_str(), run["sha256"].as_str()), (Some("done"), Some(sha256(b"%PDF").as_str())));
    a.admin.get(&format!("/jobs/{}", job["id"].as_str().unwrap())).await.ok();
    assert!(site.count("SELECT count(*) FROM audit_log WHERE action = 'report.created' AND detail LIKE '%sha256%'").await > 0);
}

#[tokio::test]
async fn scheduled_reports_run_when_due() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let s = a
        .admin
        .post(
            "/reports/schedules",
            json!({"kind": "access_review", "params": {"department_id": a.department}, "cadence": "monthly", "format": "csv"}),
        )
        .await
        .ok();
    assert_eq!((s["scope_name"].as_str(), s["params"]["department_id"].as_str()), (Some("Alpha"), Some(a.department.as_str())));
    reports::run_due(&site.state).await.unwrap();
    assert_eq!(a.admin.get("/reports/runs").await.ok()["items"], json!([]));
    site.sql("UPDATE report_schedules SET next_run_at = date_trunc('month', now()) - interval '2 hours'").await;
    reports::run_due(&site.state).await.unwrap();
    reports::run_due(&site.state).await.unwrap();
    let runs = a.admin.get("/reports/runs").await.ok();
    assert_eq!((runs["items"].as_array().unwrap().len(), runs["items"][0]["schedule_id"].clone()), (1, s["id"].clone()));
    assert_eq!(site.count("SELECT count(*) FROM report_schedules WHERE next_run_at > now()").await, 1);
    assert!(a.admin.delete(&format!("/reports/schedules/{}", s["id"].as_str().unwrap())).await.status == 204);
}

#[tokio::test]
async fn alerts_open_once_and_close_by_themselves() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let b = site.office(&root, "Beta").await;
    site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings": {"daily_cost_cap_usd": 0.0001}})).await.ok();
    a.operator.upload(&a.workspace, "Two", "internal", b"RIFF").await.ok();
    site.sql("UPDATE jobs SET run_after = now() - interval '11 minutes', started_at = started_at - interval '11 minutes'").await;
    let evaluate = async || measures::alerts::evaluate(&site.state).await.unwrap();
    evaluate().await;
    evaluate().await;
    let list = async |p: &Person| p.get("/alerts").await.ok()["items"].as_array().unwrap().clone();
    let all = list(&root).await;
    let of = |all: &[Value], kind: &str| all.iter().filter(|x| x["kind"] == kind).cloned().collect::<Vec<_>>();
    assert_eq!(of(&all, "queue_stalled").len(), 1, "{all:?}");
    let cost = of(&all, "cost_100");
    assert_eq!((cost.len(), cost[0]["department_id"].as_str()), (1, Some(a.department.as_str())));
    assert_eq!(of(&list(&a.operator).await, "cost_100").len(), 1);
    assert_eq!((list(&a.viewer).await.len(), list(&b.admin).await.len()), (0, 0));
    let ack = format!("/alerts/{}/acknowledge", cost[0]["id"].as_str().unwrap());
    a.operator.post(&ack, json!({"note": "I am looking"})).await.refused(403, "forbidden");
    b.admin.post(&ack, json!({"note": "I am looking"})).await.refused(404, "not_found");
    assert_eq!(a.admin.post(&ack, json!({"note": "I am looking"})).await.ok()["acknowledged_by"]["id"], a.admin.id.as_str());
    site.sql("UPDATE jobs SET run_after = now() WHERE status = 'queued'").await;
    evaluate().await;
    assert!(of(&list(&root).await, "queue_stalled")[0]["resolved_at"].is_string());
}
#[tokio::test]
async fn health_metrics_and_background_work() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    site.recording(&a.operator, &a.workspace, "One", "internal").await;
    background::seal_chains(&site.state).await.unwrap();
    background::clean(&site.state).await.unwrap();
    let v = root.get("/system/health").await.ok();
    assert_eq!(
        (v["workers"][0]["id"].as_str(), v["google"]["ok"].clone(), v["chain"]["ok"].clone(), v["backup"]["ok"].clone()),
        (Some("w1"), json!(true), json!(true), json!(false))
    );
    let at = echoes_api::util::text(echoes_api::util::now());
    std::fs::write(site.dir.path().join("data/last_backup.json"), json!({"at": at, "ok": true, "bytes": 5}).to_string()).unwrap();
    assert_eq!(root.get("/system/health").await.ok()["backup"]["ok"], true);
    assert!(a.admin.get("/system/health").await.status >= 403);
    let http = reqwest::Client::new();
    let url = format!("{}/metrics", site.internal);
    assert_eq!(http.get(&url).send().await.unwrap().status(), 401);
    let text = http.get(&url).bearer_auth("metrics-token-for-tests").send().await.unwrap().text().await.unwrap();
    for part in ["echoes_http_request_seconds_count", "echoes_jobs", "echoes_model_calls", "echoes_storage", "echoes_worker"] {
        assert!(text.contains(part), "{part} is missing in\n{text}");
    }
    assert!(!text.contains(&a.operator.id) && !text.contains("One"));
    let public = site.browser();
    assert!(!public.get("//metrics").await.body.starts_with(b"#"));
    site.state.system_event("info", "test", "hello", json!({}), "A test event.");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let v = root.get("/system/events?limit=2").await.ok();
    assert_eq!(v["items"][0]["event"], "hello");
}

#[tokio::test]
async fn the_audit_log_pages_filters_and_exports() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let base = format!("department_id={}", a.department);
    let mut seen = vec![];
    let mut cursor = String::new();
    loop {
        let v = a.admin.get(&format!("/audit?{base}&limit=3&cursor={cursor}")).await.ok();
        seen.extend(v["items"].as_array().unwrap().iter().map(|e| e["seq"].as_i64().unwrap()));
        match v["next"].as_str() {
            Some(n) => cursor = n.to_owned(),
            None => break,
        }
    }
    let wanted: Vec<i64> = (1..=seen.len() as i64).rev().collect();
    assert_eq!(seen, wanted);
    a.admin.get("/audit").await.refused(400, "invalid_request");
    let by = a.admin.get(&format!("/audit?{base}&actor={}", a.operator.id)).await.ok();
    assert!(by["items"].as_array().unwrap().iter().all(|e| e["actor"]["id"] == a.operator.id.as_str()));
    let csv = a.admin.get(&format!("/audit/export?{base}&format=csv")).await;
    assert_eq!(csv.header("content-type"), "text/csv; charset=utf-8");
    assert_eq!(String::from_utf8_lossy(&csv.body).lines().count(), seen.len() + 1);
    let list: Value = a.admin.get(&format!("/audit/export?{base}&format=json&action=item.")).await.json();
    assert!(list.as_array().unwrap().iter().all(|e| e["action"].as_str().unwrap().starts_with("item.")));
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'audit.exported'").await, 2);
}

#[tokio::test]
async fn the_smaller_routes_work() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    // Glossary, used in the prompt of a translation.
    a.operator
        .post(
            "/glossary",
            json!({"department_id": a.department, "term": "invois", "language": "ms", "translations": {"en": "tax invoice"}, "note": ""}),
        )
        .await
        .ok();
    let g = a.viewer.get(&format!("/glossary?department_id={}", a.department)).await.ok();
    a.operator.post(&format!("{path}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    work.call(
        "generate",
        json!({"purpose": "translate", "input": {"target_language": "en", "segments": [{"id": "s1", "text": "bayar invois"}]}}),
    )
    .await;
    assert!(String::from_utf8_lossy(&site.google.all().last().unwrap().body).contains("tax invoice"));
    a.operator.delete(&format!("/glossary/{}", g["items"][0]["id"].as_str().unwrap())).await;
    // Speakers, waveform, media, split and merge.
    a.operator.put(&format!("{path}/speakers"), json!([{"label": "Speaker 1", "name": "Tuan Haji", "role": "officer"}])).await.ok();
    assert_eq!(a.viewer.get(&path).await.ok()["speakers"][0]["name"], "Tuan Haji");
    assert_eq!(a.viewer.get(&format!("{path}/waveform")).await.ok()["peaks"], json!([0.1, 0.9]));
    assert_eq!(a.viewer.get(&format!("{path}/media")).await.body.as_ref(), b"playback bytes");
    let list = a.viewer.get(&format!("{path}/segments")).await.ok();
    let id = list["items"][0]["id"].as_str().unwrap();
    let v = a.operator.post(&format!("/segments/{id}/split"), json!({"at_char": 10, "at_ms": 800, "expected_revision": 1})).await.ok();
    assert_eq!((v["items"][0]["text"].as_str(), v["items"][1]["text"].as_str()), (Some("bila anda"), Some("bayar invois")));
    let v = a.operator.post(&format!("/segments/{id}/merge-next"), json!({"expected_revision": 2})).await.ok();
    assert_eq!(v["text"], "bila anda bayar invois");
    assert_eq!(a.viewer.post("/search", json!({"q": "INVOIS"})).await.ok()["items"][0]["item_id"], item.as_str());
    // Summary with points that name their segments.
    let r = a.operator.post(&format!("{path}/renditions"), json!({"kind": "summary", "language": "en"})).await.ok();
    let work = site.claim(&["summary"]).await.unwrap();
    assert_eq!(work.result(json!({"points": [{"text": "About an invoice.", "segment_ids": [id]}, {"text": "No source.", "segment_ids": []}], "model_call_ids": [], "rejected": 0})).await.0, 204);
    assert_eq!(a.viewer.get(&format!("/renditions/{}", r["id"].as_str().unwrap())).await.ok()["points"].as_array().unwrap().len(), 1);
    // Reading again keeps the earlier transcript in the history.
    a.operator.post(&format!("{path}/reprocess"), json!({"options": {"diarize": true, "language_hints": ["ms", "en"]}})).await.ok();
    site.transcribed(&item).await;
    assert_eq!(site.count("SELECT count(DISTINCT generation) FROM segments").await, 2);
    // A web page: only from hosts the department allows.
    let page = axum::Router::new()
        .route("/old", axum::routing::get(|| async { axum::response::Redirect::temporary("/page") }))
        .route("/page", axum::routing::get(|| async { axum::response::Html("<title>Notice</title><p>Hello") }))
        .route("/away", axum::routing::get(|| async { axum::response::Redirect::temporary("http://localhost:1/") }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, page).await });
    let url = format!("{web}/old");
    let ask = json!({"workspace_id": a.workspace, "url": url, "classification": "public"});
    a.operator.post("/items/url", ask.clone()).await.refused(403, "host_not_allowed");
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings": {"url_import_hosts": ["127.0.0.1"]}})).await.ok();
    assert_eq!(a.operator.post("/items/url", ask).await.ok()["kind"], "web");
    let away = json!({"workspace_id": a.workspace, "url": format!("{web}/away"), "classification": "public"});
    a.operator.post("/items/url", away).await.refused(403, "host_not_allowed");
    let work = site.claim(&["ingest_web"]).await.unwrap();
    assert_eq!(
        (work.context["url"].as_str(), work.fetch(work.context["source_blob_id"].as_str().unwrap()).await.1.as_ref()),
        (Some(format!("{web}/page").as_str()), &b"<title>Notice</title><p>Hello"[..])
    );
    let text = json!({"title": "Notice", "segments": [{"text": "Hello", "locator": "p1", "words": [], "flags": []}], "warnings": []});
    assert_eq!(work.result(text).await.0, 204);
    assert!(a.viewer.get("/items").await.ok()["items"].as_array().unwrap().iter().any(|i| i["title"] == "Notice"));
    // Templates.
    let t = a.admin.post("/templates", json!({"department_id": a.department, "name": "Ours", "language": "ms", "style": "narrative", "header_fields": [{"key": "name", "label": "Nama", "required": true}], "opening": "", "closing": ""})).await.ok();
    a.admin.patch(&format!("/templates/{}", t["id"].as_str().unwrap()), json!({"name": "Ours 2"})).await.ok();
    // Settings that are read.
    for path in [
        "/settings/ai",
        "/settings/mail",
        "/settings/sign-in",
        "/settings/egress",
        "/users",
        "/service-accounts",
        "/oidc-rules",
        "/break-glass",
        "/reports/schedules",
    ] {
        root.get(path).await.ok();
    }
    root.patch("/settings/sign-in", json!({"require_totp_for_platform_admins": false})).await.ok();
    root.post("/settings/mail/test", json!({"to": "root@echoes.test"})).await.ok();
    let step = site.step_up(&root).await;
    let v = root.patch("/settings/mail", json!({"provider": "smtp", "from": "x@echoes.test", "smtp_host": "mail.example.com", "smtp_port": 587, "smtp_security": "starttls", "smtp_username": "u", "smtp_password": "very-secret-password", "step_up": step})).await.ok();
    assert_eq!(v["source"], "settings");
    assert!(!v.to_string().contains("very-secret-password"));
    assert_eq!(site.count("SELECT count(*) FROM settings s WHERE s::text LIKE '%very-secret%'").await, 0);
    let hosts = root.get("/settings/egress").await.ok().to_string();
    assert!(hosts.contains("mail.example.com") && hosts.contains("127.0.0.1"));
    root.patch("/me", json!({"locale": "ms"})).await.ok();
    assert_eq!(a.viewer.post("/auth/logout", json!({})).await.status, 204);
    a.viewer.get("/me").await.refused(401, "unauthenticated");
}
