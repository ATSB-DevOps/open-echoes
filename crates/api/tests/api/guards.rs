//! What a stranger, or one member, can do to everybody else.

use crate::common::*;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn a_stranger_cannot_shut_anybody_out() {
    let site = Site::new().await;
    let root = site.setup().await;
    let wrong = json!({"email": root.email, "password": "wrong wrong wrong"});
    let stranger = site.browser();
    let mut held = false;
    for _ in 0..10 {
        held |= stranger.post("/auth/login", wrong.clone()).await.status == 429;
    }
    assert!(held, "this visitor has to wait");
    stranger.post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.refused(429, "locked_out");
    // The same from many places at once.
    futures_util::future::join_all((0..15).map(|_| {
        let (c, body) = (site.browser(), wrong.clone());
        async move { c.post("/auth/login", body).await.refused(401, "sign_in_failed") }
    }))
    .await;
    let started = std::time::Instant::now();
    site.sign_in(&root.email, PASSWORD).await;
    assert!(started.elapsed() >= Duration::from_secs(3), "the account is slower, not closed");
    // Wrong codes in one session are nobody else's trouble.
    let other = site.sign_in(&root.email, PASSWORD).await;
    site.sql("DELETE FROM mail_outbox").await;
    let secret = other.post("/me/mfa/totp/begin", json!({})).await.ok()["totp_secret"].as_str().unwrap().to_owned();
    let mut held = false;
    for _ in 0..3 {
        let v = other.post("/auth/step-up", json!({})).await.ok();
        for _ in 0..4 {
            let proof = json!({"ticket": v["ticket"], "code": "000000"});
            let r = other.put("/me/mfa", json!({"method": "totp", "code": totp(&secret, 0), "step_up": proof})).await;
            held |= r.status == 429;
        }
        site.sql("DELETE FROM mail_outbox").await;
    }
    assert!(held);
    let d = root.post("/departments", json!({"name": "Alpha"})).await.ok();
    let step = site.step_up(&root).await;
    let glass = json!({"department_id": d["id"], "reason": "a reason that is long enough", "minutes": 5, "step_up": step});
    root.post("/break-glass", glass).await.ok();
}

#[tokio::test]
async fn made_up_accounts_leave_nothing_behind() {
    let site = Site::new().await;
    site.setup().await;
    let before = site.count("SELECT count(*) FROM audit_log").await;
    for n in 0..6 {
        let body = json!({"email": format!("nobody{n}@echoes.test"), "password": "wrong wrong wrong"});
        site.browser().post("/auth/login", body).await.refused(401, "sign_in_failed");
    }
    assert_eq!(site.count("SELECT count(*) FROM audit_log").await, before);
    let long = format!("{}@echoes.test", "x".repeat(5000));
    let c = site.browser();
    c.post("/auth/login", json!({"email": long, "password": "x"})).await.refused(400, "invalid_request");
    c.post("/auth/reset/request", json!({"email": long})).await.refused(400, "invalid_request");
    let huge = "x".repeat(100_000);
    assert_eq!(c.post("/auth/reset/request", json!({"email": huge})).await.status, 413);
}

#[tokio::test]
async fn a_network_with_many_addresses_is_one_visitor() {
    let site = Site::new().await;
    let from = async |ip: String| {
        let mut c = site.browser();
        c.ip = ip;
        c.post("/auth/reset/request", json!({"email": "x@echoes.test"})).await.status
    };
    for n in 0..10 {
        assert_eq!(from(format!("2404:6800:1:1:{n}::1")).await, 202);
    }
    assert_eq!(from("2404:6800:1:1:ffff::1".into()).await, 429);
    assert_eq!(from("2404:6800:1:2::1".into()).await, 202);
}

/// Sends the start of a request, leaves the rest out, and returns the status line that comes back anyway.
async fn unfinished(who: &Person, start: &str, more: &[u8]) -> String {
    let url = reqwest::Url::parse(&who.base).unwrap();
    let mut s = tokio::net::TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).await.unwrap();
    let head = format!("{start}\r\nHost: echoes.test\r\nX-Echoes: 1\r\nCookie: {}\r\n\r\n", who.cookie.as_ref().unwrap());
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(more).await.unwrap();
    let mut answer = vec![0; 200];
    match tokio::time::timeout(Duration::from_secs(5), s.read(&mut answer)).await {
        Ok(n) => String::from_utf8_lossy(&answer[..n.unwrap()]).lines().next().unwrap_or("").to_owned(),
        Err(_) => "it waits for the rest".into(),
    }
}

