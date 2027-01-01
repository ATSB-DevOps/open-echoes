//! OpenAI-compatible text endpoints. Only public metadata travels with jobs.
use super::{
    Answer, Failure, Place,
    google::{self, Called, failure},
    prompts,
};
use crate::{
    config::Config,
    crypto::place,
    error::{AppError, Result},
    netguard::{self, Reach},
    state::AppState,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};
use uuid::Uuid;

pub fn purpose(kind: &str) -> Option<&str> {
    match kind {
        "translate_file" => Some("translate"),
        "extraction" => Some("extract"),
        k if PURPOSES.contains(&k) => Some(k),
        _ => None,
    }
}
pub const PURPOSES: [&str; 4] = ["translate", "summary", "extract", "statement_draft"];
#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub name: String,
    pub url: String,
    pub model: String,
    pub local: bool,
    #[serde(default)]
    pub confirmed: bool,
    pub usd_per_million: Option<f64>,
    pub purposes: Vec<String>,
    #[serde(default, skip_serializing)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub has_key: bool,
    #[serde(default)]
    pub revision: Uuid,
}
impl Endpoint {
    pub(super) fn cost(&self, input: i64, output: i64) -> f64 {
        if self.local { 0. } else { (input as f64 + output as f64) * self.usd_per_million.unwrap_or_default() / 1e6 }
    }
    fn address(&self, cfg: &Config) -> Result<(reqwest::Url, Reach)> {
        let bad = || AppError::invalid("Use an HTTPS origin, or an allowed private server on your own network.");
        let u = reqwest::Url::parse(&self.url).map_err(|_| bad())?;
        let host = u.host_str().ok_or_else(bad)?.trim_matches(['[', ']']);
        if (!cfg.test_allow_local_import
            && [&cfg.public_url, &cfg.pii_url, &cfg.database_url]
                .iter()
                .any(|base| reqwest::Url::parse(base).is_ok_and(|own| own.host_str() == u.host_str())))
            || !u.username().is_empty()
            || u.password().is_some()
            || u.query().is_some()
            || u.fragment().is_some()
            || u.path() != "/"
            || u.port() == Some(0)
        {
            return Err(bad());
        }
        let reach = if self.local {
            if !cfg.local_ai_hosts.iter().any(|h| h == host) || !matches!(u.scheme(), "https" | "http") {
                return Err(bad());
            }
            if cfg.test_allow_local_import && host == "127.0.0.1" { Reach::Test } else { Reach::Private }
        } else {
            if u.scheme() != "https" || !self.usd_per_million.is_some_and(|p| p > 0. && p <= 1e9) {
                return Err(AppError::invalid("Outside AI requires HTTPS and a positive price."));
            }
            Reach::Outside
        };
        Ok((u, reach))
    }
    pub async fn client(&self, cfg: &Config) -> Result<reqwest::Client> {
        let (url, reach) = self.address(cfg)?;
        netguard::client_for(cfg, &url, reach).await
    }
}

