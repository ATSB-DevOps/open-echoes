//! The wire format of Google's Interactions API. Every request says store: false, because the service
//! otherwise keeps requests for 55 days.

use super::places::Place;
use crate::crypto::canonical;
use crate::state::AppState;
use crate::util::now;
use axum::body::Bytes;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc2822;

pub struct Word {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker: Option<String>,
    pub language: Option<String>,
}
pub struct Answer {
    pub text: String,
    pub words: Vec<Word>,
    pub input_tokens: i64,
    pub output_tokens: i64,
}
impl Answer {
    /// Covers the text and every word with its times, speaker and language. See CONTRACT section 17 for the exact form.
    pub fn canonical(&self) -> String {
        let words: Vec<Value> = self.words.iter().map(|w| json!([w.text, w.start_ms, w.end_ms, w.speaker, w.language])).collect();
        canonical(&json!({"text": self.text, "words": words}))
    }
}
#[derive(Debug)]
pub struct Failure {
    pub code: String,
    pub retry_after: Option<u64>,
    /// Google takes no more requests for now.
    pub too_many: bool,
    /// Trying again later may help.
    pub transient: bool,
    /// Google may still have charged for the call.
    pub tokens: (i64, i64),
    /// It may have been charged for, and nothing says how much.
    pub uncounted: bool,
}
/// The code can come from the other side, so it is held to the form of a code.
pub(super) fn failure(code: &str, transient: bool) -> Failure {
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric() || "_-.".contains(*c)).take(60).collect();
    let code = if code.is_empty() { "unknown".into() } else { code };
    Failure { code, retry_after: None, too_many: false, transient, tokens: (0, 0), uncounted: false }
}
/// A call with all its attempts.
pub struct Called {
    pub result: Result<Answer, Failure>,
    pub attempts: i32,
    /// How many attempts may have been charged for without a count of tokens.
    pub uncounted: i32,
}

/// Short language code to the tag the transcription model lists. None when it lists none.
fn listed_tag(code: &str) -> Option<&'static str> {
    let code = code.to_ascii_lowercase();
    // Written with other characters than the one form that is listed.
    if code.starts_with("zh-hant") || ["zh-tw", "zh-hk", "zh-mo"].contains(&code.as_str()) {
        return None;
    }
    Some(match short_code(&code).as_str() {
        "ms" => "ms-MY",
        "en" => "en-US",
        "zh" => "cmn-Hans-CN",
        "yue" => "yue-Hant-HK",
        "id" => "id-ID",
        "hi" => "hi-IN",
        "te" => "te-IN",
        "ml" => "ml-IN",
        "th" => "th-TH",
        "vi" => "vi-VN",
        _ => return None,
    })
}
pub fn short_code(tag: &str) -> String {
    match tag.split('-').next().unwrap_or("").to_lowercase().as_str() {
        "cmn" | "zho" | "chi" => "zh".into(),
        "tam" => "ta".into(),
        "msa" | "may" | "zsm" => "ms".into(),
        "eng" => "en".into(),
        code => code.into(),
    }
}

pub fn transcribe_body(model: &str, flac: &[u8], hints: &[String], diarize: bool, vocabulary: &[String]) -> Value {
    let mut mode = json!({"type": "verbatim", "timestamp_granularities": ["word"]});
    if diarize {
        mode["diarization_mode"] = "speaker".into();
    }
    let mut config = json!({"mode": mode});
    let tags: Vec<&str> = hints.iter().filter_map(|h| listed_tag(h)).collect();
    // A hint the model does not list would be an error, and a partial list would exclude a language that is spoken.
    if !tags.is_empty() && tags.len() == hints.len() {
        config["language_codes"] = json!(tags);
    }
    if !vocabulary.is_empty() {
        config["custom_vocabulary"] = json!(vocabulary);
    }
    json!({
        "model": model, "store": false,
        "input": [{"type": "audio", "data": B64.encode(flac), "mime_type": "audio/flac"}],
        "generation_config": {"transcription_config": config}
    })
}

/// `media` is (type, mime type, base64 data).
pub fn text_body(model: &str, instructions: &str, input: &str, media: Option<(&str, &str, &str)>, schema: Value) -> Value {
    let mut content = vec![json!({"type": "text", "text": input})];
    if let Some((kind, mime, data)) = media {
        content.push(json!({"type": kind, "data": data, "mime_type": mime}));
    }
    json!({
        "model": model, "store": false, "system_instruction": instructions, "input": content,
        "response_format": {"type": "text", "mime_type": "application/json", "schema": schema},
        "generation_config": {"thinking_level": "low", "max_output_tokens": 65536}
    })
}

fn offset_ms(v: &Value) -> i64 {
    let seconds = v.as_str().and_then(|s| s.trim_end_matches('s').parse::<f64>().ok()).unwrap_or(0.0);
    (seconds * 1000.0).round() as i64
}

