//! What may be used once is used once: codes, links and confirmations, also late, by somebody else, and by several
//! requests at the same moment. And what an exchanged ciphertext, a redirect or a new password must not open.

use crate::common::*;
use futures_util::future::join_all;
use serde_json::{Value, json};
use sqlx::Connection;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const NEW: &str = "another long password";

fn done(answers: &[Reply]) -> usize {
    answers.iter().filter(|r| r.status < 300).count()
}
async fn proof(site: &Site, who: &Person) -> Value {
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    site.sql("DELETE FROM mail_outbox WHERE status <> 'pending'").await;
    site.step_up(who).await
}

#[tokio::test]
async fn a_code_opens_one_session_however_many_ask_at_once() {
    let site = Site::new().await;
    let root = site.setup().await;
    let sessions = "SELECT count(*) FROM sessions";
    let before = site.count(sessions).await;
    let v = site.browser().post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.ok();
    let body = json!({"ticket": v["ticket"], "code": site.code_for(&root.email).await});
    let browsers: Vec<Client> = (0..8).map(|_| site.browser()).collect();
    // The ticket is held until all of them wait for it, so that they really come at once.
    let mut other = site.db.acquire().await.unwrap();
    let mut block = other.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM auth_tickets FOR UPDATE").execute(&mut *block).await.unwrap();
    let all = join_all(browsers.iter().map(|c| c.post("/auth/code", body.clone())));
    let waiting = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'";
    let release = async {
        for _ in 0..100 {
            if site.count(waiting).await == 8 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        block.commit().await.unwrap();
    };
    let (answers, ()) = tokio::join!(all, release);
    assert_eq!((done(&answers), site.count(sessions).await), (1, before + 1));
}

#[tokio::test]
async fn an_invitation_works_once_and_not_too_late() {
    let site = Site::new().await;
    let root = site.setup().await;
    let invited = async |name: &str| {
        let email = format!("{name}@echoes.test");
        let id = root.post("/users", json!({"email": email, "display_name": name})).await.ok()["id"].as_str().unwrap().to_owned();
        let link = root.post(&format!("/users/{id}/invite"), json!({})).await.ok();
        site.invited(&link, &email).await
    };
    let accept =
        |c: Client, token: String| async move { c.post("/auth/invite/accept", json!({"token": token, "password": PASSWORD})).await };
    let token = invited("many").await;
    let answers = join_all((0..8).map(|_| accept(site.browser(), token.clone()))).await;
    assert_eq!(done(&answers), 1);
    accept(site.browser(), token).await.refused(400, "link_invalid");
    let token = invited("late").await;
    site.sql("UPDATE user_links SET expires_at = now() - interval '1 second'").await;
    accept(site.browser(), token.clone()).await.refused(400, "link_invalid");
    // The link for one purpose is none for another.
    site.sql("UPDATE user_links SET expires_at = now() + interval '1 hour'").await;
    site.browser().post("/auth/reset/complete", json!({"token": token, "password": PASSWORD})).await.refused(400, "link_invalid");
    // A second one replaces the first.
    let id = site.text("SELECT id::text FROM users WHERE email = 'late@echoes.test'").await;
    root.post(&format!("/users/{id}/invite"), json!({})).await.ok();
    accept(site.browser(), token).await.refused(400, "link_invalid");
}

#[tokio::test]
async fn a_reset_link_works_once_and_not_too_late() {
    let site = Site::new().await;
    let root = site.setup().await;
    let kai = site.person(&root, "kai").await;
    let link = async || {
        let r = root.post(&format!("/users/{}/reset-password", kai.id), json!({})).await.ok();
        r["reset_url"].as_str().unwrap().split_once("/reset#").unwrap().1.to_owned()
    };
    let complete = |c: Client, token: String| async move { c.post("/auth/reset/complete", json!({"token": token, "password": NEW})).await };
    let token = link().await;
    site.sql("UPDATE user_links SET expires_at = now() - interval '1 second' WHERE used_at IS NULL").await;
    complete(site.browser(), token).await.refused(400, "link_invalid");
    let token = link().await;
    site.browser().post("/auth/invite/accept", json!({"token": token, "password": NEW})).await.refused(400, "link_invalid");
    let answers = join_all((0..8).map(|_| complete(site.browser(), token.clone()))).await;
    assert_eq!(done(&answers), 1);
    complete(site.browser(), token).await.refused(400, "link_invalid");
}

#[tokio::test]
async fn a_confirmation_belongs_to_one_person_one_session_and_one_act() {
    let site = Site::new().await;
    let root = site.setup().await;
    let d = root.post("/departments", json!({"name": "Alpha"})).await.ok()["id"].clone();
    let other = site.person(&root, "other").await;
    root.post("/grants", json!({"user_id": other.id, "scope": "platform", "role": "admin"})).await.ok();
    let open = |c: Client, step: Value| {
        let body = json!({"department_id": d, "reason": "The officer on duty cannot be reached", "minutes": 5, "step_up": step});
        async move { c.post("/break-glass", body).await }
    };
    let opened = "SELECT count(*) FROM break_glass";
    let step = proof(&site, &root).await;
    // Another person, another session of the same person, and as a sign-in.
    assert!(open(other.client.clone(), step.clone()).await.status >= 400);
    let elsewhere = site.sign_in(&root.email, PASSWORD).await;
    assert!(open(elsewhere.client.clone(), step.clone()).await.status >= 400);
    assert!(site.browser().post("/auth/code", step.clone()).await.status >= 400);
    assert_eq!(site.count(opened).await, 0);
    // Several at once, and again.
    let answers = join_all((0..8).map(|_| open(root.client.clone(), step.clone()))).await;
    assert_eq!((done(&answers), site.count(opened).await), (1, 1));
    assert!(open(root.client.clone(), step).await.status >= 400);
    // Too late.
    let step = proof(&site, &root).await;
    site.sql("UPDATE auth_tickets SET expires_at = now() - interval '1 second'").await;
    open(root.client.clone(), step).await.refused(410, "ticket_expired");
    // The ticket of a sign-in confirms nothing.
    let v = site.browser().post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.ok();
    let code = site.code_for(&root.email).await;
    assert!(open(root.client.clone(), json!({"ticket": v["ticket"], "code": code})).await.status >= 400);
    assert_eq!(site.count(opened).await, 1);
}

#[tokio::test]
async fn sessions_end_on_every_device() {
    let site = Site::new().await;
    let root = site.setup().await;
    let mina = site.person(&root, "mina").await;
    let elsewhere = site.sign_in(&mina.email, PASSWORD).await;
    // A new password ends the others, at once.
    assert!(mina.post("/me/password", json!({"current": PASSWORD, "new": NEW})).await.status < 300);
    elsewhere.get("/me").await.refused(401, "unauthenticated");
    let again = site.sign_in(&mina.email, NEW).await;
    // One that the person ends, and one that somebody else would like to end.
    let id = |v: &Value, own: bool| {
        let all = v["items"].as_array().unwrap().clone();
        all.into_iter().find(|s| s["current"] == own).unwrap()["id"].as_str().unwrap().to_owned()
    };
    let list = again.get("/me/sessions").await.ok();
    let sessions = list["items"].as_array().unwrap().len();
    root.delete(&format!("/me/sessions/{}", id(&list, true))).await.refused(404, "not_found");
    if sessions > 1 {
        assert_eq!(again.delete(&format!("/me/sessions/{}", id(&list, false))).await.status, 204);
    }
    mina.get("/me").await.refused(401, "unauthenticated");
    again.get("/me").await.ok();
    // An account that is closed, everywhere and for every way in.
    let more = site.sign_in(&mina.email, NEW).await;
    root.patch(&format!("/users/{}", mina.id), json!({"disabled": true})).await.ok();
    for c in [&again, &more] {
        c.get("/me").await.refused(401, "unauthenticated");
    }
    assert_eq!(site.browser().post("/auth/login", json!({"email": mina.email, "password": NEW})).await.status, 401);
    // Signing out ends the session itself and not only the cookie.
    let copy = root.client.clone();
    root.post("/auth/logout", json!({})).await.ok();
    copy.get("/me").await.refused(401, "unauthenticated");
}

/// Somebody who can write to the database puts a ciphertext where he may read it.
#[tokio::test]
async fn ciphertext_does_not_open_in_another_place() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let own = site.recording(&a.operator, &a.workspace, "Own", "internal").await;
    let foreign = site.recording(&b.operator, &b.workspace, "Foreign", "internal").await;
    let from = |table: &str, column: &str, of: &str, to: &str| {
        format!("UPDATE {table} SET {column} = (SELECT {column} FROM {table} WHERE id = '{of}') WHERE id = '{to}'")
    };
    let first = |item: &str| {
        format!(
            "(SELECT text_sealed FROM segment_revisions WHERE segment_id = (SELECT id FROM segments WHERE item_id = '{item}' ORDER BY idx LIMIT 1) AND revision = 1)"
        )
    };
    let columns: Vec<(&str, &str)> = vec![
        ("items", "title_sealed"),
        ("items", "filename_sealed"),
        ("items", "wrapped_key"),
        ("workspaces", "name_sealed"),
        ("departments", "wrapped_dek"),
    ];
    let item = format!("/items/{own}");
    for (table, column) in columns {
        let (of, to) = match table {
            "items" => (&foreign, &own),
            "workspaces" => (&b.workspace, &a.workspace),
            _ => (&b.department, &a.department),
        };
        site.sql(&format!("CREATE TABLE kept AS SELECT id, {column} AS was FROM {table}")).await;
        site.tamper(&from(table, column, of, to)).await;
        let path = if table == "workspaces" { "/workspaces".to_owned() } else { item.clone() };
        let r = a.viewer.get(&path).await;
        assert!(r.status == 500 && !String::from_utf8_lossy(&r.body).contains("Foreign"), "{table}.{column}: {} {}", r.status, r.json());
        site.tamper(&format!("UPDATE {table} t SET {column} = k.was FROM kept k WHERE k.id = t.id")).await;
        site.sql("DROP TABLE kept").await;
        a.viewer.get(&path).await.ok();
    }
    // Within one item, too: another row, and another column of the same row.
    let segments = format!("{item}/segments");
    let texts = async || a.viewer.get(&segments).await;
    let before = texts().await.ok()["items"].clone();
    for sql in [
        format!("UPDATE segment_revisions SET text_sealed = {} WHERE item_id = '{own}'", first(&own)),
        format!("UPDATE segment_revisions SET text_sealed = {} WHERE item_id = '{own}'", first(&foreign)),
        format!("UPDATE segment_revisions SET text_sealed = words_sealed WHERE item_id = '{own}'"),
    ] {
        site.sql("CREATE TABLE kept AS SELECT segment_id, revision, text_sealed AS was FROM segment_revisions").await;
        site.tamper(&sql).await;
        texts().await.refused(500, "internal");
        site.tamper(
            "UPDATE segment_revisions s SET text_sealed = k.was FROM kept k WHERE (k.segment_id, k.revision) = (s.segment_id, s.revision)",
        )
        .await;
        site.sql("DROP TABLE kept").await;
    }
    assert_eq!(texts().await.ok()["items"], before);
    // The second step of another account.
    let with_app = async |who: &Person| {
        let secret = who.post("/me/mfa/totp/begin", json!({})).await.ok()["totp_secret"].as_str().unwrap().to_owned();
        let change = json!({"method": "totp", "code": totp(&secret, 0), "step_up": proof(&site, who).await});
        assert_eq!(who.put("/me/mfa", change).await.status, 204);
        secret
    };
    let secret = with_app(&a.viewer).await;
    with_app(&b.viewer).await;
    site.tamper(&format!(
        "UPDATE users SET totp_last_step = 0, totp_sealed = (SELECT totp_sealed FROM users WHERE id = '{}') WHERE id = '{}'",
        a.viewer.id, b.viewer.id
    ))
    .await;
    let c = site.browser();
    let v = c.post("/auth/login", json!({"email": b.viewer.email, "password": PASSWORD})).await.ok();
    assert!(c.post("/auth/code", json!({"ticket": v["ticket"], "code": totp(&secret, 0)})).await.status >= 400);
}

