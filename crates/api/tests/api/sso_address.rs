//! What single sign-on may do with an e-mail address, and how its failures are written down. See CONTRACT section 31.

use crate::common::*;
use crate::sso::{Idp, round_trip, signed_in};
use serde_json::{Value, json};
use std::collections::HashMap;

/// What the page gets after the #.
fn step(r: &Reply) -> HashMap<String, String> {
    let (_, after) = r.header("location").split_once('#').unwrap_or_else(|| panic!("no second step: {}", r.header("location")));
    reqwest::Url::parse(&format!("http://x/?{after}")).unwrap().query_pairs().into_owned().collect()
}

#[tokio::test]
async fn failures_of_strangers_are_counted_and_not_written_down_one_by_one() {
    let idp = Idp::start().await;
    let site = idp.site(&[]).await;
    let one = site.browser();
    for _ in 0..300 {
        let r = one.get("/auth/oidc/callback?code=x&state=made-up").await;
        assert_eq!(r.header("location"), "/?signin_error=sso_expired");
    }
    // One visitor does not hide what happens to the others, and neither does another kind of failure.
    site.browser().get("/auth/oidc/callback?code=x&state=made-up").await;
    round_trip(&site, &idp, json!({"exp": 1000})).await;
    echoes_api::auth::write_counts(&site.state).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let lines = site.count("SELECT count(*) FROM system_events WHERE event = 'sign_in_failed'").await;
    assert!((12..=13).contains(&lines), "{lines}");
    let counted: Value =
        serde_json::from_str(&site.text("SELECT ids::text FROM system_events WHERE event = 'failures_counted'").await).unwrap();
    assert_eq!(counted["count"].as_i64().unwrap() + lines, 302, "none is lost");
    // Nothing more is said while nothing happens.
    echoes_api::auth::write_counts(&site.state).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert_eq!(site.count("SELECT count(*) FROM system_events WHERE event = 'failures_counted'").await, 1);
}

#[tokio::test]
async fn an_address_that_nobody_confirmed_opens_no_account() {
    let idp = Idp::start().await;
    let site = idp.site(&[("OIDC_LINK_BY_EMAIL", "true")]).await;
    let root = site.setup().await;
    for (claim, sub) in [(json!(false), "a"), (Value::Null, "b"), (json!("false"), "c")] {
        for email in ["victim@echoes.test", root.email.as_str()] {
            let (_, r) = round_trip(&site, &idp, json!({"sub": sub, "email": email, "email_verified": claim})).await;
            assert!(signed_in(&r).is_none());
            assert_eq!(r.header("location"), "/?signin_error=sso_email_unverified");
        }
    }
    assert_eq!(site.count("SELECT count(*) FROM users").await, 1);
    // An account that is known by its issuer and subject keeps working, whatever the provider says of the address.
    let (_, r) = round_trip(&site, &idp, json!({})).await;
    assert!(signed_in(&r).is_some());
    let (mut c, r) = round_trip(&site, &idp, json!({"email_verified": false, "email": "victim@echoes.test"})).await;
    c.cookie = Some(signed_in(&r).expect("signed in"));
    assert_eq!(c.get("/me").await.ok()["user"]["email"], "sso@echoes.test", "and does not get another address");
}

