use crate::common::*;
use serde_json::{Value, json};

#[tokio::test]
async fn setup_closes_after_first_use() {
    let site = Site::new().await;
    let guest = site.browser();
    assert_eq!(guest.get("/status").await.ok()["setup_required"], true);
    let form = |token: &str| json!({"setup_token": token, "organisation": "X", "email": "a@echoes.test", "display_name": "A", "password": PASSWORD});
    guest.post("/setup", form("wrong")).await.refused(403, "setup_token_invalid");
    let root = site.setup().await;
    assert_eq!(root.get("/me").await.ok()["grants"][0]["scope"], "platform");
    let status = guest.get("/status").await.ok();
    assert_eq!((status["setup_required"].clone(), status["mail"]["configured"].clone()), (json!(false), json!(true)));
    assert_eq!(guest.post("/setup", form(SETUP_TOKEN)).await.status, 409);
}

async fn wrong_code(right: &str) -> String {
    format!("{:06}", (right.parse::<u32>().unwrap() + 1) % 1_000_000)
}

#[tokio::test]
async fn emailed_codes_expire_work_once_and_end_after_five_wrong_tries() {
    let site = Site::new().await;
    let root = site.setup().await;
    let login = async |c: &Client| {
        let v = c.post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.ok();
        assert_eq!((v["next"].as_str(), v["sent_to"].as_str()), (Some("email_code"), Some("r***@echoes.test")));
        v["ticket"].clone()
    };
    // Single use.
    let mut c = site.browser();
    let ticket = login(&c).await;
    let code = site.code_for(&root.email).await;
    assert!(code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()));
    c.sign_in(json!({"ticket": ticket, "code": code})).await;
    c.get("/me").await.ok();
    assert_eq!(c.post("/auth/code", json!({"ticket": ticket, "code": code})).await.status, 410);
    // Expiry.
    let ticket = login(&c).await;
    let code = site.code_for(&root.email).await;
    site.sql("UPDATE auth_tickets SET expires_at = now() - interval '1 second'").await;
    c.post("/auth/code", json!({"ticket": ticket, "code": code})).await.refused(410, "ticket_expired");
    // Five wrong tries end the ticket, even for the right code. A code belongs to its own ticket.
    let ticket = login(&c).await;
    let code = site.code_for(&root.email).await;
    let wrong = wrong_code(&code).await;
    for _ in 0..4 {
        c.post("/auth/code", json!({"ticket": ticket, "code": wrong})).await.refused(400, "invalid_code");
    }
    assert!(c.post("/auth/code", json!({"ticket": ticket, "code": wrong})).await.status >= 400);
    c.post("/auth/code", json!({"ticket": ticket, "code": code})).await.refused(410, "ticket_expired");
    let other = login(&c).await;
    assert!(c.post("/auth/code", json!({"ticket": other, "code": code})).await.status >= 400);
}

#[tokio::test]
async fn codes_can_be_sent_again_after_a_minute_and_five_times_an_hour() {
    let site = Site::new().await;
    let root = site.setup().await;
    let c = site.browser();
    let v = c.post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.ok();
    let first = site.code_for(&root.email).await;
    let again = json!({"ticket": v["ticket"]});
    c.post("/auth/code/resend", again.clone()).await.refused(429, "rate_limited");
    let mut sent = 0;
    for _ in 0..7 {
        site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
        let r = c.post("/auth/code/resend", again.clone()).await;
        if r.status == 429 {
            break;
        }
        r.ok();
        sent += 1;
    }
    assert!((3..=5).contains(&sent), "{sent} codes were sent again");
    let last = site.code_for(&root.email).await;
    if last != first {
        c.post("/auth/code", json!({"ticket": v["ticket"], "code": first})).await.refused(400, "invalid_code");
    }
    c.clone().sign_in(json!({"ticket": v["ticket"], "code": last})).await;
}

#[tokio::test]
async fn unknown_accounts_get_the_same_answers() {
    let site = Site::new().await;
    let root = site.setup().await;
    let before = site.count("SELECT count(*) FROM mail_outbox").await;
    let (a, b) = (site.browser(), site.browser());
    let known = a.post("/auth/login", json!({"email": root.email, "password": "not the password"})).await;
    let unknown = b.post("/auth/login", json!({"email": "nobody@echoes.test", "password": "not the password"})).await;
    let plain = |r: &Reply| {
        let mut v = r.json();
        v["error"]["request_id"] = Value::Null;
        (r.status, v)
    };
    assert_eq!(plain(&known), plain(&unknown));
    for email in [root.email.as_str(), "nobody@echoes.test"] {
        assert_eq!(a.post("/auth/reset/request", json!({"email": email})).await.status, 202);
    }
    // The decision is made after the answer, so give it time to go wrong.
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    assert_eq!(site.count("SELECT count(*) FROM mail_outbox").await, before, "nothing is mailed to accounts on e-mailed codes");
}

