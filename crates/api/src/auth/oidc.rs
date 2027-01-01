//! Sign-in through an OpenID Connect provider (Authentik): code flow with PKCE, state and nonce.
//!
//! The provider's word on MFA is checked by a configured rule. Without it Echoes asks for its own
//! second step. Accounts are identified by issuer and subject, never by e-mail alone.

use super::{Link, Origin, Purpose, User};
use crate::config::OidcConfig;
use crate::crypto::{new_token, same_secret, sha256, token_hash};
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::handover;
use crate::state::AppState;
use crate::util::foreign_text;
use anyhow::{Context, anyhow};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ring::signature::{self, UnparsedPublicKey};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use uuid::Uuid;

pub const FLOW_COOKIE: &str = "echoes_oidc";

/// What discovery told us, with the keys that sign id tokens.
pub struct Provider {
    authorize: String,
    token: String,
    jwks_uri: String,
    pub(super) keys: Vec<Value>,
}

/// The last answer of the provider. Whoever only reads it never waits for a request that is under way.
#[derive(Default)]
pub struct Known {
    provider: RwLock<Option<(Instant, Arc<Provider>)>>,
    /// Held while the provider is asked. When that last failed.
    failed: tokio::sync::Mutex<Option<Instant>>,
}
/// How long the keys are used before they are read again.
const KEEP: Duration = Duration::from_secs(3600);
/// Anybody can send a token that names a key nobody knows, so the provider is asked again at most this often.
const PAUSE: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
}

/// A server-to-server request, sent through the back channel when one is configured.
fn request(state: &AppState, cfg: &OidcConfig, method: reqwest::Method, url: &str) -> Result<reqwest::RequestBuilder> {
    let parsed = reqwest::Url::parse(url).context("OIDC address is not a URL")?;
    let issuer = reqwest::Url::parse(&cfg.issuer).context("OIDC_ISSUER is not a URL")?;
    let Some(back) = cfg.backchannel.as_deref().filter(|_| parsed.origin() == issuer.origin()) else {
        return Ok(state.http.request(method, parsed).timeout(Duration::from_secs(15)));
    };
    let query = parsed.query().map(|q| format!("?{q}")).unwrap_or_default();
    let host = match (parsed.host_str(), parsed.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_owned(),
        _ => return Err(anyhow!("OIDC_ISSUER has no host").into()),
    };
    Ok(state
        .http
        .request(method, format!("{back}{}{query}", parsed.path()))
        .timeout(Duration::from_secs(15))
        .header("host", host)
        .header("x-forwarded-proto", "https"))
}

async fn fetch_json(req: reqwest::RequestBuilder) -> Result<Value> {
    let response = req.send().await.map_err(|e| anyhow!(e.without_url()))?;
    if !response.status().is_success() {
        return Err(anyhow!("identity provider answered {}", response.status()).into());
    }
    Ok(response.json().await.map_err(|e| anyhow!(e.without_url()))?)
}

/// `refresh` when a token names a key that is not known.
pub(super) async fn provider(state: &AppState, cfg: &OidcConfig, refresh: bool) -> Result<Arc<Provider>> {
    let limit = if refresh { PAUSE } else { KEEP };
    let known = || {
        let slot = state.oidc.provider.read().ok()?;
        slot.as_ref().filter(|(at, _)| at.elapsed() < limit).map(|(_, p)| p.clone())
    };
    if let Some(p) = known() {
        return Ok(p);
    }
    let mut failed = state.oidc.failed.lock().await;
    // Somebody else may have asked in the meantime.
    if let Some(p) = known() {
        return Ok(p);
    }
    if failed.is_some_and(|at| at.elapsed() < PAUSE) {
        return Err(anyhow!("the identity provider could not be reached a moment ago").into());
    }
    *failed = Some(Instant::now());
    let p = Arc::new(discover(state, cfg).await?);
    *failed = None;
    if let Ok(mut slot) = state.oidc.provider.write() {
        *slot = Some((Instant::now(), p.clone()));
    }
    Ok(p)
}
async fn discover(state: &AppState, cfg: &OidcConfig) -> Result<Provider> {
    let url = format!("{}/.well-known/openid-configuration", cfg.issuer.trim_end_matches('/'));
    let d: Discovery = serde_json::from_value(fetch_json(request(state, cfg, reqwest::Method::GET, &url)?).await?)?;
    if d.issuer != cfg.issuer {
        return Err(anyhow!("the identity provider names a different issuer than OIDC_ISSUER").into());
    }
    let keys = fetch_json(request(state, cfg, reqwest::Method::GET, &d.jwks_uri)?).await?;
    let p = Provider {
        authorize: d.authorization_endpoint,
        token: d.token_endpoint,
        jwks_uri: d.jwks_uri,
        keys: keys["keys"].as_array().cloned().unwrap_or_default(),
    };
    tracing::debug!(jwks = %p.jwks_uri, keys = p.keys.len(), "identity provider discovered");
    Ok(p)
}

