//! Whoever runs the mail server reads the links and codes that go through it (CONTRACT section 21).

use crate::common::*;
use serde_json::{Value, json};

const NEW: &str = "another long password";

async fn proof(site: &Site, who: &Person) -> Value {
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    site.step_up(who).await
}
/// The platform administrator has Echoes send its mail through a server of their own.
async fn take_over_mail(site: &Site, root: &Person) -> (Smtp, Value) {
    let smtp = Smtp::start().await;
    let ask = json!({"provider": "smtp", "from": "Echoes <echoes@echoes.test>", "smtp_host": "127.0.0.1", "smtp_port": smtp.port,
        "smtp_security": "none", "step_up": proof(site, root).await});
    let v = root.patch("/settings/mail", ask).await.ok();
    (smtp, v)
}
/// Moves to an authenticator app: only such people get a reset link by mail.
async fn with_app(site: &Site, who: &Person) -> String {
    let secret = who.post("/me/mfa/totp/begin", json!({})).await.ok()["totp_secret"].as_str().unwrap().to_owned();
    let change = json!({"method": "totp", "code": totp(&secret, 0), "step_up": proof(site, who).await});
    assert_eq!(who.put("/me/mfa", change).await.status, 204);
    secret
}
/// Asks for a link as anybody can, and reads it on the way.
async fn stolen_link(site: &Site, smtp: &Smtp, email: &str) -> String {
    site.browser().post("/auth/reset/request", json!({"email": email})).await;
    for _ in 0..100 {
        site.send_mail().await;
        if let Some((_, rest)) = smtp.last(email).split_once("/reset#") {
            return rest.split_whitespace().next().unwrap().to_owned();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no link came");
}
async fn enter(site: &Site, email: &str, secret: &str) -> Client {
    let mut c = site.browser();
    let v = c.post("/auth/login", json!({"email": email, "password": NEW})).await.ok();
    c.sign_in(json!({"ticket": v["ticket"], "code": totp(secret, 1)})).await;
    c
}

#[tokio::test]
async fn whoever_changes_the_mail_server_gains_no_department() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let other = site.admin_of(&root, &a, "other").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    // The strongest form: the thief also knows the secret of the authenticator app.
    let secret = with_app(&site, &a.admin).await;
    let (smtp, _) = take_over_mail(&site, &root).await;
    let token = stolen_link(&site, &smtp, &a.admin.email).await;
    assert!(site.browser().post("/auth/reset/complete", json!({"token": token, "password": NEW})).await.status < 300);
    let thief = enter(&site, &a.admin.email, &secret).await;
    thief.get(&path).await.refused(404, "not_found");
    let me = thief.get("/me").await.ok();
    assert_eq!((me["grants"].clone(), me["suspended"][0]["department"].as_str()), (json!([]), Some("Alpha")));
    // The department sees whose doing it was, and that person has no say.
    let list = other.get("/access-restorations").await.ok()["items"].clone();
    assert_eq!((list[0]["reset_by"]["id"].as_str(), list[0]["may_approve"].clone()), (Some(root.id.as_str()), json!(true)));
    let approve = format!("/access-restorations/{}/approve", list[0]["id"].as_str().unwrap());
    root.post(&approve, json!({})).await.refused(403, "forbidden");
    thief.post(&approve, json!({})).await.refused(404, "not_found");
    assert_eq!(other.post(&approve, json!({})).await.status, 204);
    thief.get(&path).await.ok();
}

#[tokio::test]
async fn putting_the_mail_server_back_hides_nothing() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let secret = with_app(&site, &a.admin).await;
    let kai = site.admin_of(&root, &a, "kai").await;
    let kais = with_app(&site, &kai).await;
    let (smtp, _) = take_over_mail(&site, &root).await;
    let token = stolen_link(&site, &smtp, &a.admin.email).await;
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    let ticket = root.post("/auth/step-up", json!({})).await.ok()["ticket"].clone();
    site.send_mail().await;
    let back = json!({"provider": "environment", "step_up": {"ticket": ticket, "code": smtp.code(&root.email)}});
    assert_eq!(root.patch("/settings/mail", back).await.ok()["confirmed"], true);
    assert!(site.browser().post("/auth/reset/complete", json!({"token": token, "password": NEW})).await.status < 300);
    let thief = enter(&site, &a.admin.email, &secret).await;
    thief.get(&format!("/items/{item}")).await.refused(404, "not_found");
    // A link sent afterwards goes the trusted way again.
    site.browser().post("/auth/reset/request", json!({"email": kai.email})).await;
    let mut text = String::new();
    for _ in 0..100 {
        site.send_mail().await;
        text = site.last_mail(&kai.email)["TextBody"].as_str().unwrap().to_owned();
        if text.contains("/reset#") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let token = text.split_once("/reset#").unwrap().1.split_whitespace().next().unwrap();
    assert!(site.browser().post("/auth/reset/complete", json!({"token": token, "password": NEW})).await.status < 300);
    enter(&site, &kai.email, &kais).await.get(&format!("/items/{item}")).await.ok();
}

#[tokio::test]
async fn a_second_step_changed_with_a_mailed_code_waits_for_the_department() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let (smtp, _) = take_over_mail(&site, &root).await;
    let secret = a.operator.post("/me/mfa/totp/begin", json!({})).await.ok()["totp_secret"].as_str().unwrap().to_owned();
    let ticket = a.operator.post("/auth/step-up", json!({})).await.ok()["ticket"].clone();
    site.send_mail().await;
    let step = json!({"ticket": ticket, "code": smtp.code(&a.operator.email)});
    let change = |code: String| json!({"method": "totp", "code": code, "step_up": step});
    // A slip with the new app leaves the proof as it was.
    let wrong = format!("{:06}", (totp(&secret, 0).parse::<u32>().unwrap() + 1) % 1_000_000);
    a.operator.put("/me/mfa", change(wrong)).await.refused(400, "invalid_totp");
    let mut bad = change(totp(&secret, 0));
    bad["step_up"]["code"] = "000000".into();
    if smtp.code(&a.operator.email) != "000000" {
        a.operator.put("/me/mfa", bad).await.refused(400, "invalid_code");
    }
    a.operator.get(&format!("/items/{item}")).await.ok();
    assert_eq!(a.operator.put("/me/mfa", change(totp(&secret, 0))).await.status, 204);
    a.operator.get(&format!("/items/{item}")).await.refused(404, "not_found");
    assert_eq!(a.operator.get("/me").await.ok()["suspended"][0]["reason"], "mfa_reset");
}

