//! The worker's side and the way to the models.

use crate::common::*;
use serde_json::{Value, json};

fn meta() -> Value {
    json!({"start_ms": 0, "duration_ms": 1000, "language_hints": ["ms"], "diarize": true, "pass": "primary"})
}

#[tokio::test]
async fn the_policy_gate_refuses_in_order_and_records_it() {
    let site = Site::with(&[("GEMINI_KEY_TIER", "")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.operator.upload(&a.workspace, "One", "confidential", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    let department = format!("/departments/{}", a.department);
    let expect = async |reason: &str| {
        let (status, v) = work.transcribe(meta()).await;
        assert_eq!((status, v["error"]["code"].as_str()), (403, Some("policy_denied")), "{reason}: {v}");
        let last = a.admin.get(&format!("/model-calls?department_id={}&status=refused", a.department)).await.ok()["items"][0].clone();
        assert_eq!((last["policy_reason"].as_str(), last["policy_decision"].as_str()), (Some(reason), Some("denied")));
    };
    // Everything is wrong at once; each step repairs the first thing that is named.
    root.patch("/settings/ai", json!({"enabled": false})).await.ok();
    a.admin.patch(&department, json!({"settings": {"ai_enabled": false, "daily_cost_cap_usd": 0.0}})).await.ok();
    expect("ai_disabled").await;
    root.patch("/settings/ai", json!({"enabled": true})).await.ok();
    expect("department_ai_disabled").await;
    a.admin.patch(&department, json!({"settings": {"ai_enabled": true}})).await.ok();
    expect("classification").await;
    a.admin.patch(&department, json!({"settings": {"max_ai_classification": "confidential"}})).await.ok();
    // No tier was declared, which counts as free.
    expect("free_tier").await;
    root.patch("/settings/ai", json!({"tier": "paid"})).await.ok();
    expect("cost_cap").await;
    a.admin.patch(&department, json!({"settings":{"daily_cost_cap_usd":5.0}})).await.ok();
    site.sql(&format!("INSERT INTO model_calls (id, department_id, purpose, provider, host, model, cost_usd, status, policy_decision, input_sha256)
        SELECT gen_random_uuid(), '{}', 'translate', provider, host, 'model', amount, 'ok', 'allowed', repeat('0', 64)
        FROM (VALUES ('google','google',2), ('openai_outside','https://one.test',2), ('openai_outside','https://two.test',1)) v(provider,host,amount)",a.department)).await;
    expect("cost_cap").await;
    assert_eq!(site.google.count(), 0, "nothing was sent");
    a.admin.patch(&department, json!({"settings": {"daily_cost_cap_usd": 6.0}})).await.ok();
    let (status, v) = work.transcribe(meta()).await;
    assert_eq!((status, v["timing"].as_str(), v["words"][0]["start_ms"].as_i64()), (200, Some("word"), Some(100)));
}

#[tokio::test]
async fn without_a_key_nothing_is_sent() {
    let site = Site::with(&[("GEMINI_API_KEY", "")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.operator.upload(&a.workspace, "One", "public", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    assert_eq!(work.transcribe(meta()).await.0, 403);
    assert_eq!(site.count("SELECT count(*) FROM model_calls WHERE policy_reason = 'no_key'").await, 1);
    // A key entered in Settings is sealed, shown by its last four characters and used.
    let step = site.step_up(&root).await;
    root.patch("/settings/ai", json!({"gemini_api_key": "AIzaTestKeyFromSettings9876"})).await.refused(403, "step_up_required");
    let v =
        root.patch("/settings/ai", json!({"gemini_api_key": "AIzaTestKeyFromSettings9876", "tier": "paid", "step_up": step})).await.ok();
    assert_eq!((v["configured"].clone(), v["last4"].as_str(), v["source"].as_str()), (json!(true), Some("9876"), Some("settings")));
    assert_eq!(site.count("SELECT count(*) FROM settings WHERE settings::text LIKE '%FromSettings%'").await, 0);
    assert_eq!(work.transcribe(meta()).await.0, 200);
    assert_eq!(site.google.all()[0].headers["x-goog-api-key"], "AIzaTestKeyFromSettings9876");
}

#[tokio::test]
async fn every_request_to_google_says_not_to_store() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let ask = |list: Value| json!({"purpose": "translate", "input": {"target_language": "en", "before": [], "segments": list}});
    work.call("generate", ask(json!([{"id": "s1", "text": "bila anda bayar"}]))).await;
    let mut tamil = meta();
    tamil["language_hints"] = json!(["ta"]);
    a.operator.upload(&a.workspace, "Two", "internal", b"RIFF").await.ok();
    let second = site.claim(&["ingest_media"]).await.unwrap();
    assert_eq!(second.transcribe(tamil).await.1["timing"], "segment");
    root.post("/settings/ai/test", json!({})).await.ok();
    let all = site.google.all();
    assert!(all.len() >= 4);
    for request in &all {
        let v = request.json();
        assert_eq!((request.path.as_str(), &v["store"]), ("/v1beta/interactions", &json!(false)));
        assert!(!request.body.windows(6).any(|w| w == b"\"uri\":"));
    }
}

#[tokio::test]
async fn a_translation_may_come_back_without_a_line() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let made = a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    assert_eq!(work.context["target_language"], "en");
    let input = json!({"target_language": "en", "segments": [{"id": "s1", "text": "satu"}, {"id": "s2", "text": "dua"}]});
    site.google.answer(200, google_text(r#"{"segments":[{"id":"s2","text":"two"},{"id":"s7","text":"invented"}]}"#));
    let (status, v) = work.call("generate", json!({"purpose": "translate", "input": input})).await;
    assert_eq!((status, &v["output"]), (200, &json!({"segments": [{"id": "s2", "text": "two"}]})), "{v}");
    site.google.answer(200, google_text("not json"));
    let (status, v) = work.call("generate", json!({"purpose": "translate", "input": input})).await;
    assert_eq!((status, v["error"]["code"].as_str()), (502, Some("model_output_invalid")));
    let lines: Vec<Value> = work.context["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| json!({"segment_id": s["id"], "text": "in English", "model_call_id": null}))
        .collect();
    // A source line changes while the translation is made: the translation is marked as out of date.
    let segment = &work.context["segments"][0];
    a.operator
        .patch(&format!("/segments/{}", segment["id"].as_str().unwrap()), json!({"text": "bila awak bayar invois", "expected_revision": 1}))
        .await
        .ok();
    assert_eq!(work.result(json!({"segments": lines})).await.0, 204);
    let id = made["id"].as_str().unwrap();
    let v = a.viewer.get(&format!("/renditions/{id}")).await.ok();
    assert_eq!((v["status"].as_str(), v["stale"].clone(), v["segments"].as_array().unwrap().len()), (Some("done"), json!(true), 2));
    let line = work.context["segments"][1]["id"].as_str().unwrap();
    let v = a.operator.patch(&format!("/renditions/{id}/segments/{line}"), json!({"text": "last March", "expected_revision": 1})).await;
    assert!(v.status < 300);
    assert_eq!(a.viewer.get(&format!("/renditions/{id}")).await.ok()["segments"][1]["edited"], true);
}

#[tokio::test]
async fn googles_faults_are_told_apart() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    // A passing fault is tried again inside the call.
    site.google.answer(500, json!({"error": {"code": "internal", "message": "x"}}));
    assert_eq!(work.transcribe(meta()).await.0, 200);
    assert_eq!(site.count("SELECT max(attempts)::bigint FROM model_call_log").await, 2);
    site.google.answer(400, json!({"error": {"code": "invalid_request", "message": "repeats the secret text"}}));
    assert_eq!(work.transcribe(meta()).await.0, 422);
    site.google.answer(403, json!({"error": {"code": "permission_denied", "message": "x"}}));
    let v = work.transcribe(meta()).await;
    assert_eq!((v.0, v.1["error"]["code"].as_str()), (422, Some("model_key_refused")));
    assert_eq!(site.count("SELECT count(*) FROM system_events WHERE message LIKE '%secret text%'").await, 0);
    assert_eq!(site.count("SELECT count(*) FROM model_call_log WHERE status = 'error' AND error_code IS NOT NULL").await, 2);
}

#[tokio::test]
async fn a_cancelled_job_stays_cancelled() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let job = a.operator.post(&format!("/items/{item}/exports"), json!({"format": "txt"})).await.ok();
    let path = format!("/jobs/{}", job["id"].as_str().unwrap());
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!((work.job["id"].clone(), work.job["kind"].as_str()), (job["id"].clone(), Some("export")));
    assert_eq!(work.call("heartbeat", json!({"progress": 0.2, "stage": "rendering"})).await.1["cancelled"], false);
    let v = a.operator.get(&path).await.ok();
    assert_eq!((v["status"].as_str(), v["stage"].as_str()), (Some("running"), Some("rendering")));
    a.operator.post(&format!("{path}/cancel"), json!({})).await.ok();
    assert_eq!(work.call("heartbeat", json!({"progress": 0.3, "stage": "rendering"})).await.1["cancelled"], true);
    assert_eq!(work.call("fail", json!({"code": "cancelled", "message": "Stopped.", "retryable": true})).await.0, 204);
    let v = a.operator.get(&path).await.ok();
    assert_eq!((v["status"].as_str(), v["error"]["code"].as_str()), (Some("cancelled"), Some("cancelled")));
    assert!(site.claim(&["export"]).await.is_none());
    assert_eq!(work.result(json!({"blob_id": item})).await.0, 410);
    // A person can start it again; the old token is then worth nothing.
    a.operator.post(&format!("{path}/retry"), json!({})).await.ok();
    assert_eq!(work.call("fail", json!({"code": "cancelled", "message": "Stopped.", "retryable": false})).await.0, 410);
    let work = site.claim(&["export"]).await.unwrap();
    let blob = work.blob("export", b"text").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    assert_eq!(a.operator.get(&format!("/exports/{}/file", job["id"].as_str().unwrap())).await.body.as_ref(), b"text");
}

#[tokio::test]
async fn leases_run_out_and_jobs_are_tried_three_times() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let id = a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok()["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    assert!(site.claim(&["ingest_media"]).await.is_none(), "a job is given out once");
    site.sql("UPDATE jobs SET lease_until = now() - interval '1 second'").await;
    assert_eq!(work.transcribe(meta()).await.0, 410);
    echoes_api::jobs::sweep(&site.state).await.unwrap();
    for _ in 0..2 {
        site.sql("UPDATE jobs SET run_after = now() WHERE status = 'queued'").await;
        let work = site.claim(&["ingest_media"]).await.unwrap();
        assert_eq!(
            work.call(
                "fail",
                json!({"code": "media_unreadable", "message": "This file could not be read as audio or video.", "retryable": true})
            )
            .await
            .0,
            204
        );
    }
    let v = a.operator.get(&format!("/items/{id}")).await.ok();
    assert_eq!((v["status"].as_str(), v["error"]["code"].as_str()), (Some("failed"), Some("media_unreadable")));
}

#[tokio::test]
async fn a_job_reaches_only_its_own_files_and_needs_its_token() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF one").await.ok();
    a.operator.upload(&a.workspace, "Two", "internal", b"RIFF two").await.ok();
    let (one, two) = (site.claim(&["ingest_media"]).await.unwrap(), site.claim(&["ingest_media"]).await.unwrap());
    let source = |w: &Work| w.context["source_blob_id"].as_str().unwrap().to_owned();
    assert_eq!(one.fetch(&source(&one)).await.1.as_ref(), b"RIFF one");
    assert_eq!(one.fetch(&source(&two)).await.0, 404);
    let http = reqwest::Client::new();
    let url = format!("{}/internal/jobs/claim", site.internal);
    assert_eq!(
        http.post(&url).bearer_auth("wrong").json(&json!({"worker_id": "x", "kinds": ["export"]})).send().await.unwrap().status(),
        401
    );
    // The worker API is not on the public port.
    let public = site.browser();
    assert_eq!(public.send(public.request("POST", "//internal/jobs/claim").json(&json!({}))).await.status, 405);
    // A result that names a call of another job is refused.
    let call = two.transcribe(meta()).await.1["model_call_id"].clone();
    let playback = one.blob("playback", b"x").await;
    let result = json!({"duration_ms": 1, "playback_blob_id": playback, "peaks": [], "step_ms": 50, "languages": [], "segments": [{"start_ms": 0, "end_ms": 1, "speaker": null, "language": "ms", "text": "a", "words": [], "flags": [], "model_call_id": call}]});
    assert!(one.result(result).await.0 >= 400);
}

#[tokio::test]
async fn the_broker_restores_only_the_codes_of_this_line() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let url = format!("/departments/{}/mask-rules", a.department);
    a.admin.post(&url, json!({"rules":{"always":{"Jasmin Malik":"name"},"never":[],"patterns":{}}})).await.ok();
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind":"translation","language":"en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let source = "Jasmin Malik 😀 e\u{301} ⟦1⟧ שלום [PERSON_1A] Jasmin Malik";
    let ask = |lang: &str| json!({"purpose":"translate","input":{"target_language":lang,"before":["Jasmin Malik"],"heading":"Jasmin Malik","segments":[{"id":"s1","text":source,"disputed":["Jasmin Malik"]}]}});
    let (status, _) = work.call("generate", ask("ms")).await;
    assert_eq!(status, 200);
    let request = site.google.all().last().unwrap().json();
    let payload: Value = serde_json::from_str(request["input"][0]["text"].as_str().unwrap()).unwrap();
    let line = &payload["segments"][0]["text"];
    assert!(!payload.to_string().contains("Jasmin"));
    assert!(line.as_str().unwrap().contains("[LITERAL_"));
    for lang in ["ms", "en", "zh", "ta"] {
        site.google.answer(200, google_text(&json!({"segments":[{"id":"s1","text":line}]}).to_string()));
        let (status, v) = work.call("generate", ask(lang)).await;
        assert_eq!(status, 200);
        assert_eq!(v["output"]["segments"][0]["text"], source);
    }
    for body in site.google.all() {
        assert!(!String::from_utf8_lossy(&body.body).contains("Jasmin"));
    }
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings":{"mask_before_ai":false}})).await.ok();
    site.google.answer(200, google_text(&json!({"segments":[{"id":"s1","text":source}]}).to_string()));
    let (_, v) = work.call("generate", ask("en")).await;
    assert_eq!(v["output"]["segments"][0]["text"], source);
}

#[tokio::test]
async fn concurrent_text_calls_keep_one_code_list_and_changes_are_detected() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind":"translation","language":"en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let line = json!({"purpose":"translate","input":{"target_language":"en","segments":[{"id":"s1","text":"Call 012-5556789."}]}});
    let (first, second) = tokio::join!(work.call("generate", line.clone()), work.call("generate", line));
    assert_eq!((first.0, second.0), (200, 200));
    let calls = site.google.all();
    let mut pair = calls.iter().rev().take(2).map(|c| c.json()["input"].clone());
    let one = pair.next().unwrap();
    assert!(one.to_string().contains("[PHONE_"));
    assert_eq!(one, pair.next().unwrap());
    assert_eq!(site.count("SELECT count(*) FROM item_masks").await, 1);
    let read = a.operator.get(&format!("/items/{item}")).await.ok();
    let request = json!({"expected_version":read["transcript_version"]});
    let path = format!("/items/{item}/masks");
    let list = a.operator.post(&path, request.clone()).await.ok();
    let mut edit = request;
    edit["version"] = list["version"].clone();
    edit["value"] = "invois".into();
    edit["kind"] = "name".into();
    a.operator.post(&path, edit).await.ok();
    assert_eq!(
        a.operator
            .post(&format!("/items/{item}/exports"), json!({"format":"txt","redacted":true,"mask_version":list["version"]}))
            .await
            .status,
        409
    );
    assert!(site.program(&["verify-audit"], &[]).await.0);
    site.tamper("UPDATE item_masks SET detail_sealed='\\x00' WHERE author_id IS NOT NULL").await;
    assert!(!site.program(&["verify-audit"], &[]).await.0);
}

/// An explicit measurement like the queue benchmark. Keep the lease while a thousand lines go through the broker.
#[tokio::test]
async fn time_a_thousand_lines() {
    if std::env::var_os("ECHOES_MEASURE_PII").is_none() {
        return;
    }
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind":"translation","language":"en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    for pass in 1..=2 {
        let start = std::time::Instant::now();
        for batch in 0..40 {
            let lines:Vec<Value>=(1..=25).map(|i|json!({"id":format!("s{i}"),"text":format!("Encik Amir bin Yusuf telefon 012-5556789 pada hari ke-{}.",batch*25+i)})).collect();
            assert_eq!(work.call("heartbeat", json!({"stage":"translating","progress":0.1})).await.0, 200);
            let result = work.call("generate", json!({"purpose":"translate","input":{"target_language":"en","segments":lines}})).await;
            assert_eq!(result.0, 200);
        }
        eprintln!("Pass {pass}, {} seconds", start.elapsed().as_secs_f64());
    }
}

#[tokio::test]
async fn the_policy_and_the_department_switch_precede_the_finder() {
    let site = Site::with(&[("ECHOES_PII_URL", "http://127.0.0.1:0")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind":"translation","language":"en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let ask = json!({"purpose":"translate","input":{"target_language":"en","segments":[{"id":"s1","text":"017-5551234"}]}});
    let before = site.google.all().len();
    assert_eq!(work.call("generate", ask.clone()).await.0, 503);
    let path = format!("/departments/{}", a.department);
    assert!(root.patch(&path, json!({"settings":{"mask_before_ai":false}})).await.status >= 400);
    a.admin.patch(&path, json!({"settings":{"ai_enabled":false}})).await.ok();
    let refused = work.call("generate", ask.clone()).await;
    assert!((400..500).contains(&refused.0));
    assert_eq!(site.google.all().len(), before);
    assert_eq!(site.count("SELECT count(*) FROM item_masks").await, 0);
    a.admin.patch(&path, json!({"settings":{"ai_enabled":true,"mask_before_ai":false}})).await.ok();
    assert_eq!(work.call("generate", ask).await.0, 200);
    assert_eq!(site.google.all().len(), before + 1);
}

#[tokio::test]
async fn transcription_can_pass_while_the_department_waits_for_the_finder() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let site = Site::with(&[("ECHOES_PII_URL", &url)]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind":"translation","language":"en"})).await.ok();
    let text = site.claim(&["translate"]).await.unwrap();
    a.operator.upload(&a.workspace, "Two", "internal", b"RIFF").await.ok();
    let sound = site.claim(&["ingest_media"]).await.unwrap();
    let waiting = text
        .call("generate", json!({"purpose":"translate","input":{"target_language":"en","segments":[{"id":"s1","text":"Good morning."}]}}));
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let resume = std::sync::Arc::new(tokio::sync::Notify::new());
    let handler = {
        let entered = entered.clone();
        let resume = resume.clone();
        move || async move {
            entered.notify_one();
            resume.notified().await;
            axum::Json(json!({"version":"0.5.0/443d26d654e0324125a96bebd8e796c14ff2efe6","texts":[{"id":0,"spans":[]}]}))
        }
    };
    let server = tokio::spawn(async move {
        axum::serve(listener, axum::Router::new().route("/find", axum::routing::post(handler))).await.unwrap();
    });
    let check = async {
        entered.notified().await;
        assert_eq!(sound.transcribe(meta()).await.0, 200);
        let rules = format!("/departments/{}/mask-rules", a.department);
        a.admin.post(&rules, json!({"rules":{"always":{"morning":"name"},"never":[],"patterns":{}}})).await.ok();
        resume.notify_one();
    };
    let (response, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async { tokio::join!(waiting, check) }).await.unwrap();
    server.abort();
    assert_eq!(response.0, 200);
    let body = site.google.all().last().unwrap().json()["input"].to_string();
    assert!(!body.contains("morning") && body.contains("[PERSON_"));
}

#[tokio::test]
async fn keyless_text_endpoint_is_pinned_masked_and_registered() {
    let site = Site::with(&[("GEMINI_API_KEY", ""), ("ECHOES_LOCAL_AI_HOSTS", "127.0.0.1")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let endpoint = json!({"name":"local","url":site.google.url,"model":"tiny","local":true,"purposes":["translate"]});
    root.patch("/settings/ai", json!({"endpoints":[endpoint]})).await.refused(403, "step_up_required");
    let save =
        async |endpoints: Value| root.patch("/settings/ai", json!({"endpoints":endpoints,"step_up":site.step_up(&root).await})).await.ok();
    save(json!([endpoint])).await;
    let answer = json!({"choices":[{"finish_reason":"stop","message":{"content":r#"{"segments":[{"id":"s1","text":"hello"}]}"#}}],"usage":{"prompt_tokens":10,"completion_tokens":5}});
    site.google.answer(200, json!({"data":[{"id":"tiny"}]}));
    site.google.answer(200, answer.clone());
    let test = root.post("/settings/ai/test?endpoint=local", json!({})).await.ok();
    assert_eq!(test["ok"], true, "{test}");
    assert_eq!(site.google.all()[0].path, "/v1/models");
    assert_eq!(
        site.count(
            "SELECT count(*) FROM model_calls WHERE department_id IS NULL AND provider='openai_local' AND request_sha256 IS NOT NULL"
        )
        .await,
        2
    );
    let item = a.operator.upload_as(&a.workspace, "A", "internal", "a.pdf", b"pdf").await.ok();
    assert_eq!(site.claim(&["ingest_document"]).await.unwrap().result(json!({"segments":[{"text":"A"}]})).await.0, 204);
    let d = format!("/departments/{}", a.department);
    a.admin
        .patch(&d, json!({"settings":{"max_ai_classification":"public","max_local_ai_classification":"public","daily_cost_cap_usd":0}}))
        .await
        .ok();
    a.admin.post(&format!("{d}/mask-rules"), json!({"rules":{"always":{"Jasmin Malik":"name"},"never":[],"patterns":{}}})).await.ok();
    for (word, class) in [("satu", "internal"), ("dua", "restricted")] {
        a.operator
            .post(
                "/glossary",
                json!({"department_id":a.department,"term":word,"language":"ms","translations":{"en":word},"classification":class}),
            )
            .await
            .ok();
    }
    a.operator
        .post(&format!("/items/{}/renditions", item["id"].as_str().unwrap()), json!({"kind":"translation","language":"en"}))
        .await
        .ok();
    let job = site.claim(&["translate"]).await.unwrap();
    let ask = json!({"purpose":"translate","input":{"target_language":"en","segments":[{"id":"s1","text":"Jasmin Malik satu dua"}]}});
    assert_eq!(job.call("generate", ask.clone()).await.0, 403);
    assert_eq!(
        site.count(
            "SELECT count(*) FROM model_calls WHERE provider='openai_local' AND policy_reason='classification' AND request_sha256 IS NULL"
        )
        .await,
        1
    );
    a.admin.patch(&d, json!({"settings":{"max_local_ai_classification":"internal"}})).await.ok();
    site.state.places.pause(600);
    site.google.answer(200, answer);
    let (status, v) = job.call("generate", ask.clone()).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["model"], "tiny");
    let seen = site.google.all().pop().unwrap();
    assert_eq!(seen.path, "/v1/chat/completions");
    assert!(!seen.headers.contains_key("authorization"));
    let wire = seen.json();
    assert_eq!(wire["response_format"]["type"], "json_schema");
    assert!(!wire.to_string().contains("Jasmin"));
    let input: Value = serde_json::from_str(wire["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(input["glossary"].as_array().unwrap().len(), 1);
    assert_eq!(site.text("SELECT request_sha256 FROM model_call_log WHERE job_id IS NOT NULL AND status='ok'").await, sha256(&seen.body));
    assert_eq!(site.count("SELECT count(*) FROM model_call_log WHERE provider='openai_local' AND cost_usd=0 AND input_tokens=10").await, 2);
    save(json!([])).await;
    site.state.places.resume();
    assert_eq!(job.call("generate", ask).await.0, 403);
    assert_eq!(
        site.count("SELECT count(*) FROM model_calls WHERE policy_reason='destination_changed' AND provider='openai_local'").await,
        1
    );
    assert_eq!(site.google.count(), 3);
}

#[tokio::test]
async fn endpoint_keys_stay_with_the_address_and_non_text_jobs_are_rejected() {
    let site = Site::with(&[("ECHOES_LOCAL_AI_HOSTS", "127.0.0.1")]).await;
    let root = site.setup().await;
    let mut e =
        json!({"name":"server","url":site.google.url,"api_key":"secret-for-text","model":"tiny","local":true,"purposes":["summary"]});
    let save =
        async |endpoint: &Value| root.patch("/settings/ai", json!({"step_up":site.step_up(&root).await,"endpoints":[endpoint]})).await;
    let saved = save(&e).await.ok();
    assert_eq!(saved["endpoints"][0]["has_key"], true);
    assert!(!saved.to_string().contains("secret-for-text"));
    assert_eq!(site.count("SELECT count(*) FROM settings WHERE value::text LIKE '%secret-for-text%'").await, 0);
    e = saved["endpoints"][0].clone();
    e["url"] = json!(site.mail.url);
    assert_eq!(save(&e).await.ok()["endpoints"][0]["has_key"], false);
    e["purposes"] = json!(["ocr"]);
    assert!(save(&e).await.status >= 400);
}

#[tokio::test]
async fn a_failed_or_reassigned_server_never_sends_text_to_google() {
    let site = Site::with(&[("ECHOES_LOCAL_AI_HOSTS", "127.0.0.1")]).await;
    let root = site.setup().await;
    let office = site.office(&root, "Alpha").await;
    let item = site.recording(&office.operator, &office.workspace, "one", "internal").await;
    let before = site.google.count();
    let endpoint = json!({"name":"first","url":site.mail.url,"model":"tiny","local":true,"purposes":["translate"]});
    root.patch("/settings/ai", json!({"endpoints":[endpoint],"step_up":site.step_up(&root).await})).await.ok();
    office.operator.post(&format!("/items/{item}/renditions"), json!({"kind":"translation","language":"en"})).await.ok();
    let job = site.claim(&["translate"]).await.unwrap();
    let ask = json!({"purpose":"translate","input":{"target_language":"en","segments":[{"id":"s1","text":"satu"}]}});
    for (reason, refusal, status) in [("length", None, 502), ("stop", Some("blocked"), 422)] {
        site.mail.answer(200, json!({"choices":[{"finish_reason":reason,"message":{"refusal":refusal,"content":"{\"segments\":[]}"}}]}));
        assert_eq!(job.call("generate", ask.clone()).await.0, status);
    }
    assert_eq!(site.count("SELECT count(*) FROM model_call_log WHERE provider='openai_local' AND status='error' AND error_code IN ('incomplete','refused')").await,2);
    root.patch("/settings/ai", json!({"endpoints":[],"step_up":site.step_up(&root).await})).await.ok();
    assert_eq!(job.call("generate", ask).await.0, 403);
    assert_eq!(site.google.count(), before);
    let id = job.job["id"].as_str().unwrap();
    assert_eq!(job.call("fail", json!({"code":"policy_denied","message":"Destination changed.","retryable":false})).await.0, 204);
    office.operator.post(&format!("/jobs/{id}/retry"), json!({})).await.ok();
    assert_eq!(site.count(&format!("SELECT count(*) FROM jobs WHERE id='{id}' AND endpoint IS NULL AND status='queued'")).await, 1);
}

#[tokio::test]
async fn restricted_local_work_requires_confirmation_even_with_a_restricted_ceiling() {
    let site = Site::with(&[("ECHOES_LOCAL_AI_HOSTS", "127.0.0.1")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "one", "internal").await;
    a.operator.patch(&format!("/items/{item}"), json!({"classification":"restricted"})).await.ok();
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings":{"max_local_ai_classification":"restricted"}})).await.ok();
    let save = async |confirmed: bool| {
        let endpoint =
            json!({"name":"local","url":site.google.url,"model":"tiny","local":true,"confirmed":confirmed,"purposes":["translate"]});
        root.patch("/settings/ai", json!({"endpoints":[endpoint],"step_up":site.step_up(&root).await})).await.ok();
    };
    save(false).await;
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind":"translation","language":"en"})).await.ok();
    let job = site.claim(&["translate"]).await.unwrap();
    let ask = json!({"purpose":"translate","input":{"target_language":"en","segments":[{"id":"s1","text":"satu"}]}});
    assert_eq!(job.call("generate", ask.clone()).await.0, 403);
    assert_eq!(site.count("SELECT count(*) FROM model_calls WHERE provider='openai_local' AND policy_reason='classification'").await, 1);
    save(true).await;
    let path = format!("/jobs/{}", job.job["id"].as_str().unwrap());
    a.operator.post(&format!("{path}/cancel"), json!({})).await.ok();
    a.operator.post(&format!("{path}/retry"), json!({})).await.ok();
    let retry = site.claim(&["translate"]).await.unwrap();
    site.google
        .answer(200, json!({"choices":[{"finish_reason":"stop","message":{"content":r#"{"segments":[{"id":"s1","text":"one"}]}"#}}]}));
    assert_eq!(retry.call("generate", ask).await.0, 200);
}
