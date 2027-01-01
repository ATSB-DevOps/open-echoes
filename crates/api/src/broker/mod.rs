//! The only way out to a model. Every call passes the policy gate, and every call and refusal is recorded.

pub mod google;
pub(crate) mod masks;
pub mod openai;
pub mod places;
pub mod policy;
pub mod prompts;
mod register;

use crate::authz::Classification;
use crate::crypto::{canonical, sha256_hex};
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::settings::{self, AiSettings};
use crate::state::AppState;
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use google::{Answer, Failure};
use places::Place;
use policy::{Facts, decide};
use register::Entry;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::time::Instant;
use uuid::Uuid;

/// On whose behalf a call is made.
#[derive(Clone)]
pub struct Caller {
    pub(crate) token_hash: Vec<u8>,
    pub department: Uuid,
    pub item: Uuid,
    pub job: Uuid,
    pub requested_by: Option<Uuid>,
}

/// What is asked of a model, before the vocabulary of the department is added.
struct Ask<'a> {
    media: Option<(&'a str, &'a str, &'a str)>,
    purpose: &'a str,
    model: String,
    prompt: Option<&'static prompts::Prompt>,
    input_sha256: String,
    audio_ms: Option<i64>,
    glossary: bool,
}
struct Term {
    term: String,
    translations: Value,
}

struct Passed {
    model: String,
    call_id: Uuid,
    answer: Answer,
    masks: Option<masks::Call>,
}

pub async fn spent_today(conn: &mut PgConnection, department: Uuid) -> Result<f64> {
    // Calls that are under way count with their estimate.
    Ok(sqlx::query_scalar("SELECT coalesce(sum(cost_usd), 0) FROM model_call_log WHERE department_id = $1 AND created_at >= $2")
        .bind(department)
        .bind(crate::util::start_of_today())
        .fetch_one(conn)
        .await?)
}

/// The terms of a department that the gate would let out if they were an item of their own.
async fn glossary(conn: &mut PgConnection, state: &AppState, department: Uuid, facts: &Facts) -> Result<Vec<Term>> {
    let key = crate::keys::department(&mut *conn, state, department).await?;
    let rows: Vec<(Uuid, String, Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT id, classification, term_sealed, translations_sealed FROM glossary_terms WHERE department_id = $1 ORDER BY created_at DESC, id LIMIT 500",
    )
    .bind(department)
    .fetch_all(conn)
    .await?;
    let mut terms = vec![];
    for (id, classification, term, translations) in rows {
        if decide(&Facts { classification: classification.parse()?, ..*facts }).is_err() {
            continue;
        }
        let row = id.to_string();
        terms.push(Term {
            term: key.open_str(crate::crypto::place("glossary_terms", "term", &row, None), &term)?,
            translations: key.open_json(crate::crypto::place("glossary_terms", "translations", &row, None), &translations)?,
        });
    }
    Ok(terms)
}

fn policy_denied(message: &str) -> AppError {
    AppError::denied("policy_denied", message)
}

