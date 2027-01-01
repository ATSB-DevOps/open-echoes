//! The register of model calls. A call is written down before it is sent, and what came of it afterwards.
//! If Echoes stops in between, the call stays in the register with an unknown outcome.

use super::google::{self, Answer, Called, Failure};
use super::places::Place;
use super::prompts::Prompt;
use crate::content::ItemKey;
use crate::crypto::sha256_hex;
use crate::db::Tx;
use crate::error::Result;
use crate::measures::raise;
use crate::record::{self, Marks};
use crate::records;
use crate::state::AppState;
use serde_json::{Value, json};
use std::time::Instant;
use uuid::Uuid;

/// What a call is for. A key test has no department, item or job.
#[derive(Clone)]
pub struct Entry {
    pub endpoint: Option<super::openai::Endpoint>,
    pub id: Uuid,
    pub department: Option<Uuid>,
    pub item: Option<Uuid>,
    pub job: Option<Uuid>,
    pub requested_by: Option<Uuid>,
    pub classification: Option<String>,
    pub purpose: String,
    pub model: String,
    pub prompt: Option<&'static Prompt>,
    pub input_sha256: String,
    pub audio_ms: Option<i64>,
    pub masking: Value,
}
/// An entry that is ready to be sent: the exact bytes, and what they may cost.
pub struct Ready {
    entry: Entry,
    client: Option<reqwest::Client>,
    body: Vec<u8>,
    estimate_usd: f64,
}

impl Entry {
    fn cost(&self, input: i64, output: i64) -> f64 {
        match &self.endpoint {
            None => google::cost_usd(&self.model, input, output),
            Some(e) => e.cost(input, output),
        }
    }
    pub async fn refuse(&self, tx: &mut Tx, state: &AppState, reason: &str) -> Result<()> {
        self.insert(tx, state, "refused", Some(reason), None, None).await?;
        let detail = json!({"purpose": self.purpose, "model": self.model, "reason": reason});
        self.audit(tx, state, "model.refused", detail, &[("input", Some(&self.input_sha256))], Marks::new()).await
    }
    /// The caller commits before anything is sent.
    pub async fn open(self, tx: &mut Tx, state: &AppState, body: &Value, client: Option<reqwest::Client>) -> Result<Ready> {
        let (input, output) = google::estimate_tokens(body, self.audio_ms);
        let body = if body.is_null() { Vec::new() } else { serde_json::to_vec(body)? };
        let estimate_usd =
            if self.endpoint.is_some() { self.cost(body.len() as i64 / 3, body.len() as i64 / 3) } else { self.cost(input, output) };
        let sha = sha256_hex(&body);
        self.insert(tx, state, "sent", None, Some(&sha), Some(estimate_usd)).await?;
        let detail = json!({"purpose": self.purpose, "model": self.model, "status": "sent"});
        let hashes = [("input", Some(&self.input_sha256)), ("request", Some(&sha))];
        self.audit(tx, state, "model.call", detail, &hashes, Marks::new()).await?;
        Ok(Ready { client, entry: self, body, estimate_usd })
    }

    /// Without an item there is only the fixed text of the key test. A key that was destroyed meanwhile cannot be used.
    async fn key(&self, tx: &mut Tx, state: &AppState) -> Result<Option<ItemKey>> {
        Ok(match (self.department, self.item) {
            (Some(department), Some(item)) => match ItemKey::by_id(tx, state, department, item).await {
                Err(e) if e.code == "internal" => return Err(e),
                key => key.ok(),
            },
            _ => None,
        })
    }
    /// What was asked or answered can be one word, and a plain hash of that could be guessed. The log therefore holds the
    /// hashes of the register under the item's key; the register itself is open only to those who may open the item.
    async fn audit(
        &self,
        tx: &mut Tx,
        state: &AppState,
        action: &'static str,
        mut detail: Value,
        hashes: &[(&str, Option<&String>)],
        before: Marks,
    ) -> Result<()> {
        detail["model_call_id"] = json!(self.id);
        let key = self.key(tx, state).await?;
        for (name, sha) in hashes {
            if let (Some(key), Some(sha)) = (&key, sha) {
                detail[format!("{name}_hmac_sha256")] = key.digest(sha).into();
            }
        }
        if let Some(key) = &key {
            let marks = records::call_mark(tx, key, self.id).await?;
            let changed = marks.iter().map(|(name, mark)| (name.clone(), json!([before.get(name), mark]))).collect();
            detail[record::FIELD] = record::entry(changed);
        }
        match self.item {
            Some(item) => tx.audit(self.department, action, ("item", item), detail),
            None => tx.audit(self.department, action, ("model_call", self.id), detail),
        }
        Ok(())
    }
    async fn insert(
        &self,
        tx: &mut Tx,
        state: &AppState,
        status: &str,
        refusal: Option<&str>,
        request_sha256: Option<&str>,
        estimate_usd: Option<f64>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO model_calls (id, department_id, item_id, job_id, purpose, provider, host, model, prompt_id, prompt_version, prompt_sha256,
               input_sha256, request_sha256, audio_ms, cost_usd, cost_estimated, status, policy_decision, policy_reason, classification, requested_by, masking)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22)",
        )
        .bind(self.id)
        .bind(self.department)
        .bind(self.item)
        .bind(self.job)
        .bind(&self.purpose)
        .bind(if let Some(e)=&self.endpoint{if e.local{"openai_local"}else{"openai_outside"}} else if state.cfg.is_google() { "google" } else { "test" })
        .bind(self.endpoint.as_ref().map_or_else(||state.cfg.provider_host(),|e|e.url.clone()))
        .bind(&self.model)
        .bind(self.prompt.map(|p| p.id))
        .bind(self.prompt.map(|p| p.version))
        .bind(self.prompt.map(|p| p.sha256()))
        .bind(&self.input_sha256)
        .bind(request_sha256)
        .bind(self.audio_ms)
        .bind(estimate_usd)
        .bind(estimate_usd.is_some())
        .bind(status)
        .bind(if refusal.is_none() { "allowed" } else { "denied" })
        .bind(refusal)
        .bind(&self.classification)
        .bind(self.requested_by)
        .bind(&self.masking)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }
}