#[tokio::test]
async fn a_body_is_read_only_when_it_is_wanted() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    // A part of an upload that is someone else's, and one of the wrong size.
    let id = a
        .operator
        .post("/uploads", json!({"workspace_id": a.workspace, "filename": "a.wav", "size": 100, "classification": "internal"}))
        .await
        .ok()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let part = |n: usize| format!("PUT /api/v1/uploads/{id}/parts/0 HTTP/1.1\r\nX-Part-Sha256: {}\r\nContent-Length: {n}", "0".repeat(64));
    assert_eq!(unfinished(&a.admin, &part(100), b"").await, "HTTP/1.1 404 Not Found");
    assert_eq!(unfinished(&a.operator, &part(16_000_000), b"").await, "HTTP/1.1 400 Bad Request");
    // A form whose first field never ends, and a file for a workspace that is not theirs.
    let form = "POST /api/v1/items HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=b\r\nContent-Length: 90000000";
    let mut long = b"--b\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\n".to_vec();
    long.resize(200_000, b'x');
    assert_eq!(unfinished(&a.operator, form, &long).await, "HTTP/1.1 400 Bad Request");
    let mut endless = b"--b\r\nContent-Disposition: form-data; name=\"".to_vec();
    endless.resize(3_000_000, b'x');
    assert_eq!(unfinished(&a.operator, form, &endless).await, "HTTP/1.1 400 Bad Request");
    let field = |k: &str, v: &str| format!("--b\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n");
    let b = site.office(&root, "Beta").await;
    let foreign = format!(
        "{}{}--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\n\r\nRIFF",
        field("workspace_id", &b.workspace),
        field("classification", "internal")
    );
    assert_eq!(unfinished(&a.operator, form, foreign.as_bytes()).await, "HTTP/1.1 404 Not Found");
}

#[tokio::test]
async fn unfinished_uploads_are_few() {
    let site = Site::with(&[("ECHOES_MAX_UPLOAD_MB", "1")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let start = json!({"workspace_id": a.workspace, "filename": "a.wav", "size": 1_000_000, "classification": "internal"});
    let first = a.operator.post("/uploads", start.clone()).await.ok()["id"].as_str().unwrap().to_owned();
    for _ in 1..5 {
        a.operator.post("/uploads", start.clone()).await.ok();
    }
    a.operator.post("/uploads", start.clone()).await.refused(409, "too_many_uploads");
    assert_eq!(a.operator.delete(&format!("/uploads/{first}")).await.status, 204);
    a.operator.post("/uploads", start.clone()).await.ok();
    // The department as a whole may leave ten of the largest size open.
    for _ in 0..5 {
        a.admin.post("/uploads", start.clone()).await.ok();
    }
    let more = site.admin_of(&root, &a, "more").await;
    more.post("/uploads", start).await.refused(409, "too_many_uploads");
}

/// Lasting traffic from inside is tested in forwarded.rs, where the clock can be moved.
#[tokio::test]
async fn a_visitor_cannot_raise_the_notice_about_a_proxy() {
    // A visitor who comes in directly, without a proxy that Echoes trusts.
    let site = Site::with(&[("ECHOES_TRUSTED_PROXIES", "192.0.2.1/32")]).await;
    let root = site.setup().await;
    assert_eq!(root.get("/system/health").await.ok()["untrusted_proxy"], Value::Null);
    // Behind our own proxy, which names the address that connected to it.
    let site = Site::new().await;
    let root = site.setup().await;
    for peer in ["203.106.1.1", "198.41.128.5", "10.0.0.9", "fd00::9", "not an address", ""] {
        for said in ["", " ", ",", "203.106.1.1", "10.0.0.1, 8.8.8.8", "999.1.1.1", "'; DROP TABLE users"] {
            let mut c = root.client.clone();
            c.ip = peer.into();
            let r = c.request("GET", "/me").header("x-echoes-forwarded", said).header("cf-connecting-ip", said);
            c.send(r).await.ok();
        }
    }
    assert_eq!(root.get("/system/health").await.ok()["untrusted_proxy"], Value::Null);
    assert_eq!(site.count("SELECT count(*) FROM system_events WHERE event = 'untrusted_proxy'").await, 0);
}

#[tokio::test]
async fn the_owners_login_is_needed_only_to_migrate() {
    let site = Site::new().await;
    let all: Vec<&str> = site.vars.keys().map(String::as_str).filter(|k| *k != "DATABASE_OWNER_URL").collect();
    let (ok, text) = site.program(&["migrate"], &all).await;
    assert!(ok, "{text}");
    let (ok, text) = site.program(&["verify-audit"], &["DATABASE_OWNER_URL"]).await;
    assert!(ok, "{text}");
    // As after installing a newer version without migrating.
    site.sql("DELETE FROM _sqlx_migrations WHERE version = (SELECT max(version) FROM _sqlx_migrations)").await;
    let (ok, text) = site.program(&["verify-audit"], &["DATABASE_OWNER_URL"]).await;
    assert!(!ok && text.contains("echoes-api migrate"), "{text}");
}

#[tokio::test]
async fn checking_a_file_keeps_nothing_in_memory() {
    let site = Site::new().await;
    let root = site.setup().await;
    let head = |kind: &str| format!("POST /api/v1/verify-file HTTP/1.1\r\nContent-Type: {kind}\r\nContent-Length: 900000000");
    let mut endless = b"--b\r\nContent-Disposition: form-data; name=\"".to_vec();
    endless.resize(3_000_000, b'x');
    assert_eq!(unfinished(&root, &head("multipart/form-data; boundary=b"), &endless).await, "HTTP/1.1 400 Bad Request");
    assert_eq!(unfinished(&root, &head("application/json"), &vec![b' '; 100_000]).await, "HTTP/1.1 413 Payload Too Large");
}

#[tokio::test]
async fn reports_about_access_follow_the_access_of_the_reader() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    // Who has access is shown to those who may read the list of grants.
    let path = "/reports/access_review/run";
    let body = json!({"department_id": a.department, "format": "csv"});
    a.viewer.post(path, body.clone()).await.refused(403, "forbidden");
    a.viewer.post(path, json!({"workspace_id": a.workspace, "format": "csv"})).await.refused(403, "forbidden");
    let schedule = json!({"kind": "access_review", "params": {"department_id": a.department}, "cadence": "weekly", "format": "csv"});
    a.viewer.post("/reports/schedules", schedule).await.refused(403, "forbidden");
    a.operator.post(path, body).await.ok();
}

#[tokio::test]
async fn a_department_report_stays_behind_when_its_maker_leaves() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.operator.post("/reports/evidence_status/run", json!({"department_id": a.department, "format": "csv"})).await.ok();
    let run = a.operator.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    let file = format!("/reports/runs/{run}/file");
    assert_eq!(a.operator.get(&file).await.status, 200);
    let grants = a.admin.get(&format!("/grants?scope=department&id={}", a.department)).await.ok();
    let grant = grants["items"].as_array().unwrap().iter().find(|g| g["user"]["id"] == a.operator.id.as_str()).unwrap().clone();
    a.admin.delete(&format!("/grants/{}", grant["id"].as_str().unwrap())).await;
    a.admin
        .post("/grants", json!({"user_id": a.operator.id, "scope": "workspace", "scope_id": a.workspace, "role": "operator"}))
        .await
        .ok();
    a.operator.get(&file).await.refused(404, "not_found");
    assert_eq!(a.operator.get("/reports/runs").await.ok()["items"], json!([]));
    assert_eq!(a.admin.get(&file).await.status, 200);
}