fn redirect_uri(state: &AppState) -> String {
    format!("{}/api/v1/auth/oidc/callback", state.cfg.public_url)
}

/// Returns the provider address to go to and the cookie that ties the flow to this browser. `fresh` asks the provider to
/// let nobody in without signing in anew.
pub async fn begin(state: &AppState, fresh: bool) -> Result<(String, String)> {
    let cfg = state.cfg.oidc.clone().ok_or_else(AppError::not_found)?;
    let p = provider(state, &cfg, false).await?;
    let (flow_state, state_hash) = new_token();
    let (binding, binding_hash) = new_token();
    let (nonce, _) = new_token();
    let (verifier, _) = new_token();
    sqlx::query("DELETE FROM oidc_flows WHERE expires_at < now()").execute(&state.db).await?;
    sqlx::query("INSERT INTO oidc_flows (state_hash, binding_hash, nonce, verifier, expires_at, fresh_after) VALUES ($1,$2,$3,$4, now() + interval '10 minutes', CASE WHEN $5 THEN now() END)")
        .bind(state_hash)
        .bind(binding_hash)
        .bind(&nonce)
        .bind(&verifier)
        .bind(fresh)
        .execute(&state.db)
        .await?;
    let mut url = reqwest::Url::parse(&p.authorize).context("authorization endpoint is not a URL")?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", &redirect_uri(state))
        .append_pair("scope", "openid email profile")
        .append_pair("state", &flow_state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &B64.encode(sha256(verifier.as_bytes())))
        .append_pair("code_challenge_method", "S256");
    if fresh {
        url.query_pairs_mut().append_pair("prompt", "login").append_pair("max_age", "0");
    }
    let secure = if state.cfg.secure_cookies() { "; Secure" } else { "" };
    let cookie = format!("{FLOW_COOKIE}={binding}; Path=/api/v1/auth/oidc; HttpOnly; SameSite=Lax; Max-Age=600{secure}");
    Ok((url.into(), cookie))
}

pub struct Identity {
    origin: Origin,
    email: String,
    name: String,
    groups: Vec<String>,
    mfa: bool,
    /// When the person last signed in at the provider.
    auth_time: Option<i64>,
    /// The provider says that the address is theirs.
    verified: bool,
}

fn decode(part: &str) -> Result<Vec<u8>> {
    Ok(B64.decode(part).map_err(|_| anyhow!("token is not base64url"))?)
}

/// Checks one signature with a JWK. Only asymmetric algorithms are known, so "none" and HMAC never pass.
fn signature_ok(alg: &str, key: &Value, message: &[u8], sig: &[u8]) -> Result<bool> {
    let part = |name: &str| decode(key[name].as_str().unwrap_or(""));
    Ok(match (alg, key["kty"].as_str()) {
        ("RS256", Some("RSA")) => signature::RsaPublicKeyComponents { n: part("n")?, e: part("e")? }
            .verify(&signature::RSA_PKCS1_2048_8192_SHA256, message, sig)
            .is_ok(),
        ("ES256", Some("EC")) if key["crv"] == "P-256" => {
            let point = [vec![4u8], part("x")?, part("y")?].concat();
            UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, point).verify(message, sig).is_ok()
        }
        ("EdDSA", Some("OKP")) if key["crv"] == "Ed25519" => {
            UnparsedPublicKey::new(&signature::ED25519, part("x")?).verify(message, sig).is_ok()
        }
        _ => false,
    })
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
        _ => vec![],
    }
}

