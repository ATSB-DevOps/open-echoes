//! Whose turn it is in the queue, several workers, and how many calls go to Google at once. CONTRACT section 40.

use crate::batches::{announce, send_file};
use crate::common::*;
use echoes_api::db::Tx;
use echoes_api::jobs::{self, queue};
use echoes_api::measures::alerts::missing_workers;
use echoes_api::measures::health;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn meta() -> Value {
    json!({"start_ms": 0, "duration_ms": 1000, "language_hints": ["ms"], "diarize": true, "pass": "primary"})
}
async fn add(who: &Person, office: &Office, title: &str) -> String {
    who.upload(&office.workspace, title, "internal", b"RIFF").await.ok()["id"].as_str().unwrap().to_owned()
}
async fn next(site: &Site) -> String {
    let work = site.claim(&["ingest_media"]).await.expect("a job is waiting");
    work.context["item"]["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn departments_and_people_take_turns_and_batches_come_last() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let batch = announce(&a.operator, &a, &["1.wav", "2.wav", "3.wav"]).await;
    let mut files = vec![];
    for n in 0..3 {
        files.push(send_file(&site, &a.operator, &batch, n, b"RIFF").await);
    }
    let beta_batch = announce(&b.operator, &b, &["1.wav"]).await;
    let beta_file = send_file(&site, &b.operator, &beta_batch, 0, b"RIFF").await;
    // The first file of the batch is under way when others come.
    assert_eq!(next(&site).await, files[0]);
    let a1 = add(&a.operator, &a, "one").await;
    let a2 = add(&a.operator, &a, "two").await;
    let a3 = add(&a.admin, &a, "of somebody else").await;
    let b1 = add(&b.operator, &b, "one").await;
    let mut order = vec![];
    for _ in 0..7 {
        order.push(next(&site).await);
    }
    // Beta was never served. Then Alpha, whose people take turns; then the batches, with the department served longest ago first.
    let wanted = [&b1, &a1, &a3, &a2, &beta_file, &files[1], &files[2]];
    assert_eq!(order.iter().collect::<Vec<_>>(), wanted);
    assert!(site.claim(&["ingest_media"]).await.is_none());
}

#[tokio::test]
async fn two_workers_that_ask_at_the_same_moment_serve_two_lanes() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let mut lanes = vec![];
    for names in [vec!["1.wav", "2.wav"], vec!["1.wav"]] {
        let batch = announce(&a.operator, &a, &names).await;
        for n in 0..names.len() {
            send_file(&site, &a.operator, &batch, n, b"RIFF").await;
        }
        lanes.push(batch["id"].as_str().unwrap().to_owned());
    }
    let kinds = ["ingest_media".to_owned()];
    let (mut one, mut two) = (Tx::system(&site.state).await.unwrap(), Tx::system(&site.state).await.unwrap());
    // Both have begun before either has chosen, and the second asks before the first is through.
    let first = jobs::take(&mut one, &site.state, "one", &kinds, b"one").await.unwrap().unwrap();
    let second = async { jobs::take(&mut two, &site.state, "two", &kinds, b"two").await.unwrap().unwrap() };
    let release = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        one.commit().await.unwrap();
    };
    let (second, ()) = tokio::join!(second, release);
    two.commit().await.unwrap();
    let lane = async |id: uuid::Uuid| site.text(&format!("SELECT lane::text FROM jobs WHERE id = '{id}'")).await;
    assert_eq!([lane(first.id).await, lane(second.id).await], [lanes[0].clone(), lanes[1].clone()]);
}