fn read_answer(body: &Value) -> Result<Answer, Failure> {
    let count = |k: &str| body["usage"][k].as_i64().unwrap_or(0);
    let (input_tokens, output_tokens) = (count("total_input_tokens"), count("total_output_tokens") + count("total_thought_tokens"));
    let with_tokens = |mut f: Failure| {
        f.tokens = (input_tokens, output_tokens);
        f
    };
    match body["status"].as_str() {
        Some("completed") => {}
        Some("incomplete") => return Err(with_tokens(failure("incomplete", false))),
        _ => {
            return Err(with_tokens(failure(body["errors"][0]["code"].as_str().unwrap_or("not_completed"), false)));
        }
    }
    let mut answer = Answer { text: String::new(), words: vec![], input_tokens, output_tokens };
    let steps = body["steps"].as_array().into_iter().flatten().filter(|s| s["type"] == "model_output");
    for part in steps.flat_map(|s| s["content"].as_array().into_iter().flatten()).filter(|c| c["type"] == "text") {
        answer.text.push_str(part["text"].as_str().unwrap_or(""));
        for w in part["annotations"].as_array().into_iter().flatten().filter(|a| a["type"] == "word_info") {
            answer.words.push(Word {
                text: w["text"].as_str().unwrap_or("").to_owned(),
                start_ms: offset_ms(&w["start_offset"]),
                end_ms: offset_ms(&w["end_offset"]),
                speaker: w["speaker"].as_str().map(str::to_owned),
                language: w["language_code"].as_str().map(short_code),
            });
        }
    }
    Ok(answer)
}

/// The seconds after which Google allows the next request: from the header, a number or a date, or from the error itself.
pub(super) fn asked_to_wait(header: Option<&str>, answer: &Value) -> Option<u64> {
    let of_header = header.map(str::trim).and_then(|h| {
        let date = || OffsetDateTime::parse(h, &Rfc2822).ok().map(|at| (at - now()).whole_seconds().max(1) as u64);
        h.parse().ok().or_else(date)
    });
    let details = answer["error"]["details"].as_array().into_iter().flatten();
    let of_answer = details.filter_map(|d| d["retryDelay"].as_str()?.strip_suffix('s')?.parse::<f64>().ok());
    let longest = of_answer.filter(|s| s.is_finite() && *s > 0.0).map(|s| s.ceil() as u64).max();
    of_header.max(longest)
}

async fn once(state: &AppState, key: &str, body: Bytes, timeout: Duration) -> Result<Answer, Failure> {
    let sent = state
        .http
        .post(format!("{}/v1beta/interactions", state.cfg.google_base))
        .header("x-goog-api-key", key)
        .timeout(timeout)
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await;
    let response = sent.map_err(|e| {
        let code = if e.is_timeout() { "timeout" } else { "unreachable" };
        Failure { uncounted: !e.is_connect(), ..failure(code, true) }
    })?;
    let status = response.status();
    let header = response.headers().get("retry-after").and_then(|v| v.to_str().ok().map(str::to_owned));
    let answer: Result<Value, _> = response.json().await;
    if status.is_success() {
        return read_answer(&answer.map_err(|_| Failure { uncounted: true, ..failure("bad_response", true) })?);
    }
    // Only the code is kept: Google's message can repeat parts of the request.
    let answer = answer.unwrap_or_default();
    let retry_after = asked_to_wait(header.as_deref(), &answer);
    let number = format!("http_{}", status.as_u16());
    let code = answer["error"]["code"].as_str().unwrap_or(&number);
    let transient = matches!(status.as_u16(), 408 | 429 | 500..=599);
    // A refused request costs nothing. After a fault inside Google that is not certain.
    let too_many = status.as_u16() == 429;
    Err(Failure { retry_after, too_many, uncounted: transient && !too_many, ..failure(code, transient) })
}

const DEADLINE: Duration = Duration::from_secs(270);
/// Seconds without calls after a refusal that names no time.
const PAUSE: u64 = 15;

/// Calls the model, trying again for faults that pass. A refusal because of too many requests holds back every other call too.
pub async fn call(state: &AppState, key: &str, body: Bytes, place: Option<&Place>) -> Called {
    let deadline = place.map_or(DEADLINE, Place::left).min(DEADLINE);
    let started = Instant::now();
    let mut attempt = 1;
    let mut uncounted = 0;
    loop {
        let left = deadline.saturating_sub(started.elapsed());
        let mut result = once(state, key, body.clone(), left.min(Duration::from_secs(240))).await;
        if let Err(f) = &mut result
            && f.too_many
        {
            state.places.pause(*f.retry_after.get_or_insert(PAUSE));
        }
        let Err(f) = &result else {
            return Called { result, attempts: attempt, uncounted };
        };
        uncounted += f.uncounted as i32;
        let wait = f.retry_after.map_or(2f64.powi(attempt - 1) + rand::random::<f64>(), |s| s as f64);
        let wait = wait.max(state.places.paused().as_secs_f64());
        let too_late = started.elapsed().as_secs_f64() + wait + 20.0 > deadline.as_secs_f64();
        if !f.transient || attempt >= 4 || wait > 30.0 || too_late {
            return Called { result, attempts: attempt, uncounted };
        }
        tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        attempt += 1;
    }
}

