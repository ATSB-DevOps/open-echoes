//! A new master key: everything opens as before, the old key opens nothing, and an interruption leaves the old one in force.

use crate::common::*;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use echoes_api::config::Config;
use echoes_api::state::AppState;
use serde_json::{Value, json};
use sqlx::Connection;
use std::time::Duration;

const WAITS: &str = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock' AND application_name = 'echoes-api'";

type Path = Box<dyn Fn(&str) -> String>;
struct Keys {
    old: String,
    new: String,
    path: Path,
}
fn keys(site: &Site) -> Keys {
    let old = site.vars["ECHOES_MASTER_KEY"].clone();
    let new = B64.encode([9u8; 32]);
    let dir = site.dir.path().to_owned();
    for (name, key) in [("old", &old), ("new", &new)] {
        std::fs::write(dir.join(name), format!("{key}\n")).unwrap();
    }
    Keys { old, new, path: Box::new(move |name| dir.join(name).to_str().unwrap().to_owned()) }
}
/// Echoes started with this key on the same data.
async fn started(site: &Site, key: &str) -> anyhow::Result<AppState> {
    let mut cfg = Config::load(&|name| if name == "ECHOES_MASTER_KEY" { Some(key.to_owned()) } else { site.vars.get(name).cloned() })?;
    cfg.test_allow_local_import = true;
    AppState::new(cfg).await
}
async fn why(site: &Site, key: &str) -> String {
    format!("{:#}", started(site, key).await.err().expect("this key must not fit"))
}
async fn serve(site: &mut Site, state: AppState) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    site.base = format!("http://{}", listener.local_addr().unwrap());
    let app = echoes_api::build_app(state.clone()).into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await });
    site.state = state;
}