pub(super) fn bad(what: &str) -> AppError {
    anyhow!("token refused: {what}").into()
}
/// What a token of the provider says, once its signature, issuer, audience and times are checked. None when it is signed with
/// a key that is not known. `unix` is the current time.
pub(super) fn claims(cfg: &OidcConfig, keys: &[Value], token: &str, unix: i64) -> Result<Option<Value>> {
    let parts: Vec<&str> = token.split('.').collect();
    let [head, body, sig] = parts[..] else {
        return Err(bad("not a signed token"));
    };
    let header: Value = serde_json::from_slice(&decode(head)?)?;
    let alg = header["alg"].as_str().unwrap_or("");
    let kid = header["kid"].as_str();
    // An extension that has to be understood, and none is.
    if !header["crit"].is_null() {
        return Err(bad("extension"));
    }
    let message = format!("{head}.{body}");
    let sig = decode(sig)?;
    let mut known_key = false;
    let mut signed = false;
    for key in keys.iter().filter(|k| kid.is_none() || k["kid"].as_str() == kid) {
        if key["use"].as_str().is_some_and(|u| u != "sig") {
            continue;
        }
        known_key = true;
        signed |= signature_ok(alg, key, message.as_bytes(), &sig).unwrap_or(false);
    }
    if !known_key {
        return Ok(None);
    }
    if !signed {
        return Err(bad("signature"));
    }
    let c: Value = serde_json::from_slice(&decode(body)?)?;
    if c["iss"].as_str() != Some(cfg.issuer.as_str()) {
        return Err(bad("issuer"));
    }
    let audience = strings(&c["aud"]);
    if !audience.contains(&cfg.client_id) || (audience.len() > 1 && c["azp"].as_str() != Some(cfg.client_id.as_str())) {
        return Err(bad("audience"));
    }
    if c["exp"].as_i64().is_none_or(|e| e < unix - 60) || c["iat"].as_i64().is_none_or(|i| i > unix + 60) {
        return Err(bad("time"));
    }
    Ok(Some(c))
}

