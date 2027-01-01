//! API keys, webhooks, the OpenAPI document, live events and the web build.

use crate::common::*;
use serde_json::{Value, json};
use std::time::Duration;

pub struct System {
    pub client: Client,
    pub account: String,
}
pub async fn system(site: &Site, root: &Person, office: &Office, role: &str, scopes: Value, more: Value) -> System {
    let v = root.post("/service-accounts", json!({"name": "Case system", "description": "test"})).await.ok();
    let account = v["id"].as_str().unwrap().to_owned();
    office
        .admin
        .post("/grants", json!({"user_id": account, "scope": "department", "scope_id": office.department, "role": role}))
        .await
        .ok();
    let mut body = json!({"name": "key", "expires_days": 30, "scopes": scopes, "step_up": site.step_up(&office.admin).await});
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    for (k, v) in more.as_object().unwrap() {
        body[k] = v.clone();
    }
    let v = office.admin.post(&format!("/service-accounts/{account}/keys"), body).await.ok();
    let key = v["key"].as_str().unwrap().to_owned();
    assert!(key.starts_with("ech_"));
    let hidden = site.count(&format!("SELECT count(*) FROM service_keys k WHERE k::text LIKE '%{}%'", &key[14..])).await;
    assert_eq!(hidden, 0, "only the hash is stored");
    let mut client = site.browser();
    client.bearer = Some(key);
    System { client, account }
}

#[tokio::test]
async fn keys_do_what_their_scopes_and_grants_allow_and_never_more() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let foreign = site.recording(&b.operator, &b.workspace, "Two", "internal").await;
    // An administrator of the department, but a key for reading items only.
    let s = system(&site, &root, &a, "admin", json!(["items:read"]), json!({})).await;
    a.admin
        .post(&format!("/service-accounts/{}/keys", s.account), json!({"name": "k", "expires_days": 1, "scopes": ["items:read"]}))
        .await
        .refused(403, "step_up_required");
    let c = &s.client;
    assert_eq!(c.post("/search", json!({"q":"invois"})).await.status, 403);
    c.get(&format!("/items/{item}")).await.ok();
    c.get(&format!("/items/{foreign}")).await.refused(404, "not_found");
    assert_eq!(c.get(&format!("/items/{item}/segments")).await.status, 403);
    assert_eq!(c.upload(&a.workspace, "x", "internal", b"RIFF").await.status, 403);
    assert_eq!(c.get(&format!("/audit?department_id={}", a.department)).await.status, 403);
    // Everything that needs a person, with every scope there is.
    let all = json!(["items:read", "items:write", "transcripts:read", "renditions:write", "exports:read", "reports:read", "audit:read"]);
    let full = system(&site, &root, &a, "admin", all, json!({})).await;
    let f = &full.client;
    let found = f.post("/search", json!({"q":"invois"})).await.ok();
    assert_eq!(found["items"].as_array().unwrap().len(), 1);
    assert_eq!(found["items"][0]["item_id"], item);
    f.get(&format!("/items/{item}/segments")).await.ok();
    for (method, path, body) in [
        ("POST", format!("/items/{item}/certify"), json!({"expected_transcript_version": 1})),
        ("POST", format!("/items/{item}/dispose"), json!({"reason": "long enough"})),
        ("PATCH", format!("/items/{item}"), json!({"legal_hold": true})),
        ("POST", "/users".into(), json!({"email": "x@echoes.test", "display_name": "X"})),
        ("POST", "/grants".into(), json!({"email": "x@echoes.test", "scope": "department", "scope_id": a.department, "role": "admin"})),
        ("PATCH", "/settings/ai".into(), json!({"enabled": false})),
        ("POST", "/break-glass".into(), json!({"department_id": a.department, "reason": "a reason that is long enough", "minutes": 5})),
        ("POST", format!("/service-accounts/{}/keys", full.account), json!({"name": "k", "expires_days": 1, "scopes": []})),
        ("POST", "/webhooks".into(), json!({"department_id": a.department, "url": "https://x.test", "events": ["export.ready"]})),
        ("POST", "/me/password".into(), json!({"current": "a", "new": "b"})),
    ] {
        let r = f.send(f.request(method, &path).json(&body)).await;
        assert_eq!(r.status, 403, "{method} {path}: {}", r.json());
    }
    // Every call is in the log with the key.
    let v = a.admin.get(&format!("/audit?department_id={}&actor={}", a.department, full.account)).await.ok();
    assert_eq!((v["items"][0]["actor_kind"].as_str(), v["items"][0]["actor"]["name"].as_str()), (Some("service"), Some("Case system")));
    assert!(
        site.count(&format!("SELECT count(*) FROM audit_log WHERE actor = 'service:{}' AND detail LIKE '%key_id%'", s.account)).await > 3
    );
    // Revoked, expired, blocked and from the wrong network.
    let accounts = root.get("/service-accounts").await.ok();
    let mine = accounts["items"].as_array().unwrap().iter().find(|x| x["id"] == s.account.as_str()).unwrap().clone();
    assert_eq!(root.delete(&format!("/service-accounts/{}/keys/{}", s.account, mine["keys"][0]["id"].as_str().unwrap())).await.status, 204);
    c.get(&format!("/items/{item}")).await.refused(401, "unauthenticated");
    root.patch(&format!("/service-accounts/{}", full.account), json!({"disabled": true})).await.ok();
    f.get(&format!("/items/{item}")).await.refused(401, "unauthenticated");
    root.patch(&format!("/service-accounts/{}", full.account), json!({"disabled": false})).await.ok();
    site.sql("UPDATE service_keys SET expires_at = now() - interval '1 second'").await;
    f.get(&format!("/items/{item}")).await.refused(401, "unauthenticated");
    let near = system(&site, &root, &a, "viewer", json!(["items:read"]), json!({"allowed_cidrs": ["192.0.2.0/24"]})).await;
    assert!(near.client.get("/items").await.status >= 401);
    let mut inside = near.client.clone();
    inside.ip = "192.0.2.7".into();
    inside.get("/items").await.ok();
}

