//! The identity provider ends a session, turns somebody away, or says nothing about a second step. See CONTRACT section 26.

use crate::common::*;
use crate::sso::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};

const EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";
static NEXT: AtomicU32 = AtomicU32::new(0);

fn unix() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}
/// A good logout token with these changes. Null takes a claim out.
fn notice(idp: &Idp, change: Value) -> Value {
    let mut c = json!({"iss": format!("{}/app/", idp.url), "aud": "echoes", "iat": unix(), "exp": unix() + 300,
        "jti": format!("j{}", NEXT.fetch_add(1, Ordering::Relaxed)), "events": {EVENT: {}}});
    for (k, v) in change.as_object().unwrap() {
        match v {
            Value::Null => _ = c.as_object_mut().unwrap().remove(k),
            v => c[k] = v.clone(),
        }
    }
    c
}
/// As the provider sends it: straight to the API, without a cookie, our header or a proxy.
async fn send(from: &Client, token: &str) -> Reply {
    let r = from
        .send(reqwest::Client::new().post(format!("{}/auth/oidc/backchannel-logout", from.base)).form(&[("logout_token", token)]))
        .await;
    assert_eq!(r.header("cache-control"), "no-store");
    r
}
async fn enter(site: &Site, idp: &Idp, change: Value) -> Client {
    let (mut c, r) = round_trip(site, idp, change).await;
    c.cookie = Some(signed_in(&r).unwrap_or_else(|| panic!("signed in: {}", r.header("location"))));
    c.get("/me").await.ok();
    c
}
async fn gone(c: &Client) {
    c.get("/me").await.refused(401, "unauthenticated");
}
/// A session of the same person that did not come through the provider.
async fn local(site: &Site, of: &Client) -> Client {
    let user = of.get("/me").await.ok()["user"]["id"].as_str().unwrap().to_owned();
    let token = format!("local-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let hash = data_encoding::HEXLOWER.encode(&echoes_api::crypto::token_hash(&token));
    site.sql(&format!("INSERT INTO sessions (id, user_id, token_hash, ip, user_agent, second_step, expires_at) VALUES (gen_random_uuid(), '{user}', '\\x{hash}', '', '', 'totp', now() + interval '1 hour')")).await;
    let mut c = site.browser();
    c.cookie = Some(format!("echoes_session={token}"));
    c.get("/me").await.ok();
    c
}

#[tokio::test]
async fn the_provider_ends_its_sessions_and_no_others() {
    let idp = Idp::start().await;
    let site = idp.site(&[]).await;
    let root = site.setup().await;
    let (one, two) = (enter(&site, &idp, json!({"sid": "A"})).await, enter(&site, &idp, json!({"sid": "B"})).await);
    let other = enter(&site, &idp, json!({"sid": "C", "sub": "person-2", "email": "other@echoes.test"})).await;
    let here = local(&site, &one).await;
    let out = site.browser();
    // One session, by its name.
    let token = idp.sign(&notice(&idp, json!({"sid": "A", "sub": "person-1"})));
    assert_eq!(send(&out, &token).await.status, 200);
    gone(&one).await;
    for c in [&two, &other, &here, &root.client] {
        c.get("/me").await.ok();
    }
    // Once only, and one that names nobody we know is fine.
    send(&out, &token).await.refused(400, "invalid_logout_token");
    assert_eq!(send(&out, &idp.sign(&notice(&idp, json!({"sid": "unknown"})))).await.status, 200);
    two.get("/me").await.ok();
    // The person, wherever they came through the provider.
    // A notice also covers what the provider signed in the same second, so this one is later.
    let three = enter(&site, &idp, json!({"iat": unix() + 2})).await;
    assert_eq!(send(&out, &idp.sign(&notice(&idp, json!({"sub": "person-1"})))).await.status, 200);
    gone(&two).await;
    gone(&three).await;
    for c in [&other, &here, &root.client] {
        c.get("/me").await.ok();
    }
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'session.ended_by_provider'").await, 3);
    // A session whose name we were not told goes with the person's.
    let four = enter(&site, &idp, json!({"iat": unix() + 2})).await;
    assert_eq!(send(&out, &idp.sign(&notice(&idp, json!({"sub": "person-1", "sid": "D"})))).await.status, 200);
    gone(&four).await;
}

#[tokio::test]
async fn a_logout_token_is_checked_and_bad_ones_keep_no_good_one_out() {
    let idp = Idp::start().await;
    let site = idp.site(&[]).await;
    site.setup().await;
    let c = enter(&site, &idp, json!({"sid": "A"})).await;
    let out = site.browser();
    let bad = |change: Value| {
        idp.sign(&notice(
            &idp,
            json!({"sid": "A", "sub": "person-1"})
                .as_object()
                .unwrap()
                .clone()
                .into_iter()
                .chain(change.as_object().unwrap().clone())
                .collect(),
        ))
    };
    let id_token = idp.sign(&idp.claims.lock().unwrap());
    let good = bad(json!({}));
    let (body, signature) = good.rsplit_once('.').unwrap();
    let mut tokens = vec![
        ("an id token", id_token),
        ("nothing", String::new()),
        ("no signature", format!("{body}.")),
        ("another signature", format!("{body}.{}", bad(json!({})).rsplit_once('.').unwrap().1)),
        ("other content", format!("{}.{signature}", bad(json!({})).rsplit_once('.').unwrap().0)),
    ];
    for (what, change) in [
        ("issuer", json!({"iss": "https://elsewhere/"})),
        ("audience", json!({"aud": "other"})),
        ("two audiences", json!({"aud": ["echoes", "other"]})),
        ("no iat", json!({"iat": null})),
        ("iat ahead", json!({"iat": unix() + 600})),
        ("no exp", json!({"exp": null})),
        ("old", json!({"exp": unix() - 120})),
        ("no jti", json!({"jti": null})),
        ("no event", json!({"events": null})),
        ("another event", json!({"events": {"http://schemas.openid.net/event/other": {}}})),
        ("event of another form", json!({"events": {EVENT: true}})),
        ("a nonce", json!({"nonce": "n"})),
        ("nobody", json!({"sub": null, "sid": null})),
        ("sid of another form", json!({"sid": 7})),
    ] {
        tokens.push((what, bad(change)));
    }
    for (what, token) in &tokens {
        let r = send(&out, token).await;
        assert_eq!((r.status, r.json()["error"]["code"].as_str()), (400, Some("invalid_logout_token")), "{what}");
    }
    let url = format!("{}/auth/oidc/backchannel-logout", out.base);
    let r = out.send(reqwest::Client::new().post(&url).json(&json!({"logout_token": good}))).await;
    assert_eq!((r.status, r.header("cache-control")), (400, "no-store"));
    c.get("/me").await.ok();
    // Many more, from the same address.
    let mut last = 0;
    for _ in 0..10 {
        last = send(&out, "x").await.status;
    }
    assert_eq!(last, 429);
    assert!(site.count("SELECT count(*) FROM system_events WHERE event = 'logout_refused'").await <= 5);
    c.get("/me").await.ok();
    assert_eq!(send(&out, &good).await.status, 200);
    gone(&c).await;
}

#[tokio::test]
async fn a_new_key_of_the_provider_is_fetched_once() {
    let idp = Idp::start().await;
    let site = idp.site(&[]).await;
    site.setup().await;
    let c = enter(&site, &idp, json!({"sid": "A"})).await;
    idp.change_key("k2");
    // The keys were read a moment ago, and strangers must not make us ask all the time.
    send(&site.browser(), &idp.sign(&notice(&idp, json!({"sid": "A"})))).await.refused(400, "invalid_logout_token");
    tokio::time::sleep(std::time::Duration::from_millis(5100)).await;
    assert_eq!(send(&site.browser(), &idp.sign(&notice(&idp, json!({"sid": "A"})))).await.status, 200);
    gone(&c).await;
}

#[tokio::test]
async fn what_the_session_had_open_ends_with_it() {
    let idp = Idp::start().await;
    let site = idp.site(&[]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    root.post("/oidc-rules", json!({"group": "alpha-officers", "scope": "platform", "role": "admin"})).await.ok();
    let client = enter(&site, &idp, json!({"sid": "A"})).await;
    let id = client.get("/me").await.ok()["user"]["id"].as_str().unwrap().to_owned();
    let boss = Person { client, id, email: "sso@echoes.test".into() };
    let open = async |who: &Person| {
        site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
        let body = json!({"department_id": a.department, "reason": "the officer is away and a court waits", "minutes": 60, "step_up": site.step_up(who).await});
        who.post("/break-glass", body).await.ok()["id"].as_str().unwrap().to_owned()
    };
    let (theirs, ours) = (open(&boss).await, open(&root).await);
    boss.post("/auth/step-up", json!({})).await.ok();
    site.sql(&format!(
        "UPDATE sessions SET handover_statement = gen_random_uuid(), handover_department = '{}', handover_version = 1, handover_role = 'witness', handover_at = now() WHERE oidc_sid = 'A'",
        a.department
    ))
    .await;
    assert!(boss.get("/me").await.ok()["handover"].is_object());
    assert_eq!(send(&site.browser(), &idp.sign(&notice(&idp, json!({"sid": "A", "sub": "person-1"})))).await.status, 200);
    gone(&boss).await;
    let ended = |id: String| format!("SELECT count(*) FROM break_glass WHERE id = '{id}' AND ended_at IS NOT NULL");
    assert_eq!((site.count(&ended(theirs)).await, site.count(&ended(ours)).await), (1, 0));
    assert_eq!(site.count(&format!("SELECT count(*) FROM auth_tickets WHERE user_id = '{}'", boss.id)).await, 0);
    let noted = "SELECT count(*) FROM audit_log WHERE action IN ('handover.ended', 'break_glass.ended') AND detail LIKE '%session_ended_by_provider%'";
    assert_eq!(site.count(noted).await, 3, "the handover, and the access in both logs");
    let alerts = a.admin.get("/alerts").await.ok();
    let ends = alerts["items"].as_array().unwrap().iter().filter(|a| a["emergency"]["ended_at"].is_string()).count();
    assert_eq!(ends, 1, "{alerts}");
    let checked = site.program(&["verify-audit"], &[]).await;
    assert!(checked.0, "{}", checked.1);
}

#[tokio::test]
async fn a_sign_in_under_way_ends_too() {
    let idp = Idp::start().await;
    let site = idp.site(&[]).await;
    site.setup().await;
    // Echoes waits for its own code when the provider ends the session.
    let (mut c, r) = round_trip(&site, &idp, json!({"sid": "A", "amr": ["pwd"]})).await;
    let ticket = r.header("location").split("ticket=").nth(1).unwrap().split('&').next().unwrap().to_owned();
    c.cookie = None;
    let code = site.code_for("sso@echoes.test").await;
    assert_eq!(send(&site.browser(), &idp.sign(&notice(&idp, json!({"sid": "A"})))).await.status, 200);
    c.post("/auth/code", json!({"ticket": ticket, "code": code})).await.refused(410, "ticket_expired");
    // The notice overtakes the browser on its way back.
    for (sub, change) in [("person-1", json!({"sid": "B"})), ("person-3", json!({"sub": "person-3"}))] {
        assert_eq!(send(&site.browser(), &idp.sign(&notice(&idp, change.clone()))).await.status, 200);
        let (_, r) = round_trip(
            &site,
            &idp,
            json!({"sid": if sub == "person-1" { "B" } else { "E" }, "sub": sub, "email": format!("{sub}@echoes.test"), "iat": unix() - 1}),
        )
        .await;
        assert!(signed_in(&r).is_none() && r.header("location") == "/?signin_error=sso_expired", "{sub}: {}", r.header("location"));
    }
    // A new session at the provider is a new sign-in.
    enter(&site, &idp, json!({"sid": "F"})).await;
}

#[tokio::test]
async fn why_the_provider_turned_somebody_away_is_on_record() {
    let idp = Idp::start().await;
    let site = idp.site(&[]).await;
    let mut c = site.browser();
    let r = c.get("/auth/oidc/start").await;
    c.cookie = Some(r.header("set-cookie").split(';').next().unwrap().to_owned());
    let state = r.header("location").split("&state=").nth(1).unwrap().split('&').next().unwrap().to_owned();
    let text = "Permission%20denied%0A%1b[31m%E2%80%AE%3Cb%3E";
    let path = format!("/auth/oidc/callback?error=access_denied&error_description={text}{}&state={state}", "x".repeat(300));
    assert_eq!(c.get(&path).await.header("location"), "/?signin_error=sso_refused");
    // Somebody else's link writes no text of theirs.
    let r = site.browser().get("/auth/oidc/callback?error=call_this_number&error_description=0123&state=made-up").await;
    assert_eq!(r.header("location"), "/?signin_error=sso_refused");
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let said = site
        .text("SELECT ids::text FROM system_events WHERE event = 'provider_refused' AND message LIKE '%access_denied: Permission denied%'")
        .await;
    let said: Value = serde_json::from_str(&said).unwrap();
    let description = said["error_description"].as_str().unwrap();
    assert_eq!((said["error"].as_str(), description.chars().count()), (Some("access_denied"), 200));
    assert!(
        description.starts_with("Permission denied  [31m<b>x") && !description.chars().any(|c| c.is_control() || c == '\u{202e}'),
        "{description:?}"
    );
    assert_eq!(site.count("SELECT count(*) FROM system_events WHERE event = 'provider_refused'").await, 2);
    assert_eq!(site.count("SELECT count(*) FROM system_events WHERE message LIKE '%call_this%' OR ids::text LIKE '%call_this%'").await, 0);
}

#[tokio::test]
async fn whoever_has_just_set_up_an_app_is_asked_to_come_again() {
    let idp = Idp::start().await;
    let site = idp.site(&[("MAIL_PROVIDER", "")]).await;
    let (_, r) = round_trip(&site, &idp, json!({"amr": ["pwd"]})).await;
    assert!(signed_in(&r).is_none());
    assert_eq!(r.header("location"), "/?signin_error=sso_again");
    let again = r.header("set-cookie").split(';').next().unwrap().to_owned();
    // The provider still knows the person and would let them through without a question. So it is told to ask.
    let mut c = site.browser();
    c.cookie = Some(again.clone());
    let to = c.get("/auth/oidc/start").await.header("location").to_owned();
    assert!(to.contains("prompt=login") && to.contains("max_age=0"), "{to}");
    let (_, r) = round_trip_in(c.clone(), &idp, json!({"auth_time": unix()})).await;
    assert!(signed_in(&r).is_some(), "{}", r.header("location"));
    // Nobody goes round in circles with a provider that never says it, and nobody gets in.
    let (_, r) = round_trip_in(c, &idp, json!({"amr": ["pwd"], "auth_time": unix()})).await;
    assert!(signed_in(&r).is_none());
    assert_eq!(r.header("location"), "/?signin_error=mail_unavailable");
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert_eq!(site.count("SELECT count(*) FROM system_events WHERE message LIKE '%OIDC_MFA_AMR%'").await, 1);
}