#[tokio::test]
async fn the_master_key_can_be_changed_and_an_interruption_changes_nothing() {
    let mut site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    // Something under every use of the key: an app, one that is being set up, the AI key, mail settings and mail, a report of the platform.
    let secret = root.post("/me/mfa/totp/begin", json!({})).await.ok()["totp_secret"].as_str().unwrap().to_owned();
    let change = json!({"method": "totp", "code": totp(&secret, 0), "step_up": site.step_up(&root).await});
    assert_eq!(root.put("/me/mfa", change).await.status, 204);
    a.viewer.post("/me/mfa/totp/begin", json!({})).await.ok();
    root.post("/reports/usage_and_cost/run", json!({"format": "csv"})).await.ok();
    let run = root.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    let report = root.get(&format!("/reports/runs/{run}/file")).await;
    assert_eq!(report.status, 200);
    site.sql(&format!("UPDATE users SET totp_last_step = 0 WHERE id = '{}'", root.id)).await;
    let ai = site.state.master.platform.seal_str(echoes_api::crypto::place("settings", "sealed", "ai", None), "a-key-for-tests").unwrap();
    sqlx::query("INSERT INTO settings (key, value, sealed) VALUES ('ai', '{}', $1) ON CONFLICT (key) DO UPDATE SET sealed = $1")
        .bind(ai)
        .execute(&site.db)
        .await
        .unwrap();
    root.post("/users", json!({"email": "late@echoes.test", "display_name": "Late"})).await.ok();
    let late = site.text("SELECT id::text FROM users WHERE email = 'late@echoes.test'").await;
    root.post(&format!("/users/{late}/invite"), json!({})).await.ok();
    assert!(site.count("SELECT count(*) FROM mail_outbox WHERE sealed IS NOT NULL").await > 0);
    for (what, sql) in [
        ("blob of the platform", "SELECT count(*) FROM blobs WHERE department_id IS NULL"),
        ("app", "SELECT count(*) FROM users WHERE totp_sealed IS NOT NULL"),
        ("app being set up", "SELECT count(*) FROM users WHERE totp_pending_sealed IS NOT NULL"),
    ] {
        assert!(site.count(sql).await > 0, "no {what}");
    }
    // Every column that could hold something under the key is known to the command.
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT c.table_name || '.' || c.column_name FROM information_schema.columns c WHERE c.table_schema = 'public' AND c.data_type = 'bytea'
           AND c.column_name NOT LIKE '%hash%' AND NOT EXISTS (SELECT 1 FROM information_schema.columns d WHERE d.table_schema = 'public' AND d.table_name = c.table_name
             AND d.column_name = 'department_id' AND d.is_nullable = 'NO') ORDER BY 1",
    )
    .fetch_all(&site.db)
    .await
    .unwrap();
    let known = [
        "_sqlx_migrations.checksum",
        "auth_tickets.enrol_sealed",
        "blobs.name_sealed",
        "blobs.wrapped_key",
        "departments.mask_rules_sealed", // The wrapped department key opens this, so rotation keeps the ciphertext.
        "departments.wrapped_dek",
        "mail_outbox.sealed",
        "settings.sealed",
        "users.totp_pending_sealed",
        "users.totp_sealed",
    ];
    assert_eq!(columns, known);

    let k = keys(&site);
    let fingerprint = site.state.signing.fingerprint();
    let args = ["rotate-master-key", &(k.path)("old"), &(k.path)("new")].map(str::to_owned);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // The settings of the server are used, whatever key they hold.
    let rotate = async |site: &Site| site.program(&args, &[]).await;

    // Not beside a running server.
    let (ok, said) = rotate(&site).await;
    assert!(!ok && said.contains("Echoes is running"), "{said}");
    site.state.db.close().await;
    let held = echoes_api::master_key::running(&site.vars["DATABASE_URL"]).await.unwrap();
    let (ok, said) = rotate(&site).await;
    assert!(!ok && said.contains("Echoes is running"), "{said}");
    held.close().await.unwrap();

    // Killed in the middle: the departments are written again, and a row of the users is waited for.
    let before = site.text("SELECT encode(wrapped_dek, 'hex') FROM departments").await;
    let mut other = site.db.acquire().await.unwrap();
    let mut block = other.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM mail_outbox FOR UPDATE").execute(&mut *block).await.unwrap();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_echoes-api"))
        .args(&args)
        .env_clear()
        .envs(site.vars.iter().filter(|v| !v.1.is_empty()))
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut waits = false;
    for _ in 0..200 {
        waits = site.count(WAITS).await > 0;
        if waits {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(waits, "it has to be in the middle of its work");
    child.kill().await.unwrap();
    block.rollback().await.unwrap();
    drop(other);
    assert_eq!(site.text("SELECT encode(wrapped_dek, 'hex') FROM departments").await, before);
    assert!(why(&site, &k.new).await.contains("is not the key of this database"));
    let state = started(&site, &k.old).await.unwrap();
    state.db.close().await;
    for _ in 0..100 {
        if site.count("SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND application_name LIKE 'echoes-%'").await
            == 0
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // To the end.
    let (ok, said) = rotate(&site).await;
    assert!(ok && said.contains("the master key is changed") && said.contains(&fingerprint), "{said}");
    assert!(!said.contains(&k.old) && !said.contains(&k.new));
    let refused = why(&site, &k.old).await;
    assert!(refused.contains("It was changed at") && refused.contains(&echoes_api::crypto::MasterKey::new([9; 32]).id), "{refused}");
    // Again: it says which key fits and changes nothing.
    let before = site.text("SELECT encode(wrapped_dek, 'hex') FROM departments").await;
    let (ok, said) = rotate(&site).await;
    assert!(ok && said.contains("nothing to do"), "{said}");
    assert_eq!(site.text("SELECT encode(wrapped_dek, 'hex') FROM departments").await, before);
    std::fs::write((k.path)("old"), B64.encode([1u8; 32])).unwrap();
    std::fs::write((k.path)("new"), B64.encode([2u8; 32])).unwrap();
    let (ok, said) = rotate(&site).await;
    assert!(!ok && said.contains("neither of the two keys"), "{said}");

    let state = started(&site, &k.new).await.unwrap();
    assert_eq!(state.signing.fingerprint(), fingerprint);
    serve(&mut site, state).await;
    let mut c = site.browser();
    let v = c.post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.ok();
    c.sign_in(json!({"ticket": v["ticket"], "code": totp(&secret, 0)})).await;
    assert_eq!(c.get(&format!("/reports/runs/{run}/file")).await.body, report.body);
    assert_eq!(c.get("/settings/ai").await.ok()["last4"], "ests");
    let admin = site.sign_in(&a.admin.email, PASSWORD).await;
    assert_eq!(admin.get(&format!("/items/{item}")).await.ok()["title"], "One");
    assert_eq!(admin.get(&format!("/items/{item}/segments")).await.ok()["items"].as_array().unwrap().len(), 2);
    assert_eq!(admin.get(&format!("/items/{item}/original")).await.body.to_vec(), b"RIFFdata of a recording");
    assert!(site.last_mail("late@echoes.test")["TextBody"].as_str().is_some_and(|t| t.contains("/invite#")), "mail that waited is sent");
    // The log goes on under the same signing key, and says who did it and to which key.
    assert_eq!(c.get("/audit/verify?platform=true").await.ok()["valid"], true);
    let entry = site.text("SELECT actor || ' ' || detail FROM audit_log WHERE action = 'master_key.changed'").await;
    let (actor, detail) = entry.split_once(' ').unwrap();
    let detail: Value = serde_json::from_str(detail).unwrap();
    assert!(actor.starts_with("server:"), "{actor}");
    assert_eq!((&detail["signing_key"], &detail["items_checked"]), (&json!(fingerprint), &json!(1)));
}
