//! The register of model calls: every call is in it before it leaves, with the hash of what is sent and what it may cost.

use crate::common::*;
use serde_json::{Value, json};

fn meta(ms: i64) -> Value {
    json!({"start_ms": 0, "duration_ms": ms, "language_hints": ["ms"], "diarize": true, "pass": "primary"})
}
async fn work(site: &Site, a: &Office) -> Work {
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok();
    site.claim(&["ingest_media"]).await.unwrap()
}
async fn calls(who: &Person, a: &Office) -> Vec<Value> {
    who.get(&format!("/model-calls?department_id={}", a.department)).await.ok()["items"].as_array().unwrap().clone()
}

#[tokio::test]
async fn a_call_is_on_record_before_it_is_sent() {
    // A service that takes the request and never answers, as when Echoes stops in the middle.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", silent.local_addr().unwrap());
    let site = Site::with(&[("GOOGLE_API_BASE", &url)]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let work = work(&site, &a).await;
    let asking = tokio::spawn(async move { work.transcribe(meta(60_000)).await });
    let _open = silent.accept().await.unwrap();
    let list = calls(&a.admin, &a).await;
    assert_eq!((list.len(), list[0]["status"].as_str(), list[0]["output_sha256"].clone()), (1, Some("sent"), Value::Null));
    assert!(list[0]["cost_usd"].as_f64().unwrap() > 0.0 && list[0]["cost_estimated"] == true, "{}", list[0]);
    let log = a.admin.get(&format!("/audit?department_id={}&action=model.call", a.department)).await.ok();
    // What was asked can be one word, so the log holds the hashes only under the key of the item.
    let detail = &log["items"][0]["detail"];
    let (department, item) = (a.department.parse().unwrap(), log["items"][0]["object_id"].as_str().unwrap().parse().unwrap());
    let mut tx = echoes_api::db::Tx::system(&site.state).await.unwrap();
    let key = echoes_api::content::ItemKey::by_id(&mut tx, &site.state, department, item).await.unwrap();
    assert_eq!(detail["request_hmac_sha256"], key.digest(list[0]["request_sha256"].as_str().unwrap()), "{detail}");
    assert!(
        detail["input_hmac_sha256"].is_string() && detail.get("request_sha256").is_none() && detail.get("input_sha256").is_none(),
        "{detail}"
    );
    asking.abort();
}

#[tokio::test]
async fn the_glossary_passes_the_gate_and_is_part_of_the_hash() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let term = |word: &str, class: Option<&str>| {
        let mut v = json!({"department_id": a.department, "term": word, "language": "ms", "translations": {"en": "x"}});
        if let Some(c) = class {
            v["classification"] = c.into();
        }
        v
    };
    assert_eq!(a.operator.post("/glossary", term("Bursa", None)).await.ok()["classification"], "internal");
    a.operator.post("/glossary", term("Operasi Senyap", Some("restricted"))).await.ok();
    let work = work(&site, &a).await;
    assert_eq!(work.transcribe(meta(1000)).await.0, 200);
    let sent = site.google.all()[0].clone();
    let text = String::from_utf8_lossy(&sent.body).into_owned();
    assert!(text.contains("Bursa") && !text.contains("Operasi Senyap"), "{text}");
    let call = calls(&a.admin, &a).await[0].clone();
    assert_eq!((call["status"].as_str(), call["request_sha256"].as_str()), (Some("ok"), Some(sha256(&sent.body).as_str())));
}

#[tokio::test]
async fn calls_that_start_together_share_one_limit() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings": {"daily_cost_cap_usd": 0.01}})).await.ok();
    let work = work(&site, &a).await;
    // Longer than it takes all of them to arrive on a busy machine: a finished call counts with its real, smaller cost.
    site.google.pause(2500);
    let all = futures_util::future::join_all((0..6).map(|_| work.transcribe(meta(3_600_000)))).await;
    let count = |status: u16| all.iter().filter(|r| r.0 == status).count();
    assert_eq!((count(200), count(403), site.google.count()), (1, 5, 1), "{all:?}");
}

#[tokio::test]
async fn attempts_that_broke_off_are_counted_and_called_an_estimate() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let work = work(&site, &a).await;
    assert_eq!(work.transcribe(meta(60_000)).await.0, 200);
    site.google.answer(500, json!({"error": {"code": "internal", "message": "x"}}));
    assert_eq!(work.transcribe(meta(60_000)).await.0, 200);
    site.google.answer(400, json!({"error": {"code": "invalid_request", "message": "x"}}));
    assert_eq!(work.transcribe(meta(60_000)).await.0, 422);
    let list = calls(&a.admin, &a).await;
    let of = |i: usize| (list[i]["cost_usd"].as_f64().unwrap(), list[i]["cost_estimated"].as_bool().unwrap_or(false));
    let (refused, broken, plain) = (of(0), of(1), of(2));
    assert_eq!((refused, plain.1, broken.1), ((0.0, false), false, true));
    assert!(broken.0 > plain.0);
    // Trying the key is a call too, and belongs to no department.
    root.post("/settings/ai/test", json!({})).await.ok();
    let all = root.get("/model-calls").await.ok();
    assert_eq!((all["items"][0]["purpose"].as_str(), all["items"][0]["department_id"].clone()), (Some("key_test"), Value::Null));
    let log = root.get("/audit?platform=true&action=model.outcome").await.ok();
    assert_eq!(log["items"][0]["detail"]["status"], "ok");
}