/// Validates an id token.
fn check_token(cfg: &OidcConfig, keys: &[Value], token: &str, nonce: &str, unix: i64) -> Result<Option<Identity>> {
    let Some(c) = claims(cfg, keys, token, unix)? else {
        return Ok(None);
    };
    if !c["nonce"].as_str().is_some_and(|n| same_secret(n, nonce)) {
        return Err(bad("nonce"));
    }
    let subject = c["sub"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| bad("subject"))?.to_owned();
    let email = super::clean_email(c["email"].as_str().unwrap_or("")).map_err(|_| bad("no e-mail address"))?;
    let name = c["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(&email).chars().take(120).collect();
    let amr = strings(&c["amr"]);
    let acr = c["acr"].as_str().unwrap_or("");
    let mfa = cfg.mfa_amr.iter().any(|a| amr.contains(a)) || cfg.mfa_acr.iter().any(|a| a == acr);
    let sid = c["sid"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    // Some providers send it as text.
    let verified = c["email_verified"] == true || c["email_verified"] == "true";
    let origin = Origin { subject, sid, issued_at: c["iat"].as_i64().unwrap_or(unix) };
    Ok(Some(Identity { origin, email, name, groups: strings(&c["groups"]), mfa, auth_time: c["auth_time"].as_i64(), verified }))
}

pub enum Outcome {
    /// Signed in, second factor proved by the provider.
    Ready(User, Origin),
    /// Echoes asks for its own second step.
    Step(Value),
    /// The person has handed a device to a witness and has not signed in at the provider since. The provider has to ask.
    Again,
}

/// Finishes the flow: exchanges the code, checks the token, finds or makes the account, syncs groups.
/// `handed_over` says that this browser is in a witness's hands: then only a sign-in made for this flow counts.
pub async fn finish(state: &AppState, code: &str, flow_state: &str, binding: &str, handed_over: bool) -> Result<Outcome> {
    let cfg = state.cfg.oidc.clone().ok_or_else(AppError::not_found)?;
    let stale = || AppError::bad("sso_expired", "The sign-in took too long. Please try again.");
    let flow: Option<(String, String, Option<OffsetDateTime>)> = sqlx::query_as(
        "DELETE FROM oidc_flows WHERE state_hash = $1 AND binding_hash = $2 AND expires_at > now() RETURNING nonce, verifier, fresh_after",
    )
    .bind(token_hash(flow_state))
    .bind(token_hash(binding))
    .fetch_optional(&state.db)
    .await?;
    let (nonce, verifier, after) = flow.ok_or_else(stale)?;
    if handed_over && after.is_none() {
        return Ok(Outcome::Again);
    }
    let p = provider(state, &cfg, false).await?;
    let redirect = redirect_uri(state);
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect.as_str()),
        ("client_id", cfg.client_id.as_str()),
        ("client_secret", cfg.client_secret.as_str()),
        ("code_verifier", verifier.as_str()),
    ];
    let answer = fetch_json(request(state, &cfg, reqwest::Method::POST, &p.token)?.form(&form)).await?;
    let token = answer["id_token"].as_str().ok_or_else(|| anyhow!("the identity provider sent no id token"))?;
    let unix = crate::util::now().unix_timestamp();
    let identity = match check_token(&cfg, &p.keys, token, &nonce, unix)? {
        Some(i) => i,
        None => {
            let p = provider(state, &cfg, true).await?;
            check_token(&cfg, &p.keys, token, &nonce, unix)?.ok_or_else(|| anyhow!("id token is signed by an unknown key"))?
        }
    };
    // A provider that ignores the wish, or does not say when the person signed in, cannot end a handover.
    if after.is_some_and(|a| identity.auth_time.is_none_or(|t| t < a.unix_timestamp() - 60)) {
        return Err(AppError::bad(
            "sso_not_fresh",
            "The sign-in service did not ask who you are. Ask your administrator to allow a forced sign-in.",
        ));
    }
    let mut tx = Tx::system(state).await?;
    let (user, join) = account(&mut tx, &cfg, &identity).await?;
    // Whoever holds the device could have removed its cookie, and the provider may still know the officer.
    if after.is_none()
        && handover::newest(&mut tx, user.id).await?.is_some_and(|h| identity.auth_time.is_none_or(|t| t < h.unix_timestamp()))
    {
        return Ok(Outcome::Again);
    }
    if join {
        let link = Link { issuer: cfg.issuer, groups: identity.groups };
        let step = super::start(&mut tx, state, &user, Purpose::Join { origin: identity.origin, link }).await?;
        tx.commit().await?;
        return Ok(Outcome::Step(step));
    }
    sync_groups(&mut tx, user.id, &identity.groups).await?;
    // The authenticator rule wants Echoes' own app, whatever the provider asked for. Someone who has none yet comes in
    // without platform rights and can set one up.
    let access = crate::authz::Access::load(&mut tx, user.id, false).await?;
    let own_step = user.totp_sealed.is_some() && super::needs_totp(&mut tx, state, &access, None).await?;
    let outcome = if identity.mfa && !own_step {
        Outcome::Ready(user, identity.origin)
    } else {
        let step = super::start(&mut tx, state, &user, Purpose::SignIn { origin: Some(identity.origin) }).await;
        Outcome::Step(step.map_err(|e| if e.code == "mail_unavailable" { no_second_step(after.is_some()) } else { e })?)
    };
    tx.commit().await?;
    Ok(outcome)
}

/// Whoever sets up an authenticator app while signing in at the provider comes back without a word about a second step.
/// The next sign-in tells, if the provider really asks. When that one does not tell either, another would not help.
fn no_second_step(asked: bool) -> AppError {
    if !asked {
        return AppError::bad("sso_again", "Your authenticator app is set up. Please sign in once more.");
    }
    let mut e = super::mail_unavailable();
    e.source = Some(anyhow!(
        "The sign-in service does not say that it asked for a second step (see OIDC_MFA_AMR and OIDC_MFA_ACR), and without e-mail Echoes cannot ask for one itself."
    ));
    e
}