// The tests below use functions that came with the fixes.

#[tokio::test]
async fn counted_failures_reach_the_log_and_the_dashboard() {
    let site = Site::new().await;
    let root = site.setup().await;
    for n in 0..3 {
        let body = json!({"email": format!("nobody{n}@echoes.test"), "password": "wrong wrong wrong"});
        site.browser().post("/auth/login", body).await.refused(401, "sign_in_failed");
    }
    site.browser().post("/auth/login", json!({"email": root.email, "password": "wrong wrong wrong"})).await.refused(401, "sign_in_failed");
    echoes_api::auth::write_counts(&site.state).await.unwrap();
    echoes_api::auth::write_counts(&site.state).await.unwrap();
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'sign_in.failures_counted'").await, 1);
    assert_eq!(root.get("/dashboards/platform").await.ok()["failed_sign_ins"], 4);
}

#[tokio::test]
async fn a_full_server_takes_no_new_files() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    const GB: u64 = 1 << 30;
    let start = json!({"workspace_id": a.workspace, "filename": "a.wav", "size": 1000, "classification": "internal"});
    for space in [(GB, 10 * GB), (4 * GB, 100 * GB)] {
        *site.state.cfg.test_disk_space.lock().unwrap() = Some(space);
        a.operator.post("/uploads", start.clone()).await.refused(507, "storage_full");
        a.operator.upload(&a.workspace, "x", "internal", b"RIFF").await.refused(507, "storage_full");
    }
    *site.state.cfg.test_disk_space.lock().unwrap() = Some((6 * GB, 100 * GB));
    a.operator.post("/uploads", start).await.ok();
    a.operator.upload(&a.workspace, "x", "internal", b"RIFF").await.ok();
}