/// Passes the gate, enters the call in the register, sends it and records the outcome. `build` makes the body
/// from the terms that may go with it, so that the register holds the hash of exactly what is sent.
async fn send(state: &AppState, caller: &Caller, place: Place, ask: Ask<'_>, build: impl Fn(&[Term]) -> Value) -> Result<Passed> {
    let mut findings = None;
    let (ready, key, call_id, masks, model, custom) = loop {
        let mut tx = Tx::system(state).await?;
        // One at a time per department, or calls that start together would all pass below the same limit.
        sqlx::query("SELECT pg_advisory_xact_lock(19, hashtext($1::text))").bind(caller.department).execute(&mut *tx).await?;
        let ai = AiSettings::load(&mut tx, state).await?;
        let department = settings::department(&mut tx, caller.department).await?;
        // Read now, not when the job started: a raised classification must stop the calls that follow.
        let classification: String = sqlx::query_scalar("SELECT classification FROM items WHERE id = $1 AND status <> 'disposed'")
            .bind(caller.item)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(AppError::not_found)?;
        // A manual retry can reuse this job id with a different destination while masking runs.
        let (saved, kind): (Option<Value>, String) =
            sqlx::query_as("SELECT endpoint, kind FROM jobs WHERE id=$1 AND token_hash=$2 AND status='running' AND lease_until > now()")
                .bind(caller.job)
                .bind(&caller.token_hash)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(crate::jobs::lease_lost)?;
        let endpoint: Option<openai::Endpoint> = saved.map(serde_json::from_value).transpose()?;
        let local = endpoint.as_ref().is_some_and(|e| e.local);
        let model = endpoint.as_ref().map_or_else(|| ask.model.clone(), |e| e.model.clone());
        let facts = Facts {
            installation_enabled: ai.enabled,
            key_present: endpoint.is_some() || ai.key.is_some(),
            department_enabled: department.ai_enabled,
            classification: classification.parse::<Classification>()?,
            max_classification: if local {
                let max = department.max_local_ai_classification;
                if endpoint.as_ref().is_some_and(|e| e.confirmed) { max } else { max.min(Classification::Confidential) }
            } else {
                department.max_ai_classification
            },
            free_tier: endpoint.is_none() && ai.tier != "paid",
            spent_today_usd: if local { 0. } else { spent_today(&mut tx, caller.department).await? },
            daily_cap_usd: if local { None } else { department.daily_cost_cap_usd },
        };
        let entry = Entry {
            masking: json!({"masked":false}),
            id: Uuid::new_v4(),
            department: Some(caller.department),
            item: Some(caller.item),
            job: Some(caller.job),
            requested_by: caller.requested_by,
            classification: Some(classification),
            purpose: ask.purpose.to_owned(),
            model: model.clone(),
            endpoint: endpoint.clone(),
            prompt: ask.prompt,
            input_sha256: ask.input_sha256.clone(),
            audio_ms: ask.audio_ms,
        };
        let expected = openai::purpose(&kind);
        let changed = || policy::Refusal { reason: "destination_changed", message: "The AI destination changed. Start a new job." };
        let mut decision = decide(&facts);
        let mut key = ai.key;
        if let Some(e) = &endpoint {
            key = openai::current(&mut tx, state, e).await?;
            if expected != Some(ask.purpose) || key.is_none() {
                decision = Err(changed())
            }
        } else if (expected.is_some() && expected != Some(ask.purpose))
            || (openai::PURPOSES.contains(&ask.purpose)
                && openai::list(&mut tx).await?.iter().any(|e| e.purposes.iter().any(|p| p == ask.purpose)))
        {
            decision = Err(changed())
        }
        let key = match (decision, key) {
            (Ok(()), Some(key)) => key,
            (refusal, _) => {
                let (reason, message) = refusal.err().map_or(("no_key", "No Google API key is set."), |r| (r.reason, r.message));
                entry.refuse(&mut tx, state, reason).await?;
                let waits = match department.daily_cost_cap_usd {
                    Some(cap) if reason == "cost_cap" => crate::jobs::put_back(&mut tx, caller.job, cap).await?,
                    _ => false,
                };
                tx.commit().await?;
                if waits {
                    return Err(crate::jobs::lease_lost());
                }
                return Err(policy_denied(message));
            }
        };
        let terms = if ask.glossary { glossary(&mut tx, state, caller.department, &facts).await? } else { vec![] };
        let call_id = entry.id;
        let mut entry = entry;
        let mut input = build(&terms);
        let masks = if department.mask_before_ai && matches!(ask.purpose, "translate" | "summary" | "extract" | "statement_draft") {
            let texts = masks::strings(&mut input);
            let Some(found) = findings.as_ref().filter(|f: &&masks::Findings| f.texts == texts) else {
                tx.commit().await?;
                findings = Some(match masks::examine(state, texts).await {
                    Ok(found) => found,
                    Err(err) => {
                        let mut tx = Tx::system(state).await?;
                        entry.refuse(&mut tx, state, "masking").await?;
                        tx.commit().await?;
                        return Err(err);
                    }
                });
                continue;
            };
            // Rebuilt with current glossary. protect rejects changed strings and reads
            // the latest rules, speaker names and spellings under the item lock.
            let call = match masks::protect(found, &mut tx, state, caller, &mut input).await {
                Ok(call) => call,
                Err(err) => {
                    drop(tx);
                    let mut tx = Tx::system(state).await?;
                    entry.refuse(&mut tx, state, "masking").await?;
                    tx.commit().await?;
                    return Err(err);
                }
            };
            entry.masking = call.record.clone();

            Some(call)
        } else {
            None
        };
        let (body, client) = match (&endpoint, ask.prompt) {
            (Some(e), Some(p)) => {
                let client = match e.client(&state.cfg).await {
                    Ok(c) => c,
                    Err(_) => {
                        entry.refuse(&mut tx, state, "address_not_allowed").await?;
                        tx.commit().await?;
                        return Err(policy_denied("The AI server address is not allowed."));
                    }
                };
                (openai::body(e, p, &input), Some(client))
            }
            (None, Some(p)) if ask.purpose != "transcribe" => {
                (google::text_body(&model, p.text, &input.to_string(), ask.media, p.schema()), None)
            }
            _ => (input, None),
        };
        let ready = entry.open(&mut tx, state, &body, client).await?;
        tx.commit().await?;
        break (ready, key, call_id, masks, model, endpoint.is_some());
    };
    let answer = match ready.send(state, key, Some(place)).await? {
        Ok(answer) => answer,
        Err(f) => {
            // Kept with the job, so that it waits this long however the worker ends its attempt.
            if let Some(seconds) = f.retry_after.filter(|_| f.transient) {
                crate::jobs::wait_for_provider(state, caller.job, seconds).await?;
            }
            let mut err = to_error(f);
            if custom {
                err.message = "The selected AI endpoint failed or returned an incomplete answer.".into()
            }
            return Err(err);
        }
    };
    Ok(Passed { call_id, answer, masks, model })
}