#[tokio::test]
async fn a_repeated_request_with_the_same_key_makes_one_item() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let s = system(&site, &root, &a, "operator", json!(["items:write", "items:read", "exports:read"]), json!({})).await;
    let c = &s.client;
    let send = async |title: &str| {
        let form = reqwest::multipart::Form::new()
            .text("workspace_id", a.workspace.clone())
            .text("title", title.to_owned())
            .text("classification", "internal");
        let form = form.part("file", reqwest::multipart::Part::bytes(b"RIFF".to_vec()).file_name("a.wav"));
        c.send(c.request("POST", "/items").header("idempotency-key", "order-1").multipart(form)).await
    };
    let first = send("One").await.ok();
    assert_eq!(send("One").await.ok()["id"], first["id"]);
    send("Two").await.refused(409, "idempotency_conflict");
    assert_eq!(site.count("SELECT count(*) FROM items").await, 1);
}

#[tokio::test]
async fn webhooks_are_off_until_allowed_signed_and_without_content() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    // The stand-in for Postmark serves as the other system.
    let target = format!("{}/hook", site.mail.url);
    let ask = json!({"department_id": a.department, "url": target, "events": ["item.needs_review", "item.certified"]});
    a.admin.post("/webhooks", ask.clone()).await.refused(400, "webhook_not_allowed");
    root.patch("/settings/ai", json!({"webhooks_enabled": true, "webhook_hosts": ["hooks.example.com"]})).await.ok();
    a.admin.post("/webhooks", ask.clone()).await.refused(400, "webhook_not_allowed");
    root.patch("/settings/ai", json!({"webhook_hosts": [site.mail.url.trim_start_matches("http://")]})).await.ok();
    a.operator.post("/webhooks", ask.clone()).await.refused(403, "forbidden");
    let hook = a.admin.post("/webhooks", ask).await.ok();
    let secret = hook["secret"].as_str().unwrap().to_owned();
    assert!(a.admin.get(&format!("/webhooks?department_id={}", a.department)).await.ok()["items"][0].get("secret").is_none());
    let item = site.recording(&a.operator, &a.workspace, "Very secret title", "internal").await;
    site.mail.answer(500, json!({}));
    echoes_api::webhooks::send_due(&site.state).await.unwrap();
    let list = format!("/webhooks/{}/deliveries", hook["id"].as_str().unwrap());
    let v = a.admin.get(&list).await.ok();
    assert_eq!(v["total"], 1);
    let v = v["items"][0].clone();
    assert_eq!((v["ok"].clone(), v["status_code"].as_i64()), (json!(false), Some(500)));
    site.sql("UPDATE webhook_deliveries SET next_attempt_at = now()").await;
    echoes_api::webhooks::send_due(&site.state).await.unwrap();
    assert_eq!(a.admin.get(&list).await.ok()["items"][0]["ok"], true);
    let got = site.mail.all().into_iter().rfind(|s| s.path == "/hook").unwrap();
    let body = String::from_utf8(got.body.to_vec()).unwrap();
    let header = got.headers["x-echoes-signature"].to_str().unwrap();
    let (t, v1) = header.trim_start_matches("t=").split_once(",v1=").unwrap();
    assert_eq!(echoes_api::crypto::hmac_sha256_hex(secret.as_bytes(), format!("{t}.{body}").as_bytes()), v1);
    let sent: Value = serde_json::from_str(&body).unwrap();
    assert!(body.contains(&item) && !body.contains("secret title"), "{sent}");
    assert!(site.count("SELECT count(*) FROM audit_log WHERE action LIKE 'webhook.%'").await >= 2);
    a.admin.post(&format!("/webhooks/{}/test", hook["id"].as_str().unwrap()), json!({})).await.ok();
    assert!(a.admin.delete(&format!("/webhooks/{}", hook["id"].as_str().unwrap())).await.status < 300);
}