type Keys = BTreeMap<String, String>;
pub async fn list(conn: &mut PgConnection) -> Result<Vec<Endpoint>> {
    let v: Value = sqlx::query_scalar("SELECT value FROM settings WHERE key='text_ai'").fetch_one(conn).await?;
    Ok(serde_json::from_value(v)?)
}
pub async fn notices(conn: &mut PgConnection) -> Result<Vec<Value>> {
    Ok(list(conn)
        .await?
        .iter()
        .filter(|e| !e.purposes.is_empty())
        .map(|e| json!({"name":e.name,"local":e.local,"confirmed":e.confirmed,"purposes":e.purposes}))
        .collect())
}
async fn keys(conn: &mut PgConnection, state: &AppState) -> Result<Keys> {
    let data: Option<Vec<u8>> = sqlx::query_scalar("SELECT sealed FROM settings WHERE key='text_ai'").fetch_one(conn).await?;
    Ok(match data {
        None => Keys::new(),
        Some(v) => state.master.platform.open_json(place("settings", "sealed", "text_ai", None), &v)?,
    })
}
pub async fn save(conn: &mut PgConnection, state: &AppState, mut endpoints: Vec<Endpoint>) -> Result<()> {
    sqlx::query("SELECT 1 FROM settings WHERE key='text_ai' FOR UPDATE").execute(&mut *conn).await?;
    let previous = list(conn).await?;
    let mut old_keys = keys(conn, state).await?;
    let mut new_keys = Keys::new();
    let mut names = HashSet::new();
    let mut jobs = HashSet::new();
    if endpoints.len() > 32 {
        return Err(AppError::invalid("Too many endpoints."));
    }
    for e in &mut endpoints {
        if !names.insert(e.name.clone())
            || [&e.name, &e.model].iter().any(|s| s.trim().is_empty() || s.len() > 200 || s.chars().any(char::is_control))
            || e.purposes.iter().any(|p| !PURPOSES.contains(&p.as_str()) || !jobs.insert(p.clone()))
        {
            return Err(AppError::invalid("Check endpoint names, models and unique text jobs."));
        }
        e.url = e.address(&state.cfg)?.0.origin().ascii_serialization();
        e.client(&state.cfg).await?;
        let old = previous.iter().find(|o| o.name == e.name && o.url == e.url);
        let previous_key = old.and_then(|_| old_keys.remove(&e.name)).unwrap_or_default();
        let key = e.api_key.take().unwrap_or_else(|| previous_key.clone());
        let changed = key != previous_key;
        if key.len() > 4096 || !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err(AppError::invalid("Invalid endpoint key."));
        }
        e.has_key = !key.is_empty();
        if e.has_key {
            new_keys.insert(e.name.clone(), key);
        }
        // A changed credential also invalidates outstanding work.
        e.revision = old.map(|o| o.revision).unwrap_or_default();
        if old != Some(e) || changed {
            e.revision = Uuid::new_v4()
        }
    }
    let sealed = state.master.platform.seal_json(place("settings", "sealed", "text_ai", None), &new_keys)?;
    sqlx::query("UPDATE settings SET value=$1,sealed=$2,updated_at=now() WHERE key='text_ai'")
        .bind(json!(endpoints))
        .bind(sealed)
        .execute(conn)
        .await?;
    Ok(())
}
pub(super) async fn current(conn: &mut PgConnection, state: &AppState, e: &Endpoint) -> Result<Option<String>> {
    sqlx::query("SELECT 1 FROM settings WHERE key='text_ai' FOR SHARE").execute(&mut *conn).await?;
    if !list(conn).await?.contains(e) {
        return Ok(None);
    }
    let key = keys(conn, state).await?.remove(&e.name);
    Ok(if e.has_key { key } else { Some(String::new()) })
}

pub(super) fn body(e: &Endpoint, p: &prompts::Prompt, input: &Value) -> Value {
    let mut schema = p.schema();
    if p.purpose == "statement_draft" {
        let block = &mut schema["properties"]["blocks"]["items"];
        let props = block["properties"].as_object_mut().unwrap();
        if input["style"] == "qa" {
            props.remove("text");
            props.insert("type".into(), json!({"type":"string","enum":["qa"]}));
            block["required"] = json!(["type", "segment_ids", "question", "answer"]);
        } else {
            props.remove("question");
            props.remove("answer");
            props.insert("type".into(), json!({"type":"string","enum":["para"]}));
            block["required"] = json!(["type", "segment_ids", "text"]);
        }
    }
    json!({"model":e.model,"messages":[{"role":"system","content":p.text},{"role":"user","content":input.to_string()}],
        "response_format":{"type":"json_schema","json_schema":{"name":p.purpose,"schema":schema}}})
}
fn parse(v: &Value, purpose: &str) -> std::result::Result<Answer, Failure> {
    let invalid = || failure("invalid_output", false);
    let text = if purpose == "models" {
        let models = v["data"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(|m| m["id"].as_str().ok_or_else(invalid))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        models.join(", ")
    } else {
        let c = &v["choices"][0];
        if !v["error"].is_null() || !c["message"]["refusal"].is_null() || c["finish_reason"] == "content_filter" {
            return Err(failure("refused", false));
        }
        if c["finish_reason"] != "stop" {
            return Err(failure("incomplete", false));
        }
        let text = c["message"]["content"].as_str().ok_or_else(invalid)?;
        if !super::parse_output(text).is_some_and(|o| prompts::shape_ok(purpose, &o)) {
            return Err(invalid());
        }
        text.to_owned()
    };
    Ok(Answer { text, words: vec![], input_tokens: 0, output_tokens: 0 })
}
pub(super) async fn call(client: reqwest::Client, e: &Endpoint, key: &str, purpose: &str, body: Vec<u8>, place: Option<&Place>) -> Called {
    let mut req = if purpose == "models" {
        client.get(format!("{}/v1/models", e.url))
    } else {
        client.post(format!("{}/v1/chat/completions", e.url)).header("Content-Type", "application/json").body(body)
    };
    if !key.is_empty() {
        req = req.bearer_auth(key)
    }
    let mut usage = None;
    let result = async {
        let network = |_| failure("network", true);
        let mut response = req.timeout(place.map_or(Duration::from_secs(60), Place::left)).send().await.map_err(network)?;
        let status = response.status();
        if !status.is_success() {
            let mut f = failure(&format!("http_{}", status.as_u16()), status.is_server_error() || status.as_u16() == 429);
            f.too_many = status.as_u16() == 429;
            f.retry_after = google::asked_to_wait(response.headers().get("retry-after").and_then(|v| v.to_str().ok()), &Value::Null);
            return Err(f);
        }
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            if data.len() + chunk.len() > 20 * 1024 * 1024 {
                return Err(failure("oversize", false));
            }
            data.extend_from_slice(&chunk);
        }
        let v: Value = serde_json::from_slice(&data).map_err(|_| failure("invalid_output", false))?;
        let count = |k: &str| v["usage"][k].as_i64().filter(|n| (0..=i32::MAX as i64).contains(n));
        usage = count("prompt_tokens").zip(count("completion_tokens")).filter(|t| t.0 > 0);
        parse(&v, purpose)
    }
    .await;
    let mut result = result;
    let tokens = usage.unwrap_or_default();
    match &mut result {
        Ok(a) => {
            a.input_tokens = tokens.0;
            a.output_tokens = tokens.1
        }
        Err(f) => f.tokens = tokens,
    }
    Called { result, attempts: 1, uncounted: i32::from(usage.is_none() && purpose != "models") }
}