fn to_error(f: Failure) -> AppError {
    let mut e = match (f.code.as_str(), f.transient) {
        ("rate_limit_exceeded" | "quota_exceeded" | "http_429", _) => {
            AppError::new(StatusCode::TOO_MANY_REQUESTS, "model_busy", "Google's limit for this key is reached. Echoes will try again.")
        }
        (_, true) => AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "model_unavailable",
            "Google could not be reached or is not available right now.",
        ),
        ("invalid_output", _) => invalid_output(),
        ("incomplete", _) => AppError::new(StatusCode::BAD_GATEWAY, "model_error", "The model stopped before it was finished."),
        ("authentication" | "permission_denied" | "http_401" | "http_403", _) => AppError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "model_key_refused",
            "Google refused the API key. A platform administrator can check it in Settings.",
        ),
        ("payment_required" | "http_402", _) => {
            AppError::new(StatusCode::UNPROCESSABLE_ENTITY, "model_billing", "Google asks for billing to be set up for this key.")
        }
        _ => AppError::new(StatusCode::UNPROCESSABLE_ENTITY, "model_refused", format!("Google did not accept the request ({}).", f.code)),
    };
    if f.transient {
        e.retry_after = Some(f.retry_after.unwrap_or(15).clamp(1, crate::jobs::LONGEST_WAIT));
    }
    e
}

#[derive(Deserialize)]
pub struct TranscribeMeta {
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub language_hints: Vec<String>,
    #[serde(default)]
    pub diarize: bool,
    pub pass: String,
}

/// "MM:SS", "H:MM:SS" or plain seconds, in milliseconds.
fn clock_ms(text: &str) -> Option<i64> {
    let mut total = 0f64;
    for part in text.trim().trim_end_matches('s').split(':') {
        total = total * 60.0 + part.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)?;
    }
    Some((total * 1000.0).round() as i64)
}