#[tokio::test]
async fn the_openapi_document_covers_every_route_of_the_contract() {
    let site = Site::new().await;
    let c = site.browser();
    let v = c.get("/openapi.json").await.ok();
    assert_eq!(v["openapi"], "3.1.0");
    let has = |method: &str, path: &str| v["paths"][format!("/api/v1{path}")][method].is_object();
    // Routes can only be added together with their documentation (api.rs), so this list guards the
    // other direction: what the contract promises exists.
    for line in include_str!("routes.txt").lines().filter(|l| !l.trim().is_empty()) {
        let (methods, path) = line.split_once(' ').unwrap();
        for m in methods.split('/') {
            assert!(has(&m.to_lowercase(), path.trim()), "{m} {path} is not built");
        }
    }
    let plain = |path: &str| path.split('/').map(|p| if p.starts_with('{') { "{}" } else { p }).collect::<Vec<_>>().join("/");
    let listed: std::collections::BTreeSet<String> = include_str!("routes.txt")
        .lines()
        .filter_map(|l| l.split_once(' '))
        .flat_map(|(methods, path)| methods.split('/').map(move |m| format!("{m} {}", plain(path.trim()))))
        .collect();
    let built = v["paths"].as_object().unwrap().iter().flat_map(|(path, ops)| {
        let path = plain(path.trim_start_matches("/api/v1"));
        ops.as_object().unwrap().keys().map(move |m| format!("{} {path}", m.to_uppercase()))
    });
    let missing: Vec<String> = built.filter(|r| !listed.contains(r)).collect();
    assert!(missing.is_empty(), "not in routes.txt: {missing:?}");
    // Every operation is documented and answers a stranger with 401.
    for (path, ops) in v["paths"].as_object().unwrap() {
        for (method, op) in ops.as_object().unwrap() {
            assert!(op["summary"].as_str().is_some_and(|s| !s.is_empty()), "{method} {path}");
            // Signing out always succeeds.
            if op["security"] == json!([]) || path.ends_with("/auth/logout") {
                continue;
            }
            let mut real = path.trim_start_matches("/api/v1").to_owned();
            for name in ["id", "item_id", "segment_id", "job_id", "key_id", "warning_id"] {
                real = real.replace(&format!("{{{name}}}"), "00000000-0000-0000-0000-000000000001");
            }
            let real = real.replace("{kind}", "usage_and_cost").replace("{n}", "0");
            let r = c.send(c.request(&method.to_uppercase(), &real).json(&json!({}))).await;
            assert_eq!(r.status, 401, "{method} {path}: {}", r.json());
        }
    }
}