/// Tokens in and out that a request may come to, for the time before Google has counted them. Meant to be rather
/// too high: about three bytes to a token, 32 tokens for a second of sound and 1200 for a page.
pub fn estimate_tokens(body: &Value, audio_ms: Option<i64>) -> (i64, i64) {
    let parts = || body["input"].as_array().into_iter().flatten();
    let text: usize = parts().filter_map(|p| p["text"].as_str()).map(str::len).sum();
    let around = body["system_instruction"].as_str().map_or(0, str::len) + body["response_format"]["schema"].to_string().len();
    let pages = parts().filter(|p| p["type"] == "image").count() as i64;
    let seconds = audio_ms.unwrap_or(0) / 1000 + 1;
    let sound = if audio_ms.is_some() { seconds } else { 0 };
    ((text + around) as i64 / 3 + sound * 32 + pages * 1200, text as i64 / 3 + sound * 10 + pages * 1200)
}

/// US dollars for one call at list price, thinking included.
pub fn cost_usd(model: &str, input_tokens: i64, output_tokens: i64) -> f64 {
    let (input, output) = if model.starts_with("gemini-transcribe") { (1.25, 7.5) } else { (1.5, 7.5) };
    (input_tokens as f64 * input + output_tokens as f64 * output) / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_never_ask_google_to_keep_anything() {
        let hints = vec!["ms".to_owned(), "en".to_owned()];
        let t = transcribe_body("gemini-transcribe-1", b"x", &hints, true, &["Echoes".into()]);
        assert_eq!(t["store"], false);
        let config = &t["generation_config"]["transcription_config"];
        assert_eq!(config["language_codes"], json!(["ms-MY", "en-US"]));
        assert_eq!(config["mode"]["type"], "verbatim");
        assert_eq!(config["mode"]["diarization_mode"], "speaker");
        let regional = transcribe_body("m", b"x", &["MS-my".into(), "en-GB".into(), "zh-Hans".into()], false, &[]);
        assert_eq!(regional["generation_config"]["transcription_config"]["language_codes"], json!(["ms-MY", "en-US", "cmn-Hans-CN"]));
        assert_eq!(
            (listed_tag("zh-Hant"), listed_tag("ta-IN"), short_code("TA-in").as_str(), short_code("tam").as_str()),
            (None, None, "ta", "ta")
        );
        let unlisted = transcribe_body("m", b"x", &["ms".into(), "xx".into()], false, &[]);
        assert!(unlisted["generation_config"]["transcription_config"].get("language_codes").is_none());
        assert_eq!(text_body("m", "i", "x", None, json!({}))["store"], false);
    }

    #[test]
    fn the_wait_that_google_asks_for() {
        let details = json!({"error": {"details": [{"retryDelay": "34.2s"}, {"@type": "other"}]}});
        assert_eq!(asked_to_wait(Some("120"), &json!({})), Some(120));
        assert_eq!(asked_to_wait(Some("20"), &details), Some(35));
        assert_eq!(asked_to_wait(None, &json!({"error": {"details": [{"retryDelay": "soon"}]}})), None);
        let date = (now() + Duration::from_secs(7200)).format(&Rfc2822).unwrap();
        assert!((7190..=7200).contains(&asked_to_wait(Some(&date), &json!({})).unwrap()));
        assert_eq!(asked_to_wait(Some("Sun, 06 Nov 1994 08:49:37 GMT"), &json!({})), Some(1));
    }

    #[test]
    fn reads_words_and_refuses_unfinished_answers() {
        let mut body = json!({"status": "completed", "usage": {"total_input_tokens": 10, "total_output_tokens": 5, "total_thought_tokens": 2},
            "steps": [{"type": "model_output", "content": [{"type": "text", "text": "selamat pagi", "annotations": [
                {"type": "word_info", "text": "selamat", "speaker": "spk:0", "language_code": "ms-MY", "start_offset": "0.100s", "end_offset": "0.4s"}]}]}]});
        let a = read_answer(&body).unwrap_or_else(|_| panic!());
        assert_eq!((a.words[0].start_ms, a.words[0].end_ms, a.words[0].language.as_deref()), (100, 400, Some("ms")));
        assert_eq!((a.input_tokens, a.output_tokens), (10, 7));
        assert_eq!(a.canonical(), r#"{"text":"selamat pagi","words":[["selamat",100,400,"spk:0","ms"]]}"#);
        body["status"] = "incomplete".into();
        let f = read_answer(&body).err().unwrap();
        assert_eq!((f.code.as_str(), f.tokens), ("incomplete", (10, 7)));
        let said = "The words of a witness ".repeat(9);
        let f = read_answer(&json!({"status": "failed", "errors": [{"code": said}]})).err().unwrap();
        assert!(f.code.len() == 60 && !f.code.contains(' '), "{}", f.code);
        assert_eq!(read_answer(&json!({"status": "failed", "errors": [{"code": "<>"}]})).err().unwrap().code, "unknown");
    }
}