pub async fn transcribe(state: &AppState, caller: &Caller, place: Place, meta: TranscribeMeta, flac: &[u8]) -> Result<Value> {
    // Tamil is not in the transcription model's published list, so the general model takes it.
    let tamil = meta.language_hints.iter().any(|h| google::short_code(h) == "ta");
    let general = tamil != (meta.pass == "second");
    let model = if general { &state.cfg.model_text } else { &state.cfg.model_transcribe }.clone();
    let prompt = if general { prompts::for_purpose("transcribe") } else { None };
    // A length that is missing is taken from the size, or the estimated cost would be next to nothing.
    let audio_ms = if meta.duration_ms > 0 { meta.duration_ms } else { flac.len() as i64 / 16 };
    let ask = Ask {
        media: None,
        purpose: "transcribe",
        model: model.clone(),
        prompt,
        input_sha256: sha256_hex(flac),
        audio_ms: Some(audio_ms),
        glossary: true,
    };
    let build = |terms: &[Term]| {
        let vocabulary: Vec<String> = terms.iter().map(|t| t.term.clone()).collect();
        match prompt {
            Some(p) => {
                let input = json!({"languages_expected": meta.language_hints, "tell_speakers_apart": meta.diarize, "spelling_of_names_and_terms": vocabulary});
                google::text_body(&model, p.text, &input.to_string(), Some(("audio", "audio/flac", &B64.encode(flac))), p.schema())
            }
            None => google::transcribe_body(&model, flac, &meta.language_hints, meta.diarize, &vocabulary),
        }
    };
    let Passed { call_id, answer, .. } = send(state, caller, place, ask, build).await?;
    let limit = if meta.duration_ms > 0 { meta.duration_ms } else { i64::MAX };
    let words: Vec<Value> = if general {
        let output = parse_output(&answer.text).filter(|o| prompts::shape_ok("transcribe", o)).ok_or_else(invalid_output)?;
        let mut last = 0;
        output["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["text"].as_str().is_some_and(|t| !t.trim().is_empty()))
            .map(|e| {
                let at = |k: &str| e[k].as_str().and_then(clock_ms);
                let start = at("start").unwrap_or(last).clamp(last, limit);
                let end = at("end").unwrap_or(start).clamp(start, limit);
                last = start;
                let speaker = meta.diarize.then(|| e["speaker"].clone());
                json!({"text": e["text"], "start_ms": start, "end_ms": end, "speaker": speaker, "language": google::short_code(e["language"].as_str().unwrap_or(""))})
            })
            .collect()
    } else {
        answer
            .words
            .iter()
            .map(|w| json!({"text": w.text, "start_ms": w.start_ms.clamp(0, limit), "end_ms": w.end_ms.max(w.start_ms).clamp(0, limit), "speaker": w.speaker, "language": w.language}))
            .collect()
    };
    let text = if general { words.iter().filter_map(|w| w["text"].as_str()).collect::<Vec<_>>().join(" ") } else { answer.text };
    Ok(json!({"model_call_id": call_id, "model": model, "timing": if general { "segment" } else { "word" }, "words": words, "text": text}))
}

fn invalid_output() -> AppError {
    AppError::new(StatusCode::BAD_GATEWAY, "model_output_invalid", "The model's answer did not have the expected form.")
}
fn parse_output(text: &str) -> Option<Value> {
    let text = text.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```");
    serde_json::from_str(text).ok()
}

fn language_name(code: &str) -> String {
    let name = match code {
        "ms" => "Malay (Bahasa Malaysia)",
        "en" => "English",
        "ta" => "Tamil",
        "zh" | "zh-Hans" => "Chinese (simplified)",
        "zh-Hant" => "Chinese (traditional)",
        "id" => "Indonesian",
        "hi" => "Hindi",
        "ar" => "Arabic",
        "th" => "Thai",
        "vi" => "Vietnamese",
        "bn" => "Bengali",
        "ne" => "Nepali",
        "my" => "Burmese",
        "tl" | "fil" => "Filipino",
        "ur" => "Urdu",
        "yue" => "Cantonese",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "pt" => "Portuguese",
        "it" => "Italian",
        "nl" => "Dutch",
        "ru" => "Russian",
        "uk" => "Ukrainian",
        "pl" => "Polish",
        "cs" => "Czech",
        "ro" => "Romanian",
        "hu" => "Hungarian",
        "el" => "Greek",
        "tr" => "Turkish",
        "sv" => "Swedish",
        "da" => "Danish",
        "no" => "Norwegian",
        "fi" => "Finnish",
        "ja" => "Japanese",
        "ko" => "Korean",
        other => return format!("the language with code {other}"),
    };
    format!("{name} ({code})")
}

pub async fn generate(state: &AppState, caller: &Caller, place: Place, purpose: &str, mut input: Value) -> Result<Value> {
    let prompt = prompts::for_purpose(purpose)
        .filter(|p| p.purpose != "transcribe" && input.is_object())
        .ok_or_else(|| AppError::invalid("Unknown purpose or input."))?;
    let input_sha256 = sha256_hex(canonical(&input).as_bytes());
    let media = if matches!(purpose, "ocr" | "describe_picture") {
        let mime = input["mime"].as_str().filter(|m| matches!(*m, "image/png" | "image/jpeg"));
        let mime = mime.ok_or_else(|| AppError::invalid("OCR takes PNG or JPEG images."))?.to_owned();
        let data = input["image_base64"].as_str().ok_or_else(|| AppError::invalid("The image is missing."))?.to_owned();
        input = if purpose == "ocr" {
            json!({"task": "Copy the text in the image."})
        } else if matches!(input["language"].as_str(), Some("en" | "ms")) {
            json!({"language":input["language"]})
        } else {
            return Err(AppError::invalid("Unsupported picture language."));
        };
        Some((mime, data))
    } else {
        None
    };
    let target = input["target_language"].as_str().unwrap_or("").to_owned();
    for field in ["target_language", "source_language", "language"] {
        if let Some(code) = input[field].as_str() {
            input[field] = language_name(code).into();
        }
    }
    let model = state.cfg.model_text.clone();
    let media = media.as_ref().map(|(mime, data)| ("image", mime.as_str(), data.as_str()));
    let ask =
        Ask { media, purpose, model: model.clone(), prompt: Some(prompt), input_sha256, audio_ms: None, glossary: purpose == "translate" };
    let build = |terms: &[Term]| {
        let mut input = input.clone();
        if purpose == "translate" {
            let all = input["segments"].to_string().to_lowercase();
            let used = terms.iter().filter(|t| all.contains(&t.term.to_lowercase()));
            input["glossary"] =
                used.filter_map(|t| Some(json!({"term": t.term, "translation": t.translations[&target].as_str()?}))).collect();
        }
        input
    };
    let Passed { call_id, answer, masks, model } = send(state, caller, place, ask, build).await?;
    let mut output = parse_output(&answer.text).filter(|o| prompts::shape_ok(purpose, o)).ok_or_else(invalid_output)?;
    if let Some(call) = masks {
        call.restore(&mut output)?;
    }
    prompts::keep_asked(purpose, &mut output);
    if purpose == "translate" {
        prompts::keep_known_lines(&input, &mut output);
    }
    Ok(json!({"model_call_id": call_id, "model": model, "output": output}))
}

/// Checks that the key works, with a request that holds no customer data. It is in the register like any other call.
pub async fn test_key(state: &AppState, key: String, user: Uuid) -> Result<(bool, i64, String)> {
    let schema = json!({"type": "object", "properties": {"ok": {"type": "boolean"}}, "required": ["ok"]});
    let model = state.cfg.model_text.clone();
    let body = google::text_body(&model, "Answer with ok set to true.", "Connection test.", None, schema);
    let entry = Entry {
        endpoint: None,
        masking: json!({"masked":false}),
        id: Uuid::new_v4(),
        department: None,
        item: None,
        job: None,
        requested_by: Some(user),
        classification: None,
        purpose: "key_test".into(),
        model,
        prompt: None,
        input_sha256: sha256_hex(b"Connection test."),
        audio_ms: None,
    };
    let mut tx = Tx::system(state).await?;
    let ready = entry.open(&mut tx, state, &body, None).await?;
    tx.commit().await?;
    let started = Instant::now();
    let result = ready.send(state, key, None).await?;
    let latency = started.elapsed().as_millis() as i64;
    Ok(match result {
        Ok(_) => (true, latency, format!("{} answered.", state.cfg.provider_host())),
        Err(f) => (false, latency, to_error(f).message),
    })
}

#[cfg(test)]
mod tests {
    use super::clock_ms;

    #[test]
    fn clock_times() {
        assert_eq!(clock_ms("01:05"), Some(65_000));
        assert_eq!(clock_ms("1:00:02.5"), Some(3_602_500));
        assert_eq!(clock_ms("12.5s"), Some(12_500));
        assert_eq!(clock_ms("later"), None);
    }
}