#[tokio::test]
async fn nobody_gives_rights_to_an_address_that_is_not_shown_to_be_theirs() {
    let idp = Idp::start().await;
    let site = idp.site(&[]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (_, r) = round_trip(&site, &idp, json!({})).await;
    assert!(signed_in(&r).is_some());
    let id = site.text("SELECT id::text FROM users WHERE email = 'sso@echoes.test'").await;
    let shown = async || {
        let all = root.get("/users").await.ok();
        all["items"].as_array().unwrap().iter().find(|u| u["id"] == id).unwrap().clone()
    };
    // As an account from before this was looked at.
    site.sql(&format!("UPDATE users SET email_unverified = true WHERE id = '{id}'")).await;
    assert_eq!(shown().await["email_unverified"], true);
    let grants = a.admin.get(&format!("/grants?scope=department&id={}", a.department)).await.ok()["items"].clone();
    assert!(grants.as_array().unwrap().iter().all(|g| g["user"]["email_unverified"] == (g["user"]["id"] == id.as_str())), "{grants}");
    let grant = |who: &str, value: &str| json!({who: value, "scope": "department", "scope_id": a.department, "role": "viewer"});
    a.admin.post("/grants", grant("user_id", &id)).await.refused(409, "email_unverified");
    // By address a department is told nothing, and the offer waits until the address is shown to be theirs.
    let offer = a.admin.post("/grants", grant("email", "sso@echoes.test")).await.ok();
    assert_eq!((&offer["pending"], &offer["user"]["id"]), (&json!(true), &Value::Null));
    assert_eq!(site.count(&format!("SELECT count(*) FROM grants WHERE user_id = '{id}'")).await, 0);
    // A code sent to the address shows it.
    let (mut c, r) = round_trip(&site, &idp, json!({"amr": ["pwd"], "email_verified": false})).await;
    c.sign_in(json!({"ticket": step(&r)["ticket"], "code": site.code_for("sso@echoes.test").await})).await;
    assert_eq!(shown().await["email_unverified"], false);
    assert_eq!(c.get("/me").await.ok()["grants"][0]["role"], "viewer");
    assert_eq!(a.admin.post("/grants", grant("email", "sso@echoes.test")).await.ok()["user"]["id"], id.as_str());
}

#[tokio::test]
async fn an_address_alone_never_connects_an_account() {
    let idp = Idp::start().await;
    let site = idp.site(&[("OIDC_LINK_BY_EMAIL", "true")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let rule = json!({"group": "alpha-officers", "scope": "department", "scope_id": a.department, "role": "operator"});
    a.admin.post("/oidc-rules", rule).await.ok();
    let mina = site.person(&root, "mina").await;
    let linked = async || site.text(&format!("SELECT coalesce(oidc_subject, '-') FROM users WHERE id = '{}'", mina.id)).await;
    // The provider says that the address is confirmed and that it asked for a second step. That is its word only.
    let change = json!({"sub": "person-9", "email": mina.email});
    let (mut c, r) = round_trip(&site, &idp, change.clone()).await;
    assert!(signed_in(&r).is_none());
    let asked = step(&r);
    assert_eq!((asked["next"].as_str(), linked().await.as_str()), ("email_code", "-"));
    assert_eq!(mina.get("/me").await.ok()["grants"], json!([]), "nor do the groups count yet");
    let code = site.code_for(&mina.email).await;
    let wrong = format!("{:06}", (code.parse::<u32>().unwrap() + 1) % 1_000_000);
    c.post("/auth/code", json!({"ticket": asked["ticket"], "code": wrong})).await.refused(400, "invalid_code");
    assert_eq!(linked().await, "-");
    c.sign_in(json!({"ticket": asked["ticket"], "code": code})).await;
    assert_eq!(linked().await, "person-9");
    let me = c.get("/me").await.ok();
    assert_eq!((&me["user"]["id"], &me["grants"][0]["role"]), (&json!(mina.id), &json!("operator")));
    let entry: Value = serde_json::from_str(&site.text("SELECT detail FROM audit_log WHERE action = 'user.linked_sso'").await).unwrap();
    assert_eq!(entry, json!({"matched_by": "email", "second_step": "email"}));
    // From now on the subject is what counts. Another subject with the address gets nothing.
    let (_, r) = round_trip(&site, &idp, change).await;
    assert!(signed_in(&r).is_some());
    let (_, r) = round_trip(&site, &idp, json!({"sub": "person-10", "email": mina.email})).await;
    assert_eq!(r.header("location"), "/?signin_error=sso_email_taken");
}
