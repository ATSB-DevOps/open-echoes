//! Where Echoes connects to on somebody's word, and how much one person can hold open. See CONTRACT section 23.

use crate::common::*;
use serde_json::json;

#[tokio::test]
async fn webhook_hosts_are_full_names_with_a_port() {
    let site = Site::with(&[("TEST_STRICT", "1")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let set = async |host: &str| root.patch("/settings/ai", json!({"webhooks_enabled": true, "webhook_hosts": [host]})).await;
    for host in [
        "localhost",
        "postgres",
        "postgres:5432",
        "10.0.0.1",
        "127.1",
        "2130706433",
        "0x7f.0x1",
        "[::1]",
        "::1",
        "a..example.com",
        ".example.com",
        "example.com.",
        "http://hooks.example.com",
        "https://hooks.example.com",
        "hooks.example.com/x",
        "hooks.example.com:0",
        "hooks.example.com:99999",
        "hooks.example.com:+443",
        "user@example.com",
    ] {
        set(host).await.refused(400, "invalid_request");
    }
    let add =
        async |url: &str| a.admin.post("/webhooks", json!({"department_id": a.department, "url": url, "events": ["item.certified"]})).await;
    set("Hooks.example.com:8443").await.ok();
    add("https://hooks.example.com:8443/in").await.ok();
    for url in ["https://hooks.example.com/in", "https://hooks.example.com:5432/in", "http://hooks.example.com:8443/in"] {
        add(url).await.refused(400, "webhook_not_allowed");
    }
    set("hooks.example.com").await.ok();
    add("https://hooks.example.com/in").await.ok();
    add("https://hooks.example.com:443/in").await.ok();
    add("https://hooks.example.com:8443/in").await.refused(400, "webhook_not_allowed");
}

#[tokio::test]
async fn a_mail_server_is_no_way_into_this_machine() {
    let site = Site::with(&[("TEST_STRICT", "1")]).await;
    let root = site.setup().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let set = async |host: &str, port: u16| {
        // The port is looked at before the code.
        let step = if echoes_api::mail::PORTS.contains(&port) { site.step_up(&root).await } else { json!(null) };
        site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
        let body = json!({"provider": "smtp", "from": "a@example.com", "smtp_host": host, "smtp_port": port, "smtp_security": "tls", "step_up": step});
        root.patch("/settings/mail", body).await
    };
    set("127.0.0.1", port).await.refused(400, "invalid_request");
    set("127.0.0.1", 5432).await.refused(400, "invalid_request");
    set("127.0.0.1", 587).await.refused(400, "address_not_allowed");
    set("localhost", 25).await.refused(400, "address_not_allowed");
    set("169.254.169.254", 465).await.refused(400, "address_not_allowed");
    // A server inside the organisation is allowed, and settings that got in before the rule do not reach further either.
    set("10.255.0.9", 2525).await.ok();
    site.sql(&format!("UPDATE settings SET value = value || '{{\"host\": \"127.0.0.1\", \"port\": {port}}}' WHERE key = 'mail'")).await;
    let r = root.post("/settings/mail/test", json!({"to": "x@example.com"})).await.ok();
    assert!(r["ok"] == false && r["message"].as_str().unwrap().contains("2525"), "{r}");
    site.sql("UPDATE settings SET value = value || '{\"port\": 25}' WHERE key = 'mail'").await;
    let r = root.post("/settings/mail/test", json!({"to": "x@example.com"})).await.ok();
    assert!(r["ok"] == false && r["message"].as_str().unwrap().contains("belongs to this server"), "{r}");
    assert!(tokio::time::timeout(std::time::Duration::from_millis(200), listener.accept()).await.is_err(), "nothing was knocked on");
}

#[tokio::test]
async fn a_person_has_five_event_streams() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let mut open = vec![];
    for _ in 0..5 {
        let r = a.viewer.request("GET", "/events").send().await.unwrap();
        assert_eq!(r.status(), 200);
        open.push(r);
    }
    let again = a.viewer.request("GET", "/events").send().await.unwrap();
    assert_eq!(again.status(), 429);
    assert!(again.text().await.unwrap().contains("too_many_streams"));
    // Somebody else is not affected, and a closed window gives its place back.
    assert_eq!(a.operator.request("GET", "/events").send().await.unwrap().status(), 200);
    open.pop();
    let mut status = 429;
    for _ in 0..40 {
        // The server notices when it next writes.
        a.admin.post("/workspaces", json!({"department_id": a.department, "name": "x", "kind": "case"})).await.ok();
        status = a.viewer.request("GET", "/events").send().await.unwrap().status().as_u16();
        if status == 200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(status, 200);
}