#[tokio::test]
async fn whoever_is_not_served_moves_up_and_nothing_waits_for_ever() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let batch = announce(&a.operator, &a, &["1.wav", "2.wav"]).await;
    let first = send_file(&site, &a.operator, &batch, 0, b"RIFF").await;
    send_file(&site, &a.operator, &batch, 1, b"RIFF").await;
    add(&a.operator, &a, "one").await;
    let wait = async |minutes: i32| {
        site.sql(&format!("UPDATE jobs SET run_after = now() - interval '{minutes} minutes' WHERE class = 3")).await;
        let mut tx = Tx::system(&site.state).await.unwrap();
        let lanes = queue::lanes(&mut tx, &site.state, &["ingest_media".into()]).await.unwrap();
        let (_, oldest) = health::queue(&mut tx, &site.state).await.unwrap();
        (lanes[0].class, (oldest.unwrap() / 60.0) as i32)
    };
    // After 29 minutes it is one step behind what people asked for, after 31 level with that, and served longest ago.
    assert_eq!(wait(29).await, (queue::ASKED, 29));
    assert_eq!(wait(31).await, (queue::BATCH, 31));
    assert_eq!(next(&site).await, first);
    // Being served starts the time again, for the order and for the alert, however long its second file has been there.
    assert_eq!(wait(31).await, (queue::ASKED, 0));
}

#[tokio::test]
async fn what_follows_a_file_belongs_with_it_and_what_somebody_asks_for_goes_first() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let mut body = crate::batches::new_batch(&a, &["1.wav"]);
    body["options"] = json!({"translate_to": ["en"]});
    let batch = a.operator.post("/batches", body).await.ok();
    let item = send_file(&site, &a.operator, &batch, 0, b"RIFF").await;
    site.transcribed(&item).await;
    let single = a.operator.upload(&a.workspace, "one", "internal", b"RIFF").await.ok()["id"].as_str().unwrap().to_owned();
    site.sql(&format!("UPDATE items SET options = options || '{{\"translate_to\": [\"en\"]}}' WHERE id = '{single}'")).await;
    site.transcribed(&single).await;
    a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "summary", "language": "en"})).await.ok();
    let class = async |item: &str, kind: &str| {
        let sql = format!(
            "SELECT class || ' ' || (lane = '{}') FROM jobs WHERE item_id = '{item}' AND kind = '{kind}'",
            batch["id"].as_str().unwrap()
        );
        site.text(&sql).await
    };
    assert_eq!(class(&item, "ingest_media").await, "3 true");
    assert_eq!(class(&item, "translate").await, "3 true");
    assert_eq!(class(&item, "summary").await, "0 false");
    assert_eq!(class(&single, "ingest_media").await, "0 false");
    assert_eq!(class(&single, "translate").await, "2 false");
    // An administrator lets the batch go before what Echoes does by itself; an operator may not.
    let path = format!("/batches/{}", batch["id"].as_str().unwrap());
    a.operator.patch(&path, json!({"urgent": true})).await.refused(403, "forbidden");
    assert_eq!(a.admin.patch(&path, json!({"urgent": true})).await.ok()["urgent"], true);
    assert_eq!(class(&item, "translate").await, "1 true");
    let mut order = vec![];
    for _ in 0..3 {
        let work = site.claim(&["translate", "summary"]).await.unwrap();
        order.push(site.text(&format!("SELECT item_id::text FROM jobs WHERE id = '{}'", work.job["id"].as_str().unwrap())).await == item);
    }
    assert_eq!(order, [true, true, false]);
}