/// Anybody can make single sign-on fail without end. Whether this failure may have a line of its own in the system log.
/// If not it is counted, and the number is written down once a minute.
fn own_line(state: &AppState, ip: std::net::IpAddr, what: &str) -> bool {
    // Each reason has its own allowance, so that a flood of one does not hide another.
    let name = format!("sso-{what}");
    let may = state.limits.take_for(&name, ip, 5.0, 10.0).is_ok() && state.limits.take(&name, 30.0, 60.0).is_ok();
    if !may {
        state.limits.sso_failures.fetch_add(1, Ordering::Relaxed);
    }
    may
}
pub fn failed(state: &AppState, ip: std::net::IpAddr, e: &AppError) {
    if own_line(state, ip, e.code) {
        let cause = e.source.as_ref().map(|s| format!("{s:#}")).unwrap_or_default();
        state.system_event("warn", "oidc", "sign_in_failed", json!({}), format!("Single sign-on failed ({}). {cause}", e.code));
    }
}

/// The provider sent somebody back without signing them in. The texts come from the browser, so anyone could have written them.
pub async fn turned_back(state: &AppState, ip: std::net::IpAddr, error: &str, description: &str, flow: &str, binding: &str) -> Result<()> {
    let known = sqlx::query("DELETE FROM oidc_flows WHERE state_hash = $1 AND binding_hash = $2 AND expires_at > now()")
        .bind(token_hash(flow))
        .bind(token_hash(binding))
        .execute(&state.db)
        .await?
        .rows_affected()
        == 1;
    if !own_line(state, ip, "turned-back") {
        return Ok(());
    }
    // A link from elsewhere must not write to administrators.
    if !known {
        let message = "Somebody came back from single sign-on with an error, but the sign-in had not begun in that browser or had taken too long. The text is left out.";
        state.system_event("warn", "oidc", "provider_refused", json!({}), message);
        return Ok(());
    }
    let (error, description) = (foreign_text(error, 200), foreign_text(description, 200));
    let said = if description.is_empty() { error.clone() } else { format!("{error}: {description}") };
    let ids = json!({"error": error, "error_description": description});
    state.system_event(
        "warn",
        "oidc",
        "provider_refused",
        ids,
        format!("The sign-in service did not let somebody in. It said: \"{said}\""),
    );
    Ok(())
}

pub(super) fn email_taken() -> AppError {
    AppError::conflict("sso_email_taken", "An Echoes account with this e-mail address already exists. Ask an administrator to connect it.")
}
fn email_unverified() -> AppError {
    let mut e = AppError::conflict(
        "sso_email_unverified",
        "Your organisation's sign-in service does not say that your e-mail address is confirmed. Ask your administrator.",
    );
    e.source = Some(anyhow!(
        "The id token does not say email_verified: true. Echoes opens and connects accounts only for confirmed addresses, because anybody could enter the address of somebody else. Confirm the address in the sign-in service, or have it send that claim. In Authentik the scope mapping for \"email\" decides it, and newer versions say false until it is changed."
    ));
    e
}

/// Joins an account here to the one at the provider, after its second step was passed.
pub(super) async fn join(tx: &mut Tx, user: Uuid, (issuer, subject): (&str, &str), groups: &[String], method: &str) -> Result<()> {
    let done = sqlx::query(
        "UPDATE users SET oidc_issuer = $2, oidc_subject = $3, email_unverified = false WHERE id = $1 AND oidc_subject IS NULL",
    )
    .bind(user)
    .bind(issuer)
    .bind(subject)
    .execute(&mut **tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(email_taken());
    }
    if method == "email" {
        crate::mail_trust::proved_by_code(tx, user, "password_reset").await?;
    }
    tx.audit(None, "user.linked_sso", ("user", user), json!({"matched_by": "email", "second_step": method}));
    sync_groups(tx, user, groups).await
}