#[tokio::test]
async fn a_second_administrator_confirms_the_mail_settings() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let second = site.person(&root, "second").await;
    root.post("/grants", json!({"user_id": second.id, "scope": "platform", "role": "admin"})).await.ok();
    let v = root.get("/settings/mail").await.ok();
    assert_eq!((v["confirmed"].clone(), v["changed_by"].clone(), v["changed_at"].clone()), (json!(true), Value::Null, Value::Null));
    let (smtp, v) = take_over_mail(&site, &root).await;
    assert_eq!((v["confirmed"].clone(), v["changed_by"]["id"].as_str()), (json!(false), Some(root.id.as_str())));
    // Everyone who runs something hears of it, and it is on every chain.
    echoes_api::measures::alerts::evaluate(&site.state).await.unwrap();
    for who in [&root, &second, &a.admin] {
        let v = who.get("/alerts").await.ok();
        assert!(v["items"].as_array().unwrap().iter().any(|x| x["kind"] == "mail_unconfirmed"), "{}: {v}", who.email);
    }
    for chain in [a.department.as_str(), "00000000-0000-0000-0000-000000000000"] {
        let sql = format!("SELECT count(*) FROM audit_log WHERE chain = '{chain}' AND action = 'settings.mail_unconfirmed'");
        assert_eq!(site.count(&sql).await, 1, "{chain}");
    }
    let step = async |who: &Person| {
        site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
        let ticket = who.post("/auth/step-up", json!({})).await.ok()["ticket"].clone();
        site.send_mail().await;
        json!({"ticket": ticket, "code": smtp.code(&who.email)})
    };
    let body = |step: Value| json!({"changed_at": v["changed_at"], "step_up": step});
    let path = "/settings/mail/confirm";
    a.admin.post(path, body(Value::Null)).await.refused(403, "forbidden");
    root.post(path, body(step(&root).await)).await.refused(403, "forbidden");
    second.post(path, body(step(&second).await)).await.refused(403, "forbidden");
    site.sql("UPDATE grants SET created_at = now() - interval '80 hours' WHERE scope = 'platform'").await;
    assert_eq!(second.get("/settings/mail").await.ok()["may_confirm"], true);
    second.post(path, body(Value::Null)).await.refused(403, "step_up_required");
    let old = json!({"changed_at": "2026-01-01T00:00:00Z", "step_up": step(&second).await});
    second.post(path, old).await.refused(409, "mail_changed");
    let v = second.post(path, body(step(&second).await)).await.ok();
    assert_eq!((v["confirmed"].clone(), v["changed_by"]["id"].as_str()), (json!(true), Some(root.id.as_str())));
    echoes_api::measures::alerts::evaluate(&site.state).await.unwrap();
    let open = "SELECT count(*) FROM alerts WHERE kind = 'mail_unconfirmed' AND resolved_at IS NULL";
    assert_eq!(site.count(open).await, 0);
    // Changing it again starts anew.
    let next = json!({"provider": "smtp", "from": "x@echoes.test", "step_up": step(&second).await});
    let v = second.patch("/settings/mail", next).await.ok();
    assert_eq!((v["confirmed"].clone(), v["changed_by"]["id"].as_str()), (json!(false), Some(second.id.as_str())));
}