#[tokio::test]
async fn reset_links_are_mailed_only_to_people_with_an_authenticator_app() {
    let site = Site::new().await;
    let root = site.setup().await;
    let other = site.person(&root, "sofia").await;
    let guest = site.browser();
    // Moves to an authenticator app.
    let v = other.post("/me/mfa/totp/begin", json!({})).await.ok();
    let secret = v["totp_secret"].as_str().unwrap().to_owned();
    let step = site.step_up(&other).await;
    let code = totp(&secret, 0);
    assert_eq!(other.put("/me/mfa", json!({"method": "totp", "code": code, "step_up": step})).await.status, 204);
    other.put("/me/mfa", json!({"method": "email", "code": "", "step_up": null})).await.refused(403, "mfa_downgrade");
    guest.post("/auth/reset/request", json!({"email": other.email})).await;
    // The API writes this message after it has answered, so that the time taken tells nothing.
    let mut text = String::new();
    for _ in 0..100 {
        site.send_mail().await;
        text = site.last_mail(&other.email)["TextBody"].as_str().unwrap().to_owned();
        if text.contains("/reset#") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let token = text.split("/reset#").nth(1).expect("a reset link").split_whitespace().next().unwrap().to_owned();
    let v = guest.post("/auth/reset/complete", json!({"token": token, "password": "another long password"})).await;
    assert!(v.status < 300);
    assert!(v.header("set-cookie").is_empty(), "a reset never signs in");
    other.get("/me").await.refused(401, "unauthenticated");
    assert!(guest.post("/auth/reset/complete", json!({"token": token, "password": "another long password"})).await.status >= 400);
    // The same step of the app cannot be used twice.
    let login = async || guest.post("/auth/login", json!({"email": other.email, "password": "another long password"})).await.ok();
    let v = login().await;
    assert_eq!(v["next"], "totp");
    guest.post("/auth/totp", json!({"ticket": v["ticket"], "code": code})).await.refused(400, "invalid_code");
    let next = totp(&secret, 1);
    let mut c = guest.clone();
    c.sign_in(json!({"ticket": v["ticket"], "code": next})).await;
    let v = login().await;
    guest.post("/auth/code", json!({"ticket": v["ticket"], "code": next})).await.refused(400, "invalid_code");
    // An administrator's reset link is shown once and mailed to nobody.
    let kai = site.person(&root, "kai").await;
    let r = root.post(&format!("/users/{}/reset-password", kai.id), json!({})).await.ok();
    let token = r["reset_url"].as_str().unwrap().split_once("/reset#").unwrap().1.to_owned();
    site.send_mail().await;
    assert!(site.mail.all().iter().all(|m| !String::from_utf8_lossy(&m.body).contains(&token)));
}

#[tokio::test]
async fn a_stranger_cannot_undo_the_link_of_an_administrator() {
    let site = Site::new().await;
    let root = site.setup().await;
    let kai = site.person(&root, "kai").await;
    site.sql(&format!("UPDATE users SET mfa_method = 'totp', totp_sealed = '\\x00' WHERE id = '{}'", kai.id)).await;
    let token = async || {
        let r = root.post(&format!("/users/{}/reset-password", kai.id), json!({})).await.ok();
        r["reset_url"].as_str().unwrap().split_once("/reset#").unwrap().1.to_owned()
    };
    let first = token().await;
    let guest = site.browser();
    guest.post("/auth/reset/request", json!({"email": kai.email})).await;
    let links = format!("SELECT count(*) FROM user_links WHERE user_id = '{}' AND kind = 'reset' AND used_at IS NULL", kai.id);
    for _ in 0..100 {
        if site.count(&links).await == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(site.count(&links).await, 2);
    // A second link of an administrator replaces both.
    let second = token().await;
    let done = async |token: &str| guest.post("/auth/reset/complete", json!({"token": token, "password": "another long password"})).await;
    done(&first).await.refused(400, "link_invalid");
    guest.post("/auth/reset/request", json!({"email": kai.email})).await;
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    assert!(done(&second).await.status < 300);
    assert_eq!(site.count(&links).await, 0, "a link that was used ends the others");
}

#[tokio::test]
async fn guessing_codes_gets_slower_and_shuts_nobody_out() {
    use echoes_api::{auth, limits};
    let site = Site::new().await;
    let root = site.setup().await;
    let mina = site.person(&root, "mina").await;
    let everywhere = auth::everywhere(mina.id.parse().unwrap());
    // Somebody who has the password tries from ever new addresses.
    let mut tried = 0;
    let held = loop {
        assert!(tried < 40, "it is never held");
        site.sql("DELETE FROM mail_outbox").await;
        let c = site.browser();
        let ticket = c.post("/auth/login", json!({"email": mina.email, "password": PASSWORD})).await.ok()["ticket"].clone();
        let right = site.code_for(&mina.email).await;
        let r = c.post("/auth/code", json!({"ticket": ticket, "code": wrong_code(&right).await})).await;
        if r.status == 429 {
            break r;
        }
        tried += 1;
    };
    assert_eq!((tried, held.header("retry-after")), (20, "30"));
    for _ in 0..10 {
        site.state.limits.count(&everywhere, &limits::CODES);
    }
    let seconds = site.state.limits.check(&everywhere).unwrap_err().retry_after.unwrap();
    assert_eq!(seconds, 3600, "the hold grows");
    // The person comes in with the browser that they always use. The address alone says nothing: others share it.
    let enter = async |mut c: Client, password: &str| {
        let ticket = c.post("/auth/login", json!({"email": mina.email, "password": password})).await.ok()["ticket"].clone();
        let code = site.code_for(&mina.email).await;
        let body = json!({"ticket": ticket, "code": code});
        let r = c.post("/auth/code", body.clone()).await;
        if r.status == 200 {
            site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
            c.take_cookies(&r);
        }
        r
    };
    let mut beside = site.browser();
    beside.ip = mina.ip.clone();
    enter(beside, PASSWORD).await.refused(429, "locked_out");
    assert_eq!(enter(mina.client.clone(), PASSWORD).await.status, 200);
    let away = site.browser();
    enter(away.clone(), PASSWORD).await.refused(429, "locked_out");
    // A new password shuts out whoever had the old one, and ends the hold.
    let r = root.post(&format!("/users/{}/reset-password", mina.id), json!({})).await.ok();
    let token = r["reset_url"].as_str().unwrap().split_once("/reset#").unwrap().1.to_owned();
    assert!(away.post("/auth/reset/complete", json!({"token": token, "password": "another long password"})).await.status < 300);
    assert_eq!(enter(away, "another long password").await.status, 200);
}

#[tokio::test]
async fn codes_and_links_are_in_no_log_and_no_audit_entry() {
    let site = Site::new().await;
    let root = site.setup().await;
    let v = root.post("/users", json!({"email": "lee@echoes.test", "display_name": "Lee"})).await.ok();
    let link = root.post(&format!("/users/{}/invite", v["id"].as_str().unwrap()), json!({})).await.ok();
    let token = site.invited(&link, "lee@echoes.test").await;
    let c = site.browser();
    c.post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.ok();
    let code = site.code_for(&root.email).await;
    for table in ["audit_log", "system_events", "mail_outbox", "auth_tickets", "user_links", "settings"] {
        let found = site
            .count(&format!(
                "SELECT count(*) FROM {table} t WHERE t::text LIKE '%\"{code}\"%' OR t::text LIKE '% {code}%' OR t::text LIKE '%{token}%'"
            ))
            .await;
        assert_eq!(found, 0, "{table}");
    }
    assert!(site.count("SELECT count(*) FROM audit_log WHERE action = 'mail.send' AND detail LIKE '%pm-1%'").await >= 2);
}

#[tokio::test]
async fn postmark_gets_what_its_reference_asks_for() {
    let site = Site::with(&[("POSTMARK_MESSAGE_STREAM", "codes"), ("MAIL_REPLY_TO", "help@echoes.test")]).await;
    site.setup().await;
    let m = site.mail.all()[0].clone();
    assert_eq!(m.path, "/email");
    assert_eq!(m.headers["x-postmark-server-token"], "postmark-token-for-tests");
    let v = m.json();
    assert_eq!(
        (&v["MessageStream"], &v["TrackOpens"], &v["TrackLinks"], &v["ReplyTo"]),
        (&json!("codes"), &json!(false), &json!("None"), &json!("help@echoes.test"))
    );
    assert_eq!(v["From"], "Echoes <echoes@echoes.test>");
    assert!(!v["HtmlBody"].as_str().unwrap().contains("<img"));
}

#[tokio::test]
async fn people_are_told_when_mail_is_down() {
    let site = Site::new().await;
    let root = site.setup().await;
    site.mail.answer(500, json!({"ErrorCode": 100, "Message": "secret text"}));
    let c = site.browser();
    c.post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.ok();
    site.send_mail().await;
    c.post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.refused(503, "mail_unavailable");
    assert_eq!(c.get("/status").await.ok()["mail"]["working"], false);
    assert_eq!(site.count("SELECT count(*) FROM system_events WHERE message LIKE '%secret text%'").await, 0);
}

#[tokio::test]
async fn smtp_sends_a_plain_and_an_html_part() {
    let smtp = Smtp::start().await;
    let port = smtp.port.to_string();
    let site = Site::with(&[
        ("MAIL_PROVIDER", "smtp"),
        ("SMTP_HOST", "127.0.0.1"),
        ("SMTP_PORT", &port),
        ("SMTP_SECURITY", "none"),
        ("SMTP_USERNAME", "mailer"),
        ("SMTP_PASSWORD", "mail-password"),
    ])
    .await;
    let v = site.browser().post("/setup", json!({"setup_token": SETUP_TOKEN, "organisation": "X", "email": "root@echoes.test", "display_name": "R", "password": PASSWORD})).await.ok();
    assert_eq!(v["next"], "email_code");
    site.send_mail().await;
    let log = smtp.log.lock().unwrap().clone();
    for part in [
        "AUTH ",
        "MAIL FROM:<echoes@echoes.test>",
        "RCPT TO:<root@echoes.test>",
        "Subject: Your Echoes sign-in code",
        "text/plain",
        "text/html",
        "Message-ID: <",
    ] {
        assert!(log.contains(part), "{part} is missing in\n{log}");
    }
}

#[tokio::test]
async fn without_mail_the_first_administrator_uses_an_app() {
    let site = Site::with(&[("MAIL_PROVIDER", "")]).await;
    let mut c = site.browser();
    let v = c.post("/setup", json!({"setup_token": SETUP_TOKEN, "organisation": "X", "email": "root@echoes.test", "display_name": "R", "password": PASSWORD})).await.ok();
    assert_eq!(v["next"], "enrol_totp");
    c.sign_in(json!({"ticket": v["ticket"], "code": totp(v["totp_secret"].as_str().unwrap(), 0)})).await;
    c.get("/me").await.ok();
}

#[tokio::test]
async fn sessions_end_when_idle_and_when_revoked() {
    let site = Site::new().await;
    let root = site.setup().await;
    let mina = site.person(&root, "mina").await;
    assert_eq!(mina.get("/me/sessions").await.ok()["items"].as_array().unwrap().len(), 1);
    assert_eq!(root.delete(&format!("/users/{}/sessions", mina.id)).await.status, 204);
    mina.get("/me").await.refused(401, "unauthenticated");
    site.sql("UPDATE sessions SET last_seen_at = now() - interval '31 minutes'").await;
    root.get("/me").await.refused(401, "unauthenticated");
}

#[tokio::test]
async fn changes_need_the_csrf_header_and_our_own_origin() {
    let site = Site::new().await;
    let root = site.setup().await;
    let bare = |r: reqwest::RequestBuilder| {
        let mut r = r.json(&json!({"name": "Legal"})).build().unwrap();
        r.headers_mut().remove("x-echoes");
        r
    };
    let http = reqwest::Client::new();
    let r = http.execute(bare(root.request("POST", "/departments"))).await.unwrap();
    assert_eq!(r.status(), 403);
    assert_eq!(r.json::<Value>().await.unwrap()["error"]["code"], "csrf");
    let foreign = root.request("POST", "/departments").header("origin", "https://evil.test").json(&json!({"name": "Legal"}));
    root.send(foreign).await.refused(403, "csrf");
    let ours = root.request("POST", "/departments").header("origin", "https://echoes.test").json(&json!({"name": "Legal"}));
    root.send(ours).await.ok();
}

/// Somebody at the same address, such as everybody in one office, types wrong passwords.
#[tokio::test]
async fn a_browser_that_signed_in_before_is_not_held_by_others_at_its_address() {
    let site = Site::new().await;
    let root = site.setup().await;
    let mina = site.person(&root, "mina").await;
    let rahim = site.person(&root, "rahim").await;
    let login = async |c: &Client, password: &str| c.post("/auth/login", json!({"email": mina.email, "password": password})).await;
    let mut stranger = site.browser();
    stranger.ip = mina.ip.clone();
    for _ in 0..8 {
        login(&stranger, "not the password").await.refused(401, "sign_in_failed");
    }
    login(&stranger, PASSWORD).await.refused(429, "locked_out");
    // Another person's browser and a cookie that Echoes never gave out are strangers too.
    let mut other = rahim.client.clone();
    other.ip = mina.ip.clone();
    login(&other, PASSWORD).await.refused(429, "locked_out");
    stranger.device = Some("echoes_device=c29tZXRoaW5nIG1hZGUgdXA".into());
    login(&stranger, PASSWORD).await.refused(429, "locked_out");

    // Mina's own browser gets in, at once and altogether, and gets a new cookie.
    let mut own = mina.client.clone();
    own.cookie = None;
    let started = std::time::Instant::now();
    let v = login(&own, PASSWORD).await.ok();
    assert!(started.elapsed().as_secs() < 3);
    let before = own.device.clone();
    own.sign_in(json!({"ticket": v["ticket"], "code": site.code_for(&mina.email).await})).await;
    assert!(own.device.is_some() && own.device != before);
    login(&stranger, PASSWORD).await.refused(429, "locked_out");
    // The old cookie is worth nothing any more.
    let mut copy = own.clone();
    copy.device = before;
    login(&copy, PASSWORD).await.refused(429, "locked_out");

    // It has as many tries as everybody else, and signing in to another account with it does not bring them back.
    for _ in 0..8 {
        login(&own, "not the password").await.refused(401, "sign_in_failed");
    }
    login(&own, PASSWORD).await.refused(429, "locked_out");
    let v = own.post("/auth/login", json!({"email": rahim.email, "password": PASSWORD})).await.ok();
    let mut shared = own.clone();
    shared.sign_in(json!({"ticket": v["ticket"], "code": site.code_for(&rahim.email).await})).await;
    login(&shared, PASSWORD).await.refused(429, "locked_out");

    // A new password makes strangers of them all.
    assert_eq!(site.count(&format!("SELECT count(*) FROM known_devices WHERE user_id = '{}'", mina.id)).await, 1);
    let r = root.post(&format!("/users/{}/reset-password", mina.id), json!({})).await.ok();
    let token = r["reset_url"].as_str().unwrap().split_once("/reset#").unwrap().1.to_owned();
    assert_eq!(site.count(&format!("SELECT count(*) FROM known_devices WHERE user_id = '{}'", mina.id)).await, 0, "at once");
    assert!(stranger.post("/auth/reset/complete", json!({"token": token, "password": "another long password"})).await.status < 300);
    assert_eq!(site.count(&format!("SELECT count(*) FROM known_devices WHERE user_id = '{}'", mina.id)).await, 0);
}

#[tokio::test]
async fn a_flood_at_one_address_leaves_known_browsers_their_share() {
    let site = Site::new().await;
    let root = site.setup().await;
    let mina = site.person(&root, "mina").await;
    let mut stranger = site.browser();
    stranger.ip = mina.ip.clone();
    for what in ["login", "code"] {
        while site.state.limits.take_for(what, mina.ip.parse().unwrap(), 30.0, 60.0).is_ok() {}
    }
    let body = json!({"email": mina.email, "password": PASSWORD});
    stranger.post("/auth/login", body.clone()).await.refused(429, "rate_limited");
    // The browser of somebody else is a stranger at this account, with the password and with the code.
    let rahim = site.person(&root, "rahim").await;
    let mut other = rahim.client.clone();
    other.ip = mina.ip.clone();
    other.post("/auth/login", body.clone()).await.refused(429, "rate_limited");
    let mut own = mina.client.clone();
    let v = own.post("/auth/login", body).await.ok();
    let code = json!({"ticket": v["ticket"], "code": site.code_for(&mina.email).await});
    other.post("/auth/code", code.clone()).await.refused(429, "rate_limited");
    stranger.post("/auth/code", code.clone()).await.refused(429, "rate_limited");
    own.sign_in(code).await;
}