/// The account of whoever signed in at the provider. True when it only has the same address, and is not theirs until its
/// second step has shown that.
async fn account(tx: &mut Tx, cfg: &OidcConfig, who: &Identity) -> Result<(User, bool)> {
    let existing: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE oidc_issuer = $1 AND oidc_subject = $2")
        .bind(&cfg.issuer)
        .bind(&who.origin.subject)
        .fetch_optional(&mut **tx)
        .await?;
    let (id, join) = match existing {
        Some(id) => {
            sqlx::query(
                "UPDATE users SET display_name = $2, email_unverified = email_unverified AND NOT ($3 AND lower(email) = $4) WHERE id = $1",
            )
            .bind(id)
            .bind(&who.name)
            .bind(who.verified)
            .bind(&who.email)
            .execute(&mut **tx)
            .await?;
            (id, false)
        }
        None if !who.verified => return Err(email_unverified()),
        None => {
            let same_email: Option<(Uuid, bool)> =
                sqlx::query_as("SELECT id, oidc_subject IS NOT NULL FROM users WHERE lower(email) = $1 AND kind = 'person'")
                    .bind(&who.email)
                    .fetch_optional(&mut **tx)
                    .await?;
            match same_email {
                Some((id, false)) if cfg.link_by_email => (id, true),
                Some(_) => return Err(email_taken()),
                None => {
                    let id = Uuid::new_v4();
                    sqlx::query("INSERT INTO users (id, email, display_name, oidc_issuer, oidc_subject) VALUES ($1,$2,$3,$4,$5)")
                        .bind(id)
                        .bind(&who.email)
                        .bind(&who.name)
                        .bind(&cfg.issuer)
                        .bind(&who.origin.subject)
                        .execute(&mut **tx)
                        .await?;
                    tx.audit(None, "user.created", ("user", id), json!({"source": "sso"}));
                    (id, false)
                }
            }
        }
    };
    let user = super::user(tx, id).await?;
    if user.disabled {
        return Err(AppError::denied("account_disabled", "This account is switched off."));
    }
    Ok((user, join))
}

/// Scope, department, workspace, role and the group it comes from.
type Rule = (String, Option<Uuid>, Option<Uuid>, String, Option<String>);