/// Synthetic probes share the same register, transport, rate limit and policy switch.
pub async fn test(state: &AppState, e: &Endpoint, user: Uuid) -> Result<(bool, i64, String)> {
    use crate::{crypto::sha256_hex, db::Tx, settings::AiSettings};
    let started = std::time::Instant::now();
    let mut results = vec![];
    let mut ok = true;
    for purpose in std::iter::once("models").chain(e.purposes.iter().map(String::as_str)) {
        let prompt = prompts::for_purpose(purpose);
        let sample = match purpose {
            "translate" => json!({"target_language":"English","segments":[{"id":"s1","text":"Saya tiba pada jam tiga."}]}),
            "summary" => {
                json!({"language":"English","segments":[{"id":"s1","speaker":"Witness","text":"I arrived at three and waited outside for ten minutes."}]})
            }
            "extract" => {
                json!({"language":"English","segments":[{"id":"s1","speaker":"Witness","text":"I met Alex at Central Station on 12 May."}]})
            }
            "statement_draft" => json!({"language":"English","style":"qa","segments":[
                {"id":"s1","speaker":"Officer","text":"When did you arrive?"},
                {"id":"s2","speaker":"Witness","text":"I arrived at three."}
            ]}),
            _ => Value::Null,
        };
        let body = prompt.map_or(Value::Null, |p| body(e, p, &sample));
        let entry = super::Entry {
            endpoint: Some(e.clone()),
            id: Uuid::new_v4(),
            department: None,
            item: None,
            job: None,
            requested_by: Some(user),
            classification: None,
            purpose: purpose.into(),
            model: e.model.clone(),
            prompt,
            input_sha256: sha256_hex(if prompt.is_some() { sample.to_string() } else { String::new() }.as_bytes()),
            audio_ms: None,
            masking: json!({"masked":false}),
        };
        let place = state.endpoint_places(&e.url).take().await;
        let mut tx = Tx::system(state).await?;
        let key = current(&mut tx, state, e).await?;
        let reason = if !AiSettings::load(&mut tx, state).await?.enabled {
            Some("ai_disabled")
        } else if key.is_none() {
            Some("destination_changed")
        } else if place.is_err() {
            Some("model_busy")
        } else {
            None
        };
        if let Some(reason) = reason {
            entry.refuse(&mut tx, state, reason).await?;
            tx.commit().await?;
            results.push(reason.to_string());
            ok = false;
            break;
        }
        let Ok(client) = e.client(&state.cfg).await else {
            entry.refuse(&mut tx, state, "address_not_allowed").await?;
            tx.commit().await?;
            results.push("address_not_allowed".into());
            ok = false;
            break;
        };
        let ready = entry.open(&mut tx, state, &body, Some(client)).await?;
        tx.commit().await?;
        match ready.send(state, key.unwrap(), place.ok()).await? {
            Ok(a) if purpose == "models" => results.push(format!("models: {}", a.text.chars().take(1000).collect::<String>())),
            Ok(_) => results.push(format!("{purpose}: OK")),
            Err(f) => {
                ok = false;
                results.push(format!("{purpose}: {}", f.code))
            }
        }
    }
    Ok((ok, started.elapsed().as_millis() as i64, results.join(" / ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn statement_schema_matches_style() {
        let e: Endpoint = serde_json::from_value(
            json!({"name":"test","url":"https://example.org","model":"tiny","local":false,"purposes":["statement_draft"]}),
        )
        .unwrap();
        let p = prompts::for_purpose("statement_draft").unwrap();
        for (style, kind, required) in [
            ("qa", "qa", json!(["type", "segment_ids", "question", "answer"])),
            ("narrative", "para", json!(["type", "segment_ids", "text"])),
        ] {
            let request = body(&e, p, &json!({"style":style}));
            let block = &request["response_format"]["json_schema"]["schema"]["properties"]["blocks"]["items"];
            assert_eq!(block["properties"]["type"]["enum"], json!([kind]));
            assert_eq!(block["required"], required);
            assert_eq!(block["properties"].as_object().unwrap().len(), required.as_array().unwrap().len());
            for field in required.as_array().unwrap() {
                assert!(block["properties"][field.as_str().unwrap()].is_object());
            }
        }
    }

    #[test]
    fn replies_must_finish_and_fit_the_job() {
        let mut v = json!({"choices":[{"finish_reason":"length","message":{"content":"{\"points\":[]}"}}]});
        assert!(parse(&v, "summary").is_err());
        v["choices"][0]["finish_reason"] = json!("stop");
        assert!(parse(&v, "summary").is_ok());
        assert!(parse(&v, "translate").is_err());
        v["choices"][0]["message"]["refusal"] = json!("no");
        assert!(parse(&v, "summary").is_err());
    }
    fn config() -> Config {
        Config::load(&|k| match k {
            "ECHOES_MASTER_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
            "ECHOES_WORKER_SECRET" => Some("0123456789012345678901234567".into()),
            "DATABASE_URL" => Some("postgres://x".into()),
            _ => None,
        })
        .unwrap()
    }

    #[test]
    fn outside_calls_require_https_and_a_positive_price_for_both_token_counts() {
        let cfg = config();
        let mut e: Endpoint =
            serde_json::from_value(json!({"name":"test","url":"http://example.org","model":"tiny","local":true,"purposes":["summary"]}))
                .unwrap();
        e.usd_per_million = Some(2.);
        assert_eq!(e.cost(100_000, 400_000), 0.);
        e.local = false;
        assert_eq!(e.cost(100_000, 400_000), 1.);
        assert!(e.address(&cfg).is_err());
        e.url = "https://example.org".into();
        e.usd_per_million = None;
        assert!(e.address(&cfg).is_err());
        e.usd_per_million = Some(0.);
        assert!(e.address(&cfg).is_err());
        e.usd_per_million = Some(1.);
        assert!(e.address(&cfg).is_ok());
    }

    #[tokio::test]
    async fn only_listed_private_addresses_and_no_redirects() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let e: Endpoint =
            serde_json::from_value(json!({"name":"test","url":url,"model":"tiny","local":true,"purposes":["summary"]})).unwrap();
        let mut cfg = config();
        assert!(e.address(&cfg).is_err());
        cfg.local_ai_hosts.push("127.0.0.1".into());
        assert!(e.client(&cfg).await.is_err());
        cfg.test_allow_local_import = true;
        let app = axum::Router::new()
            .route("/v1/chat/completions", axum::routing::post(|| async { axum::response::Redirect::temporary("/elsewhere") }))
            .fallback(|| async { axum::http::StatusCode::IM_A_TEAPOT });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let called = call(e.client(&cfg).await.unwrap(), &e, "", "summary", vec![], None).await;
        assert_eq!(called.result.err().unwrap().code, "http_307");
    }
}