impl Ready {
    /// Sends the call and records its outcome. Runs on its own, so that the outcome is recorded even if the asker is gone.
    pub async fn send(self, state: &AppState, key: String, place: Option<Place>) -> Result<std::result::Result<Answer, Failure>> {
        let state = state.clone();
        let task = tokio::spawn(async move {
            let ids = json!({"job_id": self.entry.job, "item_id": self.entry.item, "model_call_id": self.entry.id});
            let what = format!("Calling {} for {}.", self.entry.model, self.entry.purpose);
            state.system_event("info", "broker", "model_call", ids.clone(), what);
            let started = Instant::now();
            let called = match (&self.entry.endpoint, self.client) {
                (Some(e), Some(client)) => {
                    let mut called = super::openai::call(client, e, &key, &self.entry.purpose, self.body, place.as_ref()).await;
                    if let Err(f) = &mut called.result
                        && f.transient
                        && (f.too_many || f.retry_after.is_some())
                    {
                        state.endpoint_places(&e.url).pause(*f.retry_after.get_or_insert(30));
                    }
                    called
                }
                (None, None) => google::call(&state, &key, self.body.into(), place.as_ref()).await,
                _ => return Err(crate::error::AppError::invalid("Destination mismatch.")),
            };
            drop(place);
            let latency = started.elapsed().as_millis() as i64;
            if let Err(f) = &called.result {
                state.system_event("warn", "broker", "model_call_failed", ids, format!("The model call failed ({}).", f.code));
            }
            let mut tx = Tx::system(&state).await?;
            close(&mut tx, &state, &self.entry, self.estimate_usd, &called, latency).await?;
            tx.commit().await?;
            Ok(called.result)
        });
        task.await.map_err(anyhow::Error::from)?
    }
}

async fn close(tx: &mut Tx, state: &AppState, entry: &Entry, estimate_usd: f64, called: &Called, latency: i64) -> Result<()> {
    let before = match entry.key(tx, state).await? {
        Some(key) => records::call_mark(tx, &key, entry.id).await?,
        None => Marks::new(),
    };
    let (status, output_sha256, error, tokens) = match &called.result {
        Ok(a) => ("ok", Some(sha256_hex(a.canonical().as_bytes())), None, (a.input_tokens, a.output_tokens)),
        Err(f) => ("error", None, Some(f.code.as_str()), f.tokens),
    };
    // An attempt that broke off may be on Google's invoice all the same, without anyone telling us its size.
    let cost = entry.cost(tokens.0, tokens.1) + estimate_usd * called.uncounted as f64;
    let estimated = called.uncounted > 0;
    sqlx::query(
        "INSERT INTO model_call_outcomes (call_id, department_id, status, output_sha256, input_tokens, output_tokens, cost_usd, cost_estimated, latency_ms, attempts, error_code)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(entry.id)
    .bind(entry.department)
    .bind(status)
    .bind(&output_sha256)
    .bind(tokens.0)
    .bind(tokens.1)
    .bind(cost)
    .bind(estimated)
    .bind(latency)
    .bind(called.attempts)
    .bind(error)
    .execute(&mut **tx)
    .await?;
    if let Some(department) = entry.department {
        raise::after_spending(tx, state, department).await?;
    }
    let detail = json!({"status": status, "error": error, "attempts": called.attempts});
    entry.audit(tx, state, "model.outcome", detail, &[("output", output_sha256.as_ref())], before).await
}