#[tokio::test]
async fn a_batch_waits_at_the_cost_limit_and_a_single_file_is_refused() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let batch = announce(&a.operator, &a, &["1.wav", "2.wav"]).await;
    let first = send_file(&site, &a.operator, &batch, 0, b"RIFF").await;
    send_file(&site, &a.operator, &batch, 1, b"RIFF").await;
    let path = format!("/batches/{}", batch["id"].as_str().unwrap());
    let cap = async |usd: f64| {
        a.admin.patch(&format!("/departments/{}", a.department), json!({"settings": {"daily_cost_cap_usd": usd}})).await.ok()
    };
    let work = site.claim(&["ingest_media"]).await.unwrap();
    assert_eq!(work.context["item"]["id"], first);
    assert_eq!(a.viewer.get(&path).await.ok()["waits"], Value::Null);
    cap(0.0).await;
    // The job goes back without having failed or used up an attempt, and nothing of the batch is given out.
    let (status, v) = work.transcribe(meta()).await;
    assert_eq!((status, v["error"]["code"].as_str()), (410, Some("lease_lost")));
    assert_eq!(site.count("SELECT count(*) FROM jobs WHERE status = 'queued' AND attempt = 0 AND token_hash IS NULL").await, 2);
    assert!(site.claim(&["ingest_media"]).await.is_none());
    let v = a.viewer.get(&path).await.ok();
    assert_eq!((v["waits"]["reason"].as_str(), v["counts"]["received"].as_i64()), (Some("cost_cap"), Some(2)));
    let mut tx = Tx::system(&site.state).await.unwrap();
    site.sql("UPDATE jobs SET run_after = now() - interval '5 hours'").await;
    assert_eq!(health::queue(&mut tx, &site.state).await.unwrap(), (2, None), "what waits for the limit is not stuck");
    drop(tx);
    add(&a.operator, &a, "one").await;
    let single = site.claim(&["ingest_media"]).await.unwrap();
    assert_eq!(single.transcribe(meta()).await.1["error"]["code"], "policy_denied");
    cap(5.0).await;
    let work = site.claim(&["ingest_media"]).await.unwrap();
    assert_eq!(work.transcribe(meta()).await.0, 200);
    // One that has used up the whole limit by itself would do so every day.
    cap(0.000001).await;
    assert_eq!(work.transcribe(meta()).await.1["error"]["code"], "policy_denied");
}

#[tokio::test]
async fn while_google_refuses_nobody_calls_and_batches_wait() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let batch = announce(&a.operator, &a, &["1.wav"]).await;
    send_file(&site, &a.operator, &batch, 0, b"RIFF").await;
    add(&a.operator, &a, "one").await;
    add(&a.operator, &a, "two").await;
    let (one, two) = (site.claim(&["ingest_media"]).await.unwrap(), site.claim(&["ingest_media"]).await.unwrap());
    // The refusal that one job gets holds for the other too.
    site.google.answer(429, json!({"error": {"code": "rate_limit_exceeded", "details": [{"retryDelay": "2s"}]}}));
    let started = Instant::now();
    let waiting = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        two.transcribe(meta()).await.0
    };
    assert_eq!(tokio::join!(async { one.transcribe(meta()).await.0 }, waiting), (200, 200));
    assert!(started.elapsed() >= Duration::from_secs(2));
    assert_eq!(site.google.count(), 3);
    // For longer than a call may wait: said at once, and the attempt does not count.
    site.state.places.pause(600);
    let (status, v) = one.transcribe(meta()).await;
    assert_eq!((status, v["error"]["code"].as_str()), (503, Some("model_busy")));
    assert_eq!(site.google.count(), 3);
    assert_eq!(one.call("fail", json!({"code": "model_busy", "message": "x", "retryable": true})).await.0, 204);
    assert_eq!(
        site.count("SELECT count(*) FROM jobs WHERE status = 'queued' AND attempt = 0 AND run_after > now() + interval '9 minutes'").await,
        1
    );
    assert!(site.claim(&["ingest_media"]).await.is_none(), "the batch waits");
    let v = a.viewer.get(&format!("/batches/{}", batch["id"].as_str().unwrap())).await.ok();
    assert_eq!(v["waits"]["reason"], "provider");
}