#[tokio::test]
async fn live_events_reach_only_those_who_may_see() {
    use futures_util::StreamExt;
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let open = async |p: &Person, last: Option<&str>| {
        let mut r = p.request("GET", "/events");
        if let Some(id) = last {
            r = r.header("last-event-id", id);
        }
        let r = r.send().await.unwrap();
        assert_eq!(r.headers()["content-type"], "text/event-stream");
        r.bytes_stream()
    };
    let read = async |stream: &mut (dyn futures_util::Stream<Item = reqwest::Result<bytes::Bytes>> + Unpin + Send)| {
        let mut text = String::new();
        while let Ok(Some(Ok(b))) = tokio::time::timeout(Duration::from_millis(1500), stream.next()).await {
            text.push_str(&String::from_utf8_lossy(&b));
        }
        text
    };
    let (mut mine, mut theirs) = (open(&a.viewer, None).await, open(&b.viewer, None).await);
    let item = site.recording(&a.operator, &a.workspace, "Hidden title", "internal").await;
    let text = read(&mut mine).await;
    assert!(text.contains("event: item") && text.contains("event: job") && text.contains(&item) && text.contains("id:"), "{text}");
    assert!(!text.contains("Hidden title"));
    // A change made by a person says who made it.
    a.operator.patch(&format!("/items/{item}"), json!({"title": "Another hidden title"})).await.ok();
    a.operator.put(&format!("/items/{item}/speakers"), json!([{"label": "Speaker 1", "name": "Ali", "role": "witness"}])).await.ok();
    let text = read(&mut mine).await;
    assert_eq!(text.matches(&format!("\"by\":\"{}\"", a.operator.id)).count(), 2, "{text}");
    let other = read(&mut theirs).await;
    assert!(!other.contains(&item) && !other.contains("event: item"), "{other}");
    // A report's job is news for whoever asked for it and for administrators, as in the list of reports.
    let mut admins = open(&a.admin, None).await;
    let report = json!({"department_id": a.department, "format": "csv"});
    let job = a.operator.post("/reports/evidence_status/run", report).await.ok()["id"].as_str().unwrap().to_owned();
    assert!(read(&mut admins).await.contains(&job));
    assert!(!read(&mut mine).await.contains(&job));
    let mut again = open(&a.viewer, Some("5")).await;
    assert!(read(&mut again).await.contains("event: reset"));
}

#[tokio::test]
async fn the_web_build_is_served_with_strict_headers() {
    let site = Site::new().await;
    let c = site.browser();
    for path in ["//", "//items/123", "//index.html"] {
        let r = c.get(path).await;
        assert_eq!((r.status, r.header("cache-control")), (200, "no-cache"), "{path}");
        assert!(
            r.header("content-security-policy").contains("default-src 'none'")
                && r.header("content-security-policy").contains("frame-ancestors 'none'")
        );
        assert_eq!((r.header("x-content-type-options"), r.header("referrer-policy")), ("nosniff", "no-referrer"));
        assert!(r.header("x-robots-tag").contains("noindex"));
    }
    assert!(c.get("//assets/app-1.js").await.header("cache-control").contains("immutable"));
    assert_eq!(c.get("//assets/missing.js").await.status, 404);
    assert!(c.get("//robots.txt").await.body.starts_with(b"User-agent: *\nDisallow: /"));
    assert_eq!(c.get("//healthz").await.body.as_ref(), b"ok");
    assert_eq!(c.get("//readyz").await.status, 200);
    // Never a file outside the build.
    for path in ["//..%2f..%2fdata/blobs", "//%2e%2e/data", "//.env"] {
        assert!(!c.get(path).await.body.windows(6).any(|w| w == b"ECHOES"));
    }
    let r = c.get("/status").await;
    assert_eq!((r.header("cache-control"), r.header("x-frame-options")), ("private, no-store", "DENY"));
    assert_eq!(c.get("/nothing").await.status, 404);
}