/// Makes the grants that came from groups what the approved rules say now. What stays the same is left alone, with its date.
async fn sync_groups(tx: &mut Tx, user: Uuid, groups: &[String]) -> Result<()> {
    let mut wanted: Vec<Rule> = sqlx::query_as(
        "SELECT DISTINCT ON (scope, department_id, workspace_id) scope, department_id, workspace_id, role, group_name FROM oidc_group_rules
         WHERE group_name = ANY($1) AND state = 'active'
         ORDER BY scope, department_id, workspace_id, array_position(ARRAY['admin', 'operator', 'viewer'], role), group_name",
    )
    .bind(groups)
    .fetch_all(&mut **tx)
    .await?;
    let mut current: Vec<Rule> =
        sqlx::query_as("SELECT scope, department_id, workspace_id, role, rule_group FROM grants WHERE user_id = $1 AND source = 'oidc'")
            .bind(user)
            .fetch_all(&mut **tx)
            .await?;
    wanted.sort();
    current.sort();
    if wanted == current {
        return Ok(());
    }
    let same = |a: &Rule, b: &Rule| (&a.0, a.1, a.2) == (&b.0, b.1, b.2);
    for gone in current.iter().filter(|c| !wanted.iter().any(|w| same(w, c))) {
        sqlx::query("DELETE FROM grants WHERE user_id = $1 AND source = 'oidc' AND scope = $2 AND coalesce(workspace_id, department_id) IS NOT DISTINCT FROM $3")
            .bind(user)
            .bind(&gone.0)
            .bind(gone.2.or(gone.1))
            .execute(&mut **tx)
            .await?;
    }
    for (scope, department, workspace, role, group) in wanted.iter().filter(|w| !current.contains(w)) {
        sqlx::query(
            "INSERT INTO grants AS g (id, user_id, scope, department_id, workspace_id, role, rule_group, source) VALUES ($1,$2,$3,$4,$5,$6,$7,'oidc')
             ON CONFLICT (user_id, scope, coalesce(workspace_id, department_id, '00000000-0000-0000-0000-000000000000'), source)
             DO UPDATE SET role = $6, rule_group = $7, created_at = CASE WHEN g.role = $6 THEN g.created_at ELSE now() END",
        )
            .bind(Uuid::new_v4())
            .bind(user)
            .bind(scope)
            .bind(department)
            .bind(workspace)
            .bind(role)
            .bind(group)
            .execute(&mut **tx)
            .await?;
    }
    let mut chains: Vec<Option<Uuid>> = wanted.iter().chain(&current).map(|r| r.1).collect();
    chains.sort();
    chains.dedup();
    for chain in chains {
        let roles = |list: &[Rule]| -> Vec<Value> {
            list.iter().filter(|r| r.1 == chain).map(|r| json!({"scope": r.0, "workspace_id": r.2, "role": r.3, "rule": r.4})).collect()
        };
        tx.audit(chain, "grant.synced", ("user", user), json!({"before": roles(&current), "after": roles(&wanted)}));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn cfg() -> OidcConfig {
        OidcConfig {
            issuer: "https://sso.example/application/o/echoes/".into(),
            client_id: "echoes".into(),
            client_secret: "s".into(),
            backchannel: None,
            mfa_acr: vec![],
            mfa_amr: vec!["mfa".into()],
            link_by_email: false,
        }
    }

    fn token(pair: &Ed25519KeyPair, alg: &str, claims: &Value) -> String {
        let head = B64.encode(json!({"alg": alg, "kid": "k1"}).to_string());
        let message = format!("{head}.{}", B64.encode(claims.to_string()));
        format!("{message}.{}", B64.encode(pair.sign(message.as_bytes())))
    }

    #[test]
    fn id_token_checks() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[3; 32]).unwrap();
        let keys = [json!({"kty": "OKP", "crv": "Ed25519", "kid": "k1", "use": "sig", "x": B64.encode(pair.public_key())})];
        let good = json!({"iss": cfg().issuer, "aud": "echoes", "sub": "u1", "email": "A@b.my", "exp": 2000, "iat": 1000,
            "nonce": "n", "amr": ["pwd", "mfa"], "groups": ["g1", "g2"]});
        let run = |claims: &Value| check_token(&cfg(), &keys, &token(&pair, "EdDSA", claims), "n", 1500);
        let who = run(&good).unwrap().unwrap();
        assert!(who.mfa && who.origin.sid.is_none() && !who.verified);
        for (claim, verified) in
            [(json!(true), true), (json!("true"), true), (json!(false), false), (json!("yes"), false), (json!(1), false)]
        {
            let mut c = good.clone();
            c["email_verified"] = claim;
            assert_eq!(run(&c).unwrap().unwrap().verified, verified);
        }
        assert_eq!((who.email.as_str(), who.groups.len()), ("a@b.my", 2));
        for (field, value) in [
            ("iss", json!("https://evil/")),
            ("aud", json!("other")),
            ("aud", json!(["echoes", "other"])),
            ("exp", json!(1000)),
            ("iat", json!(9000)),
            ("nonce", json!("x")),
            ("sub", json!("")),
        ] {
            let mut c = good.clone();
            c[field] = value;
            assert!(run(&c).is_err(), "{field} must be checked");
        }
        let mut no_mfa = good.clone();
        no_mfa["amr"] = json!(["pwd"]);
        assert!(!run(&no_mfa).unwrap().unwrap().mfa);
        assert!(check_token(&cfg(), &keys, &token(&pair, "none", &good), "n", 1500).is_err());
        assert!(check_token(&cfg(), &[], &token(&pair, "EdDSA", &good), "n", 1500).unwrap().is_none());
        let other = Ed25519KeyPair::from_seed_unchecked(&[4; 32]).unwrap();
        assert!(check_token(&cfg(), &keys, &token(&other, "EdDSA", &good), "n", 1500).is_err());
    }
}