#[tokio::test]
async fn calls_to_google_are_limited_for_all_workers_together() {
    let site = Site::with(&[("ECHOES_GOOGLE_PARALLEL", "2")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let mut work = vec![];
    for n in 0..3 {
        add(&a.operator, &a, &format!("{n}")).await;
        work.push(site.claim(&["ingest_media"]).await.unwrap());
    }
    site.google.pause(400);
    let started = Instant::now();
    let calls = work.iter().flat_map(|w| [w.transcribe(meta()), w.transcribe(meta())]);
    assert!(futures_util::future::join_all(calls).await.iter().all(|c| c.0 == 200));
    assert!(started.elapsed() >= Duration::from_millis(1200), "six calls, two at a time: {:?}", started.elapsed());
}

#[tokio::test]
async fn one_of_several_workers_is_missed_unless_it_said_goodbye() {
    let site = Site::new().await;
    site.setup().await;
    let claim = async |worker: &str, stopping: bool| {
        let body = json!({"worker_id": worker, "kinds": if stopping { json!([]) } else { json!(["export"]) }, "stopping": stopping});
        let url = format!("{}/internal/jobs/claim", site.internal);
        assert_eq!(reqwest::Client::new().post(url).bearer_auth(WORKER_SECRET).json(&body).send().await.unwrap().status(), 204);
    };
    let missing = async || missing_workers(&mut Tx::system(&site.state).await.unwrap()).await.unwrap().map(|m| m.0);
    assert_eq!(missing().await, Some(true));
    for w in ["one", "two", "three"] {
        claim(w, false).await;
    }
    assert_eq!(missing().await, None);
    claim("one", true).await;
    site.sql("UPDATE worker_heartbeats SET last_seen = now() - interval '4 minutes' WHERE worker_id <> 'three'").await;
    assert_eq!(site.count("SELECT count(*) FROM worker_heartbeats").await, 2);
    assert_eq!(missing().await, Some(false));
    claim("two", false).await;
    assert_eq!(missing().await, None);
    site.sql("UPDATE worker_heartbeats SET last_seen = now() - interval '25 hours' WHERE worker_id = 'two'").await;
    assert_eq!(missing().await, None);
}

/// Not in the usual run: cargo test -p echoes-api --test api -- --ignored --nocapture a_claim_costs. The figures are in docs/DEVELOPMENT.md.
#[tokio::test]
#[ignore = "makes 100,000 jobs"]
async fn a_claim_costs_the_same_with_a_hundred_thousand_jobs() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let measure = async |what: &str| {
        site.sql("ANALYZE jobs").await;
        let mut times = vec![];
        for _ in 0..50 {
            let mut tx = Tx::system(&site.state).await.unwrap();
            let started = Instant::now();
            jobs::take(&mut tx, &site.state, "w", &jobs::KINDS.map(str::to_owned), b"hash").await.unwrap().unwrap();
            times.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        println!("{what}: middle {:.1} ms, slowest {:.1} ms", times[25], times[49]);
        times[25]
    };
    let fill = async |lanes: i32, each: i32, class: &str| {
        site.sql(&format!(
            "INSERT INTO jobs (id, department_id, kind, status, class, lane, run_after, started_at)
             SELECT gen_random_uuid(), '{}', CASE WHEN n % 5 = 0 THEN 'translate' ELSE 'ingest_media' END, 'queued', {class}, md5(l::text)::uuid, now() - n * interval '1 ms', NULL
             FROM generate_series(1, {lanes}) l, generate_series(1, {each}) n",
            a.department
        ))
        .await;
    };
    fill(1, 1, "3").await;
    measure("one job").await;
    fill(1, 100_000, "3").await;
    assert!(measure("100,000 jobs of one batch").await < 50.0);
    site.sql("UPDATE jobs SET status = 'done', started_at = now() - random() * interval '30 days'").await;
    fill(50, 2_000, "CASE WHEN l % 2 = 0 THEN 3 ELSE 0 END").await;
    assert!(measure("100,000 jobs of 25 batches and 25 people, after 100,000 that are done").await < 100.0);
    fill(1_000, 1, "0").await;
    measure("and 1,000 people with one job each").await;
}