#[tokio::test]
async fn the_server_confirms_when_there_is_nobody_else() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (ok, text) = site.program(&["confirm-mail-settings"], &["DATABASE_OWNER_URL"]).await;
    assert!(ok && site.count("SELECT count(*) FROM audit_log WHERE action = 'settings.mail_confirmed'").await == 0, "{text}");
    take_over_mail(&site, &root).await;
    let (ok, text) = site.program(&["confirm-mail-settings"], &["DATABASE_OWNER_URL"]).await;
    assert!(ok, "{text}");
    assert_eq!(root.get("/settings/mail").await.ok()["confirmed"], true);
    let v = a.admin.get(&format!("/audit?department_id={}&action=settings.mail_confirmed", a.department)).await.ok()["items"][0].clone();
    assert_eq!((v["actor_kind"].as_str(), v["actor"].clone()), (Some("server"), Value::Null));
    assert!(v["actor_name"].as_str().unwrap().starts_with("server operator ("), "{v}");
}

#[tokio::test]
async fn an_invitation_is_mailed_and_shown_to_nobody() {
    let site = Site::new().await;
    let root = site.setup().await;
    let v = root.post("/users", json!({"email": "lee@echoes.test", "display_name": "Lee"})).await.ok();
    let link = root.post(&format!("/users/{}/invite", v["id"].as_str().unwrap()), json!({})).await.ok();
    assert_eq!(link["invite_url"], Value::Null);
    let token = site.invited(&link, "lee@echoes.test").await;
    site.browser().post("/auth/invite/accept", json!({"token": token, "password": PASSWORD})).await.ok();
    let users = root.get("/users").await.ok();
    let lee = users["items"].as_array().unwrap().iter().find(|u| u["email"] == "lee@echoes.test").unwrap();
    assert_eq!(lee["invite_seen_by"], Value::Null);
}

#[tokio::test]
async fn a_shown_invitation_is_told_to_whoever_gives_access() {
    let site = Site::with(&[("MAIL_PROVIDER", "")]).await;
    let mut root = site.browser();
    let v = root.post("/setup", json!({"setup_token": SETUP_TOKEN, "organisation": "X", "email": "root@echoes.test", "display_name": "Root", "password": PASSWORD, "department": "Legal", "department_admin": true})).await.ok();
    root.sign_in(json!({"ticket": v["ticket"], "code": totp(v["totp_secret"].as_str().unwrap(), 0)})).await;
    let d = root.get("/departments").await.ok()["items"][0]["id"].clone();
    let lee = root.post("/users", json!({"email": "lee@echoes.test", "display_name": "Lee"})).await.ok()["id"].as_str().unwrap().to_owned();
    let link = root.post(&format!("/users/{lee}/invite"), json!({})).await.ok();
    let token = link["invite_url"].as_str().unwrap().split_once('#').unwrap().1;
    let mut c = site.browser();
    let v = c.post("/auth/invite/accept", json!({"token": token, "password": PASSWORD})).await.ok();
    c.sign_in(json!({"ticket": v["ticket"], "code": totp(v["totp_secret"].as_str().unwrap(), 0)})).await;
    let grant = root.post("/grants", json!({"user_id": lee, "scope": "department", "scope_id": d, "role": "viewer"})).await.ok();
    assert_eq!(grant["user"]["invite_seen_by"]["name"], "Root");
    let seen = async || {
        let v = root.get("/users").await.ok();
        v["items"].as_array().unwrap().iter().find(|u| u["id"] == lee.as_str()).unwrap()["invite_seen_by"].clone()
    };
    assert_eq!(seen().await["name"], "Root");
    // Whoever used the link can do that, too, so it shows nothing.
    assert_eq!(c.post("/me/password", json!({"current": PASSWORD, "new": NEW})).await.status, 204);
    assert_eq!(seen().await["name"], "Root");
    site.sql("UPDATE sessions SET second_step = 'email' WHERE user_id <> (SELECT id FROM users WHERE display_name = 'Root')").await;
    site.state.limits.cleared(&format!("password:{lee}"));
    assert_eq!(c.post("/me/password", json!({"current": NEW, "new": PASSWORD})).await.status, 204);
    assert_eq!(seen().await, Value::Null, "a code sent to the address does");
}
