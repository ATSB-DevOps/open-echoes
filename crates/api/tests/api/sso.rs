//! Single sign-on against a small identity provider that signs with ES256.

use crate::common::*;
use axum::extract::{Form, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub struct Idp {
    pub url: String,
    /// The key it signs with, and its name.
    key: Mutex<(String, EcdsaKeyPair)>,
    /// What the next token says, and the form of the last token request.
    pub claims: Mutex<Value>,
    form: Mutex<HashMap<String, String>>,
}
fn new_key(name: &str) -> (String, EcdsaKeyPair) {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    (name.into(), EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap())
}
impl Idp {
    pub fn sign(&self, claims: &Value) -> String {
        let key = self.key.lock().unwrap();
        let body = format!("{}.{}", B64.encode(json!({"alg": "ES256", "kid": key.0}).to_string()), B64.encode(claims.to_string()));
        let signature = key.1.sign(&SystemRandom::new(), body.as_bytes()).unwrap();
        format!("{body}.{}", B64.encode(signature.as_ref()))
    }
    /// From now on it signs with another key.
    pub fn change_key(&self, name: &str) {
        *self.key.lock().unwrap() = new_key(name);
    }
    pub async fn site(&self, vars: &[(&str, &str)]) -> Site {
        let issuer = format!("{}/app/", self.url);
        let own = [("OIDC_ISSUER", issuer.as_str()), ("OIDC_CLIENT_ID", "echoes"), ("OIDC_CLIENT_SECRET", "secret")];
        Site::with(&[&own[..], vars].concat()).await
    }
    pub async fn start() -> Arc<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let idp = Arc::new(Idp {
            url: format!("http://{}", listener.local_addr().unwrap()),
            key: Mutex::new(new_key("k")),
            claims: Default::default(),
            form: Default::default(),
        });
        let app = Router::new()
            .route("/app/.well-known/openid-configuration", get(|State(i): State<Arc<Idp>>| async move {
                Json(json!({"issuer": format!("{}/app/", i.url), "authorization_endpoint": format!("{}/authorize", i.url), "token_endpoint": format!("{}/token", i.url), "jwks_uri": format!("{}/jwks", i.url)}))
            }))
            .route("/jwks", get(|State(i): State<Arc<Idp>>| async move {
                let key = i.key.lock().unwrap();
                let point = key.1.public_key().as_ref().to_vec();
                Json(json!({"keys": [{"kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig", "kid": key.0, "x": B64.encode(&point[1..33]), "y": B64.encode(&point[33..])}]}))
            }))
            .route("/token", post(|State(i): State<Arc<Idp>>, Form(form): Form<HashMap<String, String>>| async move {
                *i.form.lock().unwrap() = form;
                let token = i.sign(&i.claims.lock().unwrap());
                Json(json!({"id_token": token, "access_token": "x", "token_type": "Bearer"}))
            }))
            .with_state(idp.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        idp
    }
}

/// The session cookie of an answer, if it signs in.
pub fn signed_in(r: &Reply) -> Option<String> {
    let cookies = r.headers.get_all("set-cookie").iter().filter_map(|v| v.to_str().ok());
    cookies.filter(|v| v.starts_with("echoes_session=") && !v.contains("Max-Age=0")).map(|v| v.split(';').next().unwrap().to_owned()).next()
}

/// Goes to the provider and comes back. Returns the answer of the callback.
pub async fn round_trip(site: &Site, idp: &Idp, change: Value) -> (Client, Reply) {
    round_trip_in(site.browser(), idp, change).await
}
/// In a browser that may have cookies already.
pub async fn round_trip_in(mut c: Client, idp: &Idp, change: Value) -> (Client, Reply) {
    let r = c.get("/auth/oidc/start").await;
    assert!(r.status == 302 || r.status == 303);
    let flow = r.header("set-cookie").split(';').next().unwrap().to_owned();
    c.cookie = Some(c.cookie.map_or(flow.clone(), |c| format!("{c}; {flow}")));
    let to = reqwest::Url::parse(r.header("location")).unwrap();
    let q: HashMap<String, String> = to.query_pairs().into_owned().collect();
    assert_eq!(
        (q["code_challenge_method"].as_str(), q["redirect_uri"].as_str()),
        ("S256", "https://echoes.test/api/v1/auth/oidc/callback")
    );
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let mut claims = json!({"iss": format!("{}/app/", idp.url), "aud": "echoes", "sub": "person-1", "email": "sso@echoes.test", "email_verified": true, "name": "Siti", "iat": now, "exp": now + 300,
        "nonce": q["nonce"], "amr": ["pwd", "mfa"], "groups": ["alpha-officers"]});
    for (k, v) in change.as_object().unwrap() {
        claims[k] = v.clone();
    }
    *idp.claims.lock().unwrap() = claims;
    let r = c.get(&format!("/auth/oidc/callback?code=abc&state={}", q["state"])).await;
    let form = idp.form.lock().unwrap().clone();
    if let Some(verifier) = form.get("code_verifier") {
        assert_eq!(B64.encode(echoes_api::crypto::sha256(verifier.as_bytes())), q["code_challenge"]);
    }
    (c, r)
}

#[tokio::test]
async fn groups_become_grants_and_mfa_is_never_assumed() {
    let idp = Idp::start().await;
    let issuer = format!("{}/app/", idp.url);
    let site = Site::with(&[("OIDC_ISSUER", &issuer), ("OIDC_CLIENT_ID", "echoes"), ("OIDC_CLIENT_SECRET", "secret")]).await;
    let root = site.setup().await;
    let d = root.post("/departments", json!({"name": "Alpha"})).await.ok()["id"].clone();
    // Root is also the first administrator of this department, so the rule needs nobody else.
    root.post("/grants", json!({"user_id": root.id, "scope": "department", "scope_id": d, "role": "admin"})).await.ok();
    root.post("/oidc-rules", json!({"group": "alpha-officers", "scope": "department", "scope_id": d, "role": "operator"})).await.ok();
    let (mut c, r) = round_trip(&site, &idp, json!({})).await;
    c.cookie = Some(signed_in(&r).expect("signed in"));
    let me = c.get("/me").await.ok();
    assert_eq!(
        (me["sso"].clone(), me["grants"][0]["role"].as_str(), me["grants"][0]["department_id"].clone()),
        (json!(true), Some("operator"), d.clone())
    );
    let grants = root.get(&format!("/grants?scope=department&id={}", d.as_str().unwrap())).await.ok();
    let grant = grants["items"].as_array().unwrap().iter().find(|g| g["source"] == "oidc").unwrap()["id"].as_str().unwrap().to_owned();
    assert_eq!(root.delete(&format!("/grants/{grant}")).await.status, 409);
    // No MFA at the provider: Echoes asks for its own code, and nothing is open before that.
    let (_, r) = round_trip(&site, &idp, json!({"amr": ["pwd"], "groups": []})).await;
    assert!(signed_in(&r).is_none());
    assert!(r.header("location").starts_with("/#next=email_code&ticket="), "{}", r.header("location"));
    // The groups are gone, so the grants are too.
    assert_eq!(c.get("/me").await.ok()["grants"], json!([]));
    for (what, change) in [
        ("another nonce", json!({"nonce": "x"})),
        ("another audience", json!({"aud": "other"})),
        ("too old", json!({"exp": 1000})),
        // An address of a local account does not open that account.
        ("someone's address", json!({"sub": "person-2", "email": root.email})),
    ] {
        let (_, r) = round_trip(&site, &idp, change).await;
        assert!(signed_in(&r).is_none() && r.header("location").starts_with("/?signin_error="), "{what}: {}", r.header("location"));
    }
    // The answer must come back to the browser that asked.
    let other = site.browser();
    let r = other.get("/auth/oidc/callback?code=abc&state=made-up").await;
    assert!(r.header("location").contains("signin_error=sso_expired"));
}

#[tokio::test]
async fn with_single_sign_on_local_passwords_need_permission() {
    let idp = Idp::start().await;
    let issuer = format!("{}/app/", idp.url);
    let site = Site::with(&[("OIDC_ISSUER", &issuer), ("OIDC_CLIENT_ID", "echoes"), ("OIDC_CLIENT_SECRET", "secret")]).await;
    let root = site.setup().await;
    let v = root.post("/users", json!({"email": "amir@echoes.test", "display_name": "Amir", "local_allowed": true})).await.ok();
    let link = root.post(&format!("/users/{}/invite", v["id"].as_str().unwrap()), json!({})).await.ok();
    let c = site.browser();
    let token = site.invited(&link, "amir@echoes.test").await;
    c.post("/auth/invite/accept", json!({"token": token, "password": PASSWORD})).await.ok();
    let login = json!({"email": "amir@echoes.test", "password": PASSWORD});
    c.post("/auth/login", login.clone()).await.ok();
    root.patch(&format!("/users/{}", v["id"].as_str().unwrap()), json!({"local_allowed": false})).await.ok();
    assert!(c.post("/auth/login", login).await.status >= 400);
    // The first administrator is allowed from the start, so nobody is locked out.
    c.post("/auth/login", json!({"email": root.email, "password": PASSWORD})).await.ok();
}

#[tokio::test]
async fn a_group_rule_into_a_department_waits_for_that_department() {
    let idp = Idp::start().await;
    let issuer = format!("{}/app/", idp.url);
    let site = Site::with(&[("OIDC_ISSUER", &issuer), ("OIDC_CLIENT_ID", "echoes"), ("OIDC_CLIENT_SECRET", "secret")]).await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let rule = json!({"group": "alpha-officers", "scope": "department", "scope_id": a.department, "role": "admin"});
    let made = root.post("/oidc-rules", rule).await.ok();
    let path = format!("/oidc-rules/{}", made["id"].as_str().unwrap());
    // The platform administrator controls the provider's groups, so this alone must open nothing.
    let (mut c, r) = round_trip(&site, &idp, json!({})).await;
    c.cookie = Some(signed_in(&r).expect("signed in"));
    c.get(&format!("/items/{item}")).await.refused(404, "not_found");
    assert_eq!(made["state"], "pending");
    root.post(&format!("{path}/approve"), json!({})).await.refused(403, "department_admin_only");
    b.admin.post(&format!("{path}/approve"), json!({})).await.refused(404, "not_found");
    b.admin.delete(&path).await.refused(404, "not_found");
    assert_eq!(b.admin.get("/oidc-rules").await.ok()["items"], json!([]));
    a.viewer.get("/oidc-rules").await.refused(403, "forbidden");
    assert_eq!(a.admin.get("/oidc-rules").await.ok()["items"][0]["state"], "pending");
    assert_eq!(a.admin.post(&format!("{path}/approve"), json!({})).await.ok()["state"], "active");
    let (mut c, r) = round_trip(&site, &idp, json!({})).await;
    c.cookie = Some(signed_in(&r).expect("signed in"));
    c.get(&format!("/items/{item}")).await.ok();
    let grants = a.admin.get(&format!("/grants?scope=department&id={}", a.department)).await.ok();
    let named = grants["items"].as_array().unwrap().iter().find(|g| g["source"] == "oidc").unwrap().clone();
    assert_eq!(named["rule"], "alpha-officers");
    // The date tells since when someone has had access, so signing in again leaves it.
    let (_, r) = round_trip(&site, &idp, json!({})).await;
    assert!(signed_in(&r).is_some());
    let grants = a.admin.get(&format!("/grants?scope=department&id={}", a.department)).await.ok();
    assert!(grants["items"].as_array().unwrap().contains(&named));
    // A department's own rule works at once; removing a rule takes the access with it.
    let own = json!({"group": "alpha-officers", "scope": "workspace", "scope_id": a.workspace, "role": "viewer"});
    assert_eq!(a.admin.post("/oidc-rules", own.clone()).await.ok()["state"], "active");
    b.admin.post("/oidc-rules", own).await.refused(404, "not_found");
    assert_eq!(a.admin.delete(&path).await.status, 204);
    c.get(&format!("/items/{item}")).await.refused(404, "not_found");
    assert_eq!(site.count(&format!("SELECT count(*) FROM audit_log WHERE chain = '{}' AND action IN ('oidc_rule.added', 'oidc_rule.approved', 'oidc_rule.removed')", a.department)).await, 4);
}

#[tokio::test]
async fn the_authenticator_rule_holds_on_every_way_in() {
    let idp = Idp::start().await;
    let issuer = format!("{}/app/", idp.url);
    let site = Site::with(&[("OIDC_ISSUER", &issuer), ("OIDC_CLIENT_ID", "echoes"), ("OIDC_CLIENT_SECRET", "secret")]).await;
    let root = site.setup().await;
    root.post("/oidc-rules", json!({"group": "alpha-officers", "scope": "platform", "role": "admin"})).await.ok();
    site.sql(
        "INSERT INTO settings (key, value) VALUES ('sign_in', '{\"local_login\": \"all\", \"require_totp_for_platform_admins\": true}')",
    )
    .await;
    // The provider says that it asked for a second step. The rule still wants an authenticator app of Echoes.
    let (mut c, r) = round_trip(&site, &idp, json!({})).await;
    c.cookie = Some(signed_in(&r).expect("signed in"));
    let me = c.get("/me").await.ok();
    assert_eq!((me["totp_required"].clone(), me["grants"].clone()), (json!(true), json!([])));
    c.get("/users").await.refused(403, "forbidden");
    // Once there is an app, single sign-on asks for it too.
    // Nobody turns the rule on who could then not get in, however they sign in.
    let rule = json!({"require_totp_for_platform_admins": true});
    site.sql("UPDATE settings SET value = '{\"local_login\": \"all\"}' WHERE key = 'sign_in'").await;
    c.patch("/settings/sign-in", rule).await.refused(409, "would_lock_out");
    site.sql("UPDATE settings SET value = '{\"local_login\": \"all\", \"require_totp_for_platform_admins\": true}' WHERE key = 'sign_in'")
        .await;
    let secret = c.post("/me/mfa/totp/begin", json!({})).await.ok()["totp_secret"].as_str().unwrap().to_owned();
    let step = c.post("/auth/step-up", json!({})).await.ok();
    let code = site.code_for("sso@echoes.test").await;
    let change = json!({"method": "totp", "code": totp(&secret, 0), "step_up": {"ticket": step["ticket"], "code": code}});
    assert_eq!(c.put("/me/mfa", change).await.status, 204);
    c.get("/users").await.ok();
    let (_, r) = round_trip(&site, &idp, json!({})).await;
    assert!(signed_in(&r).is_none());
    let to = reqwest::Url::parse(&format!("http://x{}", r.header("location"))).unwrap();
    let asked: HashMap<String, String> =
        reqwest::Url::parse(&format!("http://x/?{}", to.fragment().unwrap())).unwrap().query_pairs().into_owned().collect();
    assert_eq!(asked["next"], "totp");
    let mut c = site.browser();
    c.sign_in(json!({"ticket": asked["ticket"], "code": totp(&secret, 1)})).await;
    c.get("/users").await.ok();
}

/// The provider still knows the officer after an hour or a day. Whoever holds the device must not come in that way.
#[tokio::test]
async fn a_witness_does_not_take_the_device_through_the_provider() {
    let idp = Idp::start().await;
    let issuer = format!("{}/app/", idp.url);
    let site = Site::with(&[("OIDC_ISSUER", &issuer), ("OIDC_CLIENT_ID", "echoes"), ("OIDC_CLIENT_SECRET", "secret")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.admin
        .post("/oidc-rules", json!({"group": "alpha-officers", "scope": "department", "scope_id": a.department, "role": "operator"}))
        .await
        .ok();
    let (mut c, r) = round_trip(&site, &idp, json!({})).await;
    c.cookie = Some(signed_in(&r).expect("signed in"));
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    c.get(&path).await.ok();
    // What the handover itself needs is tested in handover.rs.
    let hand_over = async |cookie: &str| {
        let n = site
            .sql(&format!(
                "UPDATE sessions SET handover_statement = gen_random_uuid(), handover_department = '{}', handover_version = 1, handover_role = 'witness',
                   handover_at = now() WHERE token_hash = '\\x{}'",
                a.department,
                data_encoding::HEXLOWER.encode(&echoes_api::crypto::token_hash(cookie.split_once('=').unwrap().1))
            ))
            .await;
        assert_eq!(n, 1);
    };
    let session = c.cookie.clone().unwrap();
    hand_over(&session).await;
    assert_eq!(c.get("/me").await.ok()["handover"]["ends_with"], "sso");
    c.post("/me/handover/end", json!({"password": PASSWORD})).await.refused(409, "no_password");
    // From here a device goes to the provider and comes back with what the provider says.
    let through = async |cookie: Option<&str>, path: &str, change: Value| {
        let mut b = site.browser();
        b.cookie = cookie.map(str::to_owned);
        let r = b.get(path).await;
        let to = reqwest::Url::parse(r.header("location")).unwrap();
        let q: HashMap<String, String> = to.query_pairs().into_owned().collect();
        let flow = r.header("set-cookie").split(';').next().unwrap().to_owned();
        b.cookie = Some(cookie.map_or(flow.clone(), |c| format!("{c}; {flow}")));
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let mut claims = json!({"iss": issuer, "aud": "echoes", "sub": "person-1", "email": "sso@echoes.test", "email_verified": true, "name": "Siti", "iat": now, "exp": now + 300,
            "nonce": q["nonce"], "amr": ["pwd", "mfa"], "groups": ["alpha-officers"]});
        for (k, v) in change.as_object().unwrap() {
            claims[k] = v.clone();
        }
        *idp.claims.lock().unwrap() = claims;
        let r = b.get(&format!("/auth/oidc/callback?code=abc&state={}", q["state"])).await;
        (q, r)
    };
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let start = "/auth/oidc/start";
    // The provider is asked to ask, and an answer that does not say so is not enough.
    for (what, claim) in [("silent", json!({})), ("an old sign-in", json!({"auth_time": now - 3600}))] {
        let (q, r) = through(Some(&session), start, claim).await;
        assert_eq!((q["prompt"].as_str(), q["max_age"].as_str()), ("login", "0"), "{what}");
        assert!(signed_in(&r).is_none() && r.header("location") == "/?signin_error=sso_not_fresh", "{what}: {}", r.header("location"));
    }
    // Without the cookie of Echoes, as in a private window, it is the same person at the same provider.
    for claim in [json!({}), json!({"auth_time": now - 3600})] {
        let (q, r) = through(None, start, claim).await;
        assert!(!q.contains_key("prompt") && signed_in(&r).is_none());
        assert_eq!(r.header("location"), "/api/v1/auth/oidc/start?fresh=true");
    }
    let (_, r) = through(None, "/auth/oidc/start?fresh=true", json!({"auth_time": now - 3600})).await;
    assert_eq!(r.header("location"), "/?signin_error=sso_not_fresh");
    assert!(c.get("/me").await.ok()["handover"].is_object());
    // The officer signs in anew.
    let (_, r) = through(Some(&session), start, json!({"auth_time": now})).await;
    let mut back = site.browser();
    back.cookie = Some(signed_in(&r).expect("signed in"));
    back.get(&path).await.ok();
    c.get("/me").await.refused(401, "unauthenticated");
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'handover.ended' AND detail LIKE '%sign_in%'").await, 1);
    // With no device out, nobody is asked twice.
    let (_, r) = through(None, start, json!({})).await;
    assert!(signed_in(&r).is_some());
}