/// A web server that answers everything with a redirect, and counts.
async fn redirecting(to: String) -> (u16, Arc<Mutex<usize>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (port, asked) = (listener.local_addr().unwrap().port(), Arc::new(Mutex::new(0)));
    let count = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            *count.lock().unwrap() += 1;
            let mut request = [0; 2000];
            let _ = s.read(&mut request).await;
            let answer = format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = s.write_all(answer.as_bytes()).await;
        }
    });
    (port, asked)
}

#[tokio::test]
async fn an_import_does_not_follow_a_site_to_where_it_may_not_go() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let hosts = json!({"settings": {"url_import_hosts": ["127.0.0.1"]}});
    a.admin.patch(&format!("/departments/{}", a.department), hosts).await.ok();
    let import = async |url: String| {
        a.operator.post("/items/url", json!({"workspace_id": a.workspace, "url": url, "classification": "internal"})).await
    };
    // Another name for the same machine is not on the list of the department.
    let (target, reached) = redirecting("http://127.0.0.1/".into()).await;
    let (port, asked) = redirecting(format!("http://localhost:{target}/inside")).await;
    import(format!("http://127.0.0.1:{port}/")).await.refused(403, "host_not_allowed");
    assert_eq!((*asked.lock().unwrap(), *reached.lock().unwrap()), (1, 0));
    for to in ["http://user:pass@127.0.0.1/", "file:///etc/passwd", "gopher://127.0.0.1/"] {
        let (port, _) = redirecting(to.into()).await;
        let r = import(format!("http://127.0.0.1:{port}/")).await;
        assert!((400..500).contains(&r.status), "{to}: {}", r.status);
    }
    // Round in circles.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let round = listener.local_addr().unwrap().port();
    drop(listener);
    let (port, asked) = redirecting("/again".into()).await;
    import(format!("http://127.0.0.1:{port}/")).await.refused(400, "address_unreachable");
    assert!(*asked.lock().unwrap() <= 5 && round > 0);
    assert_eq!(site.count("SELECT count(*) FROM items").await, 0);

    // With the rules as they are in use, a name on the list that leads into this network is refused before anything is sent.
    let site = Site::with(&[("TEST_STRICT", "1")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings": {"url_import_hosts": ["localhost"]}})).await.ok();
    let (port, asked) = redirecting("/".into()).await;
    let body = json!({"workspace_id": a.workspace, "url": format!("https://localhost:{port}/"), "classification": "internal"});
    let r = a.operator.post("/items/url", body).await;
    assert_eq!((r.status, *asked.lock().unwrap()), (400, 0), "{}", r.json());
}

#[derive(Clone, Default)]
struct Written(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Written {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A day's work, some of it failing, and then everything that was written down about it.
#[tokio::test]
async fn no_log_holds_a_secret_or_what_was_said() {
    let log = Written::default();
    let writer = log.clone();
    let filter = tracing_subscriber::EnvFilter::new("debug,hyper=info,h2=info,sqlx=info");
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(filter)
        .with_writer(move || writer.clone())
        .try_init()
        .expect("the only one that listens");
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Zulkifli").await;
    let item = site.recording(&a.operator, &a.workspace, "Kes Kontena Biru", "internal").await;
    let names = json!([{"label": "Speaker 1", "name": "Hamzah Puteh", "role": "witness"}]);
    a.operator.put(&format!("/items/{item}/speakers"), names).await.ok();
    let segment = a.operator.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    a.operator.patch(&format!("/segments/{segment}"), json!({"text": "wang tunai dalam almari", "expected_revision": 1})).await.ok();
    a.operator.post("/search", json!({"q": "almari"})).await.ok();
    a.admin.certify(&item).await.ok();
    a.admin.post(&format!("/items/{item}/exports"), json!({"format": "docx"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    // A worker that breaks its rules, in the code, in the sentence and for a rendition.
    work.call("fail", json!({"code": "wang tunai", "message": "cannot print wang tunai dalam almari", "retryable": false})).await;
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    work.call("fail", json!({"code": "no_text", "message": "nothing in almari", "retryable": false})).await;
    let kept = "SELECT string_agg(error_code || ': ' || error_message, ' ' ORDER BY kind) FROM jobs WHERE status = 'failed'";
    let wanted = "internal_error: Something went wrong while processing this job. no_text: No text was found in this file.";
    assert_eq!(site.text(kept).await, wanted);
    root.patch("/settings/ai", json!({"gemini_api_key": "AIza-key-only-for-this-test", "step_up": proof(&site, &root).await})).await.ok();
    let key = crate::integration::system(&site, &root, &a, "viewer", json!(["items:read"]), json!({})).await;
    key.client.get(&format!("/items/{item}")).await.ok();
    // Faults, which are written down in more detail.
    site.sql(&format!("UPDATE items SET title_sealed = '\\x00' WHERE id = '{item}'")).await;
    a.viewer.get(&format!("/items/{item}")).await.refused(500, "internal");
    site.browser().post("/auth/login", json!({"email": a.viewer.email, "password": "wrong-password-typed"})).await;
    let v = site.browser().post("/auth/login", json!({"email": a.viewer.email, "password": PASSWORD})).await.ok();
    let code = site.code_for(&a.viewer.email).await;

    let cookie = |c: &Client| c.cookie.as_ref().unwrap().split_once('=').unwrap().1.to_owned();
    let bearer = key.client.bearer.clone().unwrap();
    let secrets = [
        cookie(&root),
        cookie(&a.admin),
        bearer,
        PASSWORD.to_owned(),
        "wrong-password-typed".into(),
        "AIza-key-only-for-this-test".into(),
        v["ticket"].as_str().unwrap().to_owned(),
        site.vars["ECHOES_MASTER_KEY"].clone(),
        WORKER_SECRET.to_owned(),
        work.token.clone(),
        "postmark-token-for-tests".into(),
        "Kes Kontena".into(),
        "Hamzah".into(),
        "wang tunai".into(),
        "almari".into(),
        "bila anda bayar".into(),
        "pada bulan".into(),
    ];
    let written = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(written.lines().count() > 20, "the log was not caught");
    for s in &secrets {
        assert!(!written.contains(s.as_str()), "in the log of the program: {s}");
    }
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT table_name FROM information_schema.tables WHERE table_schema = 'public' AND table_type = 'BASE TABLE'")
            .fetch_all(&site.db)
            .await
            .unwrap();
    for t in tables {
        for s in secrets.iter().chain([&format!("\"{code}\"")]) {
            assert_eq!(site.count(&format!("SELECT count(*) FROM {t} t WHERE position('{s}' in t::text) > 0")).await, 0, "in {t}: {s}");
        }
    }
}
