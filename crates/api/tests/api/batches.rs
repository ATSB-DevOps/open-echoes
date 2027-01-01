//! Batches: announcing, sending, what has become of each file, stopping, trying again. CONTRACT section 40.

use crate::common::*;
use crate::integration::system;
use echoes_api::routes::batches::finish_due;
use echoes_api::routes::uploads::{PART_SIZE, join_pending};
use serde_json::{Value, json};

pub fn new_batch(office: &Office, names: &[&str]) -> Value {
    let files: Vec<Value> = names.iter().map(|n| json!({"filename": n, "size": 4, "reference": format!("folder/{n}")})).collect();
    json!({"workspace_id": office.workspace, "name": "Friday", "classification": "internal", "files": files})
}
pub async fn announce(who: &Person, office: &Office, names: &[&str]) -> Value {
    who.post("/batches", new_batch(office, names)).await.ok()
}
fn id(v: &Value) -> &str {
    v["id"].as_str().unwrap()
}
async fn list(who: &Client, batch: &Value) -> Vec<Value> {
    who.get(&format!("/batches/{}/files", id(batch))).await.ok()["items"].as_array().unwrap().clone()
}
async fn begin(who: &Client, batch: &Value, n: usize) -> Reply {
    let file = list(who, batch).await[n].clone();
    who.post(&format!("/batches/{}/files/{}/upload", id(batch), id(&file)), json!({})).await
}
async fn put(who: &Client, upload: &Value, n: usize, data: &[u8]) -> Reply {
    let path = format!("/uploads/{}/parts/{n}", id(upload));
    who.send(who.request("PUT", &path).header("x-part-sha256", sha256(data)).body(data.to_vec())).await
}
/// Sends a small file, with two requests, and has it put together. Returns its item.
pub async fn send_file(site: &Site, who: &Client, batch: &Value, n: usize, data: &[u8]) -> String {
    let upload = begin(who, batch, n).await.ok();
    let v = put(who, &upload, 0, data).await.ok();
    assert_eq!(v["state"], "complete");
    join_pending(&site.state).await.unwrap();
    v["item_id"].as_str().unwrap().to_owned()
}
async fn states(who: &Client, batch: &Value) -> Vec<String> {
    list(who, batch).await.iter().map(|f| f["state"].as_str().unwrap().to_owned()).collect()
}
async fn fail(site: &Site, code: &str) {
    let work = site.claim(&["ingest_media", "ingest_document"]).await.unwrap();
    assert_eq!(work.call("fail", json!({"code": code, "message": "x", "retryable": false})).await.0, 204);
}

#[tokio::test]
async fn a_batch_is_announced_whole_or_not_at_all_and_only_once() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let mut body = new_batch(&a, &["one.wav", "two.pdf"]);
    body["reference"] = "case-7".into();
    let refuse = async |change: &dyn Fn(&mut Value), status: u16, code: &str, says: &str| {
        let mut b = body.clone();
        change(&mut b);
        let r = a.operator.post("/batches", b).await;
        let e = r.json()["error"].clone();
        assert!(e["message"].as_str().unwrap().contains(says), "{e}");
        assert_eq!(e["file"].as_i64().map(|n| format!("File {n}: ")), says.starts_with("File").then(|| says.to_owned()));
        r.refused(status, code);
    };
    refuse(&|b| b["files"][1]["filename"] = "secret.exe".into(), 400, "unsupported_type", "File 2: ").await;
    refuse(&|b| b["files"][1]["size"] = 0.into(), 400, "invalid_request", "File 2: ").await;
    refuse(&|b| b["files"][0]["size"] = json!(3i64 << 30), 413, "too_large", "File 1: ").await;
    refuse(&|b| b["files"][0]["sha256"] = "abc".into(), 400, "invalid_request", "File 1: ").await;
    refuse(&|b| b["files"] = json!([]), 400, "invalid_request", "1000").await;
    refuse(&|b| b["files"] = vec![b["files"][0].clone(); 1001].into(), 400, "invalid_request", "1000").await;
    *site.state.cfg.test_disk_space.lock().unwrap() = Some((6 << 30, 100 << 30));
    let big = |b: &mut Value| b["files"] = vec![json!({"filename": "a.wav", "size": 2i64 << 30}); 4].into();
    refuse(&big, 507, "storage_full", "").await;
    *site.state.cfg.test_disk_space.lock().unwrap() = None;
    assert_eq!(site.count("SELECT (SELECT count(*) FROM batches) + (SELECT count(*) FROM batch_files)").await, 0);

    let batch = a.operator.post("/batches", body.clone()).await.ok();
    assert_eq!((batch["files"].as_i64(), batch["counts"]["missing"].as_i64(), batch["size"].as_i64()), (Some(2), Some(2), Some(8)));
    assert_eq!(
        (batch["can_send"].clone(), batch["my_role"].as_str(), &batch["estimate_usd"]),
        (json!(true), Some("operator"), &Value::Null)
    );
    // The answer was lost: the same request gives the same batch. Another one with that reference does not.
    assert_eq!(a.operator.post("/batches", body.clone()).await.ok()["id"], batch["id"]);
    refuse(&|b| b["files"][0]["size"] = 5.into(), 409, "batch_conflict", "").await;
    // The reference is the sender's own.
    assert_ne!(a.admin.post("/batches", body.clone()).await.ok()["id"], batch["id"]);
    let files = list(&a.viewer, &batch).await;
    let first = &files[0];
    assert_eq!((first["n"].as_i64(), first["filename"].as_str(), first["title"].as_str()), (Some(1), Some("one.wav"), Some("one")));
    assert_eq!(
        (first["reference"].as_str(), first["kind"].as_str(), files[1]["kind"].as_str()),
        (Some("folder/one.wav"), Some("audio"), Some("document"))
    );
    // Names are nowhere in the clear: not in the tables, the log or the events.
    for sql in ["batches x", "batch_files x", "audit_log x", "system_events x"] {
        for word in ["Friday", "one.wav", "folder", "case-7"] {
            assert_eq!(site.count(&format!("SELECT count(*) FROM {sql} WHERE x::text LIKE '%{word}%'")).await, 0, "{sql} {word}");
        }
    }
    site.sql("INSERT INTO batches (id, department_id, workspace_id, name_sealed, request_digest, options, created_by) SELECT gen_random_uuid(), department_id, workspace_id, name_sealed, '', options, created_by FROM batches, generate_series(1, 49) WHERE created_by = (SELECT id FROM users WHERE email = 'operator-alpha@echoes.test')").await;
    refuse(&|b| b["reference"] = Value::Null, 409, "too_many_batches", "50").await;
    assert_eq!(a.operator.post("/batches", body.clone()).await.ok()["id"], batch["id"], "the one that exists is still found");
}

/// Files that were interrupted keep their parts for 48 hours, and nobody may be sending them.
#[tokio::test]
async fn abandoned_batches_do_not_keep_others_back() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    for _ in 0..2 {
        let batch = announce(&a.operator, &a, &["1.txt", "2.txt", "3.txt"]).await;
        for n in 0..3 {
            begin(&a.operator, &batch, n).await.ok();
        }
    }
    // Neither single files, which have the same five places as before ...
    let single = json!({"workspace_id": a.workspace, "filename": "a.wav", "size": 4, "classification": "internal"});
    for _ in 0..5 {
        a.operator.post("/uploads", single.clone()).await.ok();
    }
    a.operator.post("/uploads", single).await.refused(409, "too_many_uploads");
    // ... nor a third batch, which is interrupted ten times itself.
    let names: Vec<String> = (0..30).map(|n| format!("{n}.txt")).collect();
    let batch = announce(&a.operator, &a, &names.iter().map(String::as_str).collect::<Vec<_>>()).await;
    for n in 0..30 {
        begin(&a.operator, &batch, n).await.ok();
    }
    for n in 0..30 {
        send_file(&site, &a.operator, &batch, n, format!("{n:04}").as_bytes()).await;
    }
    assert_eq!(site.count("SELECT count(*) FROM uploads WHERE status = 'open'").await, 6 + 5);
}

/// The space that a department has for unfinished files is taken once for each file, and who has begun one can always end it.
#[tokio::test]
async fn interrupted_files_can_be_ended_when_the_space_of_the_department_is_taken() {
    let site = Site::with(&[("ECHOES_MAX_UPLOAD_MB", "1")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let names: Vec<String> = (0..11).map(|n| format!("{n}.txt")).collect();
    let mut body = new_batch(&a, &names.iter().map(String::as_str).collect::<Vec<_>>());
    for f in body["files"].as_array_mut().unwrap() {
        f["size"] = 1_000_000.into();
    }
    let batch = a.operator.post("/batches", body).await.ok();
    let mut first = vec![];
    for n in 0..10 {
        first.push(begin(&a.operator, &batch, n).await.ok()["id"].clone());
    }
    begin(&a.operator, &batch, 10).await.refused(409, "too_many_uploads");
    for (n, upload) in first.iter().enumerate() {
        assert_eq!(&begin(&a.operator, &batch, n).await.ok()["id"], upload, "the same upload, and no second place");
    }
    send_file(&site, &a.operator, &batch, 0, &[b'a'; 1_000_000]).await;
    begin(&a.operator, &batch, 10).await.ok();
}

#[tokio::test]
async fn sending_goes_on_with_what_is_missing() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let long: Vec<u8> = (0..PART_SIZE as usize + 100).map(|i| (i % 251) as u8).collect();
    let mut body = new_batch(&a, &["long.wav", "short.wav"]);
    body["files"][0]["size"] = long.len().into();
    body["files"][0]["sha256"] = sha256(&long).into();
    let batch = a.operator.post("/batches", body).await.ok();
    let upload = begin(&a.operator, &batch, 0).await.ok();
    put(&a.operator, &upload, 0, &long[..PART_SIZE as usize]).await.ok();
    assert_eq!(states(&a.operator, &batch).await, ["missing", "missing"]);
    // Days later in another browser: the same upload with what has arrived.
    let again = begin(&a.operator, &batch, 0).await.ok();
    assert_eq!((&again["id"], &again["received"]), (&upload["id"], &json!([0])));
    let last = put(&a.operator, &upload, 1, &long[PART_SIZE as usize..]).await.ok();
    assert_eq!(last["state"], "complete");
    assert_eq!(last["item"]["batch_id"], batch["id"]);
    // Every way of asking again gives the same item.
    let path = format!("/uploads/{}/complete", id(&upload));
    for v in [
        put(&a.operator, &upload, 1, &long[PART_SIZE as usize..]).await.ok(),
        a.operator.post(&path, json!({})).await.ok(),
        begin(&a.operator, &batch, 0).await.ok(),
    ] {
        assert_eq!((v["state"].as_str(), &v["item_id"]), (Some("complete"), &last["item_id"]));
    }
    assert_eq!(states(&a.operator, &batch).await, ["received", "missing"]);
    let of_batch = a.viewer.get(&format!("/items?batch_id={}", id(&batch))).await.ok();
    a.operator.upload(&a.workspace, "apart", "internal", b"RIFF").await.ok();
    assert_eq!(of_batch["items"].as_array().unwrap().iter().map(|i| &i["id"]).collect::<Vec<_>>(), [&last["item_id"]]);
    assert_eq!(a.viewer.get(&format!("/items?batch_id={}", id(&batch))).await.ok(), of_batch);
    assert_eq!(site.count("SELECT count(*) FROM items").await, 2);
    // What the upload remembers is gone after a week. The file is still known.
    site.sql("DELETE FROM upload_parts; DELETE FROM uploads").await;
    assert_eq!(begin(&a.operator, &batch, 0).await.ok()["item_id"], last["item_id"]);
    // Only its maker sends its files; a viewer sees them.
    begin(&a.admin, &batch, 1).await.refused(403, "forbidden");
    begin(&a.viewer, &batch, 1).await.refused(403, "forbidden");
    // A file that has changed since is not joined with what arrived of the earlier one.
    let path = format!("/batches/{}/files/{}/upload", id(&batch), id(&list(&a.operator, &batch).await[1]));
    let one = a.operator.post(&path, json!({"sha256": sha256(b"RIFF")})).await.ok();
    assert_eq!(a.operator.post(&path, json!({"sha256": sha256(b"RIFF")})).await.ok()["id"], one["id"]);
    assert_eq!(a.operator.post(&path, json!({})).await.ok()["id"], one["id"]);
    let two = a.operator.post(&path, json!({"sha256": sha256(b"RIFX")})).await.ok();
    assert_ne!(two["id"], one["id"]);
    put(&a.operator, &one, 0, b"RIFF").await.refused(404, "not_found");
    // An upload that ran out leaves the file missing, and the next one starts.
    let lost = begin(&a.operator, &batch, 1).await.ok();
    site.sql("UPDATE uploads SET expires_at = now() - interval '1 hour'").await;
    let fresh = begin(&a.operator, &batch, 1).await.ok();
    assert_ne!(fresh["id"], lost["id"]);
    echoes_api::routes::uploads::purge_expired(&site.state).await.unwrap();
    let logged = format!(
        "SELECT count(*) FROM audit_log WHERE action IN ('upload.started', 'upload.expired', 'item.created') AND detail LIKE '%{}%'",
        id(&batch)
    );
    assert_eq!(site.count(&logged).await, 6);
    let other = announce(&a.operator, &a, &["1.wav"]).await;
    let path = format!("/batches/{}/files/{}/upload", id(&batch), id(&list(&a.operator, &other).await[0]));
    a.operator.post(&path, json!({})).await.refused(404, "not_found");
}

#[tokio::test]
async fn what_became_of_each_file() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let names = ["=read.wav", "bad.wav", "secret.wav", "later.wav"];
    let batch = announce(&a.operator, &a, &names).await;
    let mut items = vec![];
    for n in 0..3 {
        items.push(send_file(&site, &a.operator, &batch, n, b"RIFF").await);
    }
    site.transcribed(&items[0]).await;
    fail(&site, "file_damaged").await;
    let work = site.claim(&["ingest_media"]).await.unwrap();
    work.call("heartbeat", json!({"progress": 0.5, "stage": "transcribing"})).await;
    let files = list(&a.viewer, &batch).await;
    let say = |n: usize| (files[n]["state"].as_str().unwrap(), files[n]["error"]["code"].as_str(), files[n]["stage"].as_str());
    assert_eq!(
        [say(0), say(1), say(2), say(3)],
        [("ready", None, None), ("failed", Some("file_damaged"), None), ("working", None, Some("transcribing")), ("missing", None, None)]
    );
    let path = format!("/batches/{}", id(&batch));
    let v = a.viewer.get(&path).await.ok();
    assert_eq!(v["counts"], json!({"missing": 1, "received": 0, "working": 1, "ready": 1, "failed": 1, "stopped": 0, "disposed": 0}));
    assert_eq!(v["send_again"], 0, "a damaged file that arrived whole is not sent again");
    // The read one cost something; two files of the same size and sort are still to come.
    let (cost, estimate) = (v["cost_usd"].as_f64().unwrap(), v["estimate_usd"].as_f64().unwrap());
    assert!(cost > 0.0 && (estimate - 3.0 * cost).abs() < cost * 0.01, "{cost} {estimate}");
    let by_state = a.viewer.get(&format!("{path}/files?state=failed")).await.ok();
    assert_eq!((by_state["items"].as_array().unwrap().len(), &by_state["items"][0]["n"]), (1, &json!(2)));
    a.viewer.get(&format!("{path}/files?state=lost")).await.refused(400, "invalid_request");
    let page = a.viewer.get(&format!("{path}/files?limit=3")).await.ok();
    let rest = a.viewer.get(&format!("{path}/files?limit=3&cursor={}", page["next"].as_str().unwrap())).await.ok();
    assert_eq!((rest["items"][0]["n"].as_i64(), &rest["next"]), (Some(4), &Value::Null));
    // A file for named people only stays in the list, without anything that says what it is.
    a.admin.patch(&format!("/items/{}", items[2]), json!({"restricted": true})).await.ok();
    let hidden = &list(&a.viewer, &batch).await[2];
    assert_eq!((&hidden["hidden"], &hidden["state"], hidden["n"].as_i64()), (&json!(true), &json!("working"), Some(3)));
    for field in ["item_id", "filename", "title", "reference", "error"] {
        assert_eq!(hidden[field], Value::Null, "{field}");
    }
    a.admin.patch(&format!("/items/{}", items[0]), json!({"title": "=1+1"})).await.ok();
    let file = String::from_utf8(a.viewer.get(&format!("{path}/files.csv")).await.file()).unwrap();
    let lines: Vec<&str> = file.trim_end().split("\r\n").collect();
    assert!(file.starts_with('\u{feff}') && lines.len() == 5, "{file}");
    assert!(lines[1].contains("\"'=read.wav\"") && lines[1].contains("\"'=1+1\""), "{}", lines[1]);
    assert!(lines[2].contains("file_damaged") && !file.contains("secret"), "{file}");
    // A disposal takes the names with it.
    a.admin.patch(&format!("/items/{}", items[2]), json!({"restricted": false})).await.ok();
    crate::batches::dispose(&site, &a, &items[0]).await;
    let gone = &list(&a.admin, &batch).await[0];
    assert_eq!(
        (gone["state"].as_str(), &gone["filename"], &gone["title"], &gone["reference"]),
        (Some("disposed"), &Value::Null, &Value::Null, &Value::Null)
    );
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'batch.view'").await, 3, "once for each reader");
}
pub async fn dispose(site: &Site, a: &Office, item: &str) {
    let state = a.admin.get(&format!("/items/{item}")).await.ok()["state"].clone();
    let step = site.step_up(&a.admin).await;
    a.admin
        .post(&format!("/items/{item}/dispose"), json!({"reason": "keeping time is over", "expected_state": state, "step_up": step}))
        .await
        .ok();
}

#[tokio::test]
async fn stopping_and_trying_again() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let batch = announce(&a.operator, &a, &["1.wav", "2.wav", "3.wav", "4.wav", "5.wav"]).await;
    for n in 0..3 {
        send_file(&site, &a.operator, &batch, n, b"RIFF").await;
    }
    let work = site.claim(&["ingest_media"]).await.unwrap();
    // The fourth has arrived and is not yet put together.
    let upload = begin(&a.operator, &batch, 3).await.ok();
    put(&a.operator, &upload, 0, b"RIFF").await.ok();
    let path = format!("/batches/{}", id(&batch));
    a.viewer.post(&format!("{path}/stop"), json!({})).await.refused(403, "forbidden");
    let v = a.admin.post(&format!("{path}/stop"), json!({})).await.ok();
    assert_eq!((v["changed"].as_i64(), v["not_allowed"].as_i64()), (Some(4), Some(0)));
    join_pending(&site.state).await.unwrap();
    assert_eq!(states(&a.operator, &batch).await, ["working", "stopped", "stopped", "stopped", "stopped"]);
    begin(&a.operator, &batch, 4).await.refused(409, "batch_stopped");
    finish_due(&site.state).await.unwrap();
    assert_eq!(a.viewer.get(&path).await.ok()["finished_at"], Value::Null);
    assert_eq!(work.call("fail", json!({"code": "no_text", "message": "x", "retryable": false})).await.0, 204);
    finish_due(&site.state).await.unwrap();
    assert!(a.viewer.get(&path).await.ok()["finished_at"].is_string(), "nothing of it is still to come");
    assert!(site.claim(&["ingest_media"]).await.is_none());
    // Taken back, for the missing one too.
    let v = a.operator.post(&format!("{path}/retry"), json!({"state": "stopped"})).await.ok();
    assert_eq!((v["changed"].as_i64(), &v["batch"]["finished_at"], &v["batch"]["stopped_at"]), (Some(4), &Value::Null, &Value::Null));
    assert_eq!(states(&a.operator, &batch).await, ["failed", "received", "received", "received", "missing"]);
    let v = a.operator.post(&format!("{path}/retry"), json!({"state": "failed"})).await.ok();
    assert_eq!((v["changed"].as_i64(), v["batch"]["counts"]["received"].as_i64()), (Some(1), Some(4)));
    assert_eq!(site.count("SELECT count(*) FROM jobs WHERE class = 3 AND status = 'queued'").await, 4, "in the place of the batch");
    // An item that I may not open is left alone and counted.
    fail(&site, "file_damaged").await;
    site.sql("UPDATE items SET restricted = true WHERE status = 'failed'").await;
    let v = a.operator.post(&format!("{path}/retry"), json!({"state": "failed"})).await.ok();
    assert_eq!((v["changed"].as_i64(), v["not_allowed"].as_i64()), (Some(0), Some(1)));
    let v = a.operator.post(&format!("{path}/stop"), json!({})).await.ok();
    assert_eq!(v["batch"]["counts"]["stopped"], 4);
    for (action, n) in [("batch.stopped", 2), ("batch.retried", 3), ("batch.finished", 1), ("job.retried", 4)] {
        assert_eq!(site.count(&format!("SELECT count(*) FROM audit_log WHERE action = '{action}'")).await, n, "{action}");
    }
}

#[tokio::test]
async fn a_file_that_arrived_damaged_is_sent_again() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let mut body = new_batch(&a, &["1.wav"]);
    body["files"][0]["sha256"] = sha256(b"RIFF").into();
    let batch = a.operator.post("/batches", body).await.ok();
    let wrong = send_file(&site, &a.operator, &batch, 0, b"RIFX").await;
    let file = &list(&a.operator, &batch).await[0];
    assert_eq!(
        (file["state"].as_str(), &file["send_again"], file["error"]["code"].as_str()),
        (Some("failed"), &json!(true), Some("hash_mismatch"))
    );
    let path = format!("/batches/{}/files/{}/upload", id(&batch), id(file));
    a.operator.post(&path, json!({"sha256": sha256(b"RIFX")})).await.refused(400, "hash_mismatch");
    let path = format!("/batches/{}", id(&batch));
    finish_due(&site.state).await.unwrap();
    assert!(a.operator.get(&path).await.ok()["finished_at"].is_string());
    let v = a.operator.post(&format!("{path}/retry"), json!({"state": "failed"})).await.ok();
    assert_eq!((v["changed"].as_i64(), v["send_again"].as_i64()), (Some(0), Some(1)));
    let right = send_file(&site, &a.operator, &batch, 0, b"RIFF").await;
    assert_ne!(right, wrong);
    let file = &list(&a.operator, &batch).await[0];
    assert_eq!(
        (file["state"].as_str(), file["item_id"].as_str(), file["filename"].as_str()),
        (Some("received"), Some(right.as_str()), Some("1.wav"))
    );
    assert_eq!(a.operator.get(&path).await.ok()["finished_at"], Value::Null);
    site.transcribed(&right).await;
    assert_eq!(states(&a.operator, &batch).await, ["ready"]);
}

async fn upload_path(who: &Client, batch: &Value, n: usize) -> String {
    format!("/batches/{}/files/{}/upload", id(batch), id(&list(who, batch).await[n]))
}
/// Starts requests while a row is held, waits until all of them wait for it, and lets them go together.
async fn together<T>(site: &Site, held: &str, requests: impl Future<Output = T>) -> T {
    let mut tx = site.db.begin().await.unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(held.to_owned())).execute(&mut *tx).await.unwrap();
    let release = async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        tx.commit().await.unwrap();
    };
    tokio::join!(requests, release).0
}

#[tokio::test]
async fn several_senders_of_one_file_make_one_item() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let batch = announce(&a.operator, &a, &["1.wav", "2.wav", "3.wav"]).await;
    let hold = "SELECT 1 FROM batch_files FOR UPDATE";
    let sha = |data: &[u8]| json!({"sha256": sha256(data)});
    // With the same digest, and without any: both send into the same upload, and both hear of the same item.
    for (n, body) in [(0, sha(b"RIFF")), (1, json!({}))] {
        let path = upload_path(&a.operator, &batch, n).await;
        let (one, two) =
            together(&site, hold, async { tokio::join!(a.operator.post(&path, body.clone()), a.operator.post(&path, body.clone())) }).await;
        let (one, two) = (one.ok(), two.ok());
        assert_eq!(one["id"], two["id"]);
        let sent = async { tokio::join!(put(&a.operator, &one, 0, b"RIFF"), put(&a.operator, &two, 0, b"RIFF")) };
        let (one, two) = together(&site, hold, sent).await;
        assert_eq!(one.ok()["item_id"], two.ok()["item_id"]);
    }
    // One with another file replaces the upload while its last part comes in. Whoever is first wins, and nobody is stuck.
    let path = upload_path(&a.operator, &batch, 2).await;
    let old = a.operator.post(&path, sha(b"RIFF")).await.ok();
    let both = async { tokio::join!(put(&a.operator, &old, 0, b"RIFF"), a.operator.post(&path, sha(b"RIFX"))) };
    let (sent, new) = together(&site, hold, both).await;
    let new = new.ok();
    if new["state"] == "complete" {
        assert_eq!(sent.ok()["item_id"], new["item_id"]);
    } else {
        sent.refused(404, "not_found");
        put(&a.operator, &new, 0, b"RIFX").await.ok();
    }
    join_pending(&site.state).await.unwrap();
    assert_eq!(site.count("SELECT count(*) FROM items").await, 3);
    assert_eq!(site.count("SELECT count(*) FROM jobs WHERE class = 3").await, 3);
    assert_eq!(states(&a.operator, &batch).await, ["received"; 3]);
}

#[tokio::test]
async fn the_database_takes_one_upload_for_a_file_and_a_good_item_is_never_replaced() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let batch = announce(&a.operator, &a, &["1.wav", "2.wav"]).await;
    let good = send_file(&site, &a.operator, &batch, 0, b"RIFF").await;
    let upload = begin(&a.operator, &batch, 1).await.ok();
    let twice = "INSERT INTO uploads SELECT (jsonb_populate_record(u, jsonb_build_object('id', gen_random_uuid()))).* FROM uploads u WHERE status = 'open'";
    let refused = sqlx::raw_sql(twice).execute(&site.db).await.unwrap_err().to_string();
    assert!(refused.contains("uploads_one_for_a_file"), "{refused}");
    // Even if another way were found to an upload for a file that is there.
    let first = "(SELECT id FROM batch_files WHERE n = 1)";
    site.sql(&format!("UPDATE uploads SET batch_file_id = {first} WHERE id = '{}'", id(&upload))).await;
    put(&a.operator, &upload, 0, b"RIFF").await.refused(409, "upload_complete");
    assert_eq!(list(&a.operator, &batch).await[0]["item_id"], json!(good));
    assert_eq!(site.count("SELECT count(*) FROM items").await, 1);
}

#[tokio::test]
async fn what_arrives_after_a_stop_opens_the_batch_again_and_the_stop_can_always_be_lifted() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let batch = announce(&a.operator, &a, &["1.wav"]).await;
    let path = format!("/batches/{}", id(&batch));
    let file = upload_path(&a.operator, &batch, 0).await;
    let upload = a.operator.post(&file, json!({"sha256": sha256(b"RIFF")})).await.ok();
    a.operator.post(&format!("{path}/stop"), json!({})).await.ok();
    finish_due(&site.state).await.unwrap();
    assert!(a.operator.get(&path).await.ok()["finished_at"].is_string());
    // The last part comes late, and the file is not the one that was meant.
    put(&a.operator, &upload, 0, b"RIFX").await.ok();
    let v = a.operator.get(&path).await.ok();
    assert_eq!((&v["finished_at"], v["stopped_at"].is_string()), (&Value::Null, true), "it is not finished, and still stopped");
    join_pending(&site.state).await.unwrap();
    finish_due(&site.state).await.unwrap();
    let v = a.operator.get(&path).await.ok();
    assert_eq!((v["counts"]["failed"].as_i64(), v["send_again"].as_i64(), v["finished_at"].is_string()), (Some(1), Some(1), true));
    let last = "SELECT detail FROM audit_log WHERE action = 'batch.finished' ORDER BY seq DESC LIMIT 1";
    assert!(site.text(last).await.contains("\"failed\":1"));
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'batch.finished'").await, 2);
    a.operator.post(&file, json!({"sha256": sha256(b"RIFF")})).await.refused(409, "batch_stopped");
    let v = a.operator.post(&format!("{path}/retry"), json!({"state": "stopped"})).await.ok();
    assert_eq!((v["changed"].as_i64(), &v["batch"]["stopped_at"]), (Some(0), &Value::Null));
    send_file(&site, &a.operator, &batch, 0, b"RIFF").await;
    assert_eq!(states(&a.operator, &batch).await, ["received"]);
}

#[tokio::test]
async fn a_stop_holds_against_what_happens_at_the_same_moment() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let batch = announce(&a.operator, &a, &["1.wav", "2.wav", "3.wav"]).await;
    let path = format!("/batches/{}", id(&batch));
    let (stop, retry) = (format!("{path}/stop"), format!("{path}/retry"));
    let mut items = vec![];
    for n in 0..2 {
        items.push(send_file(&site, &a.operator, &batch, n, b"RIFF").await);
    }
    a.operator.post(&stop, json!({})).await.ok();
    // Carrying on has reached the second file when somebody stops the batch again.
    let second = format!("SELECT 1 FROM items WHERE id = '{}' FOR UPDATE", items[1]);
    let both = async {
        let later = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            a.admin.post(&stop, json!({})).await.ok()
        };
        tokio::join!(a.operator.post(&retry, json!({"state": "stopped"})), later)
    };
    together(&site, &second, both).await.0.ok();
    assert_eq!(states(&a.operator, &batch).await, ["stopped"; 3]);
    assert!(a.operator.get(&path).await.ok()["stopped_at"].is_string());
    // An upload that is asked for while the batch is being stopped does not begin.
    a.operator.post(&retry, json!({"state": "stopped"})).await.ok();
    let file = upload_path(&a.operator, &batch, 2).await;
    let held = format!("UPDATE batches SET stopped_at = now() WHERE id = '{}'", id(&batch));
    together(&site, &held, a.operator.post(&file, json!({}))).await.refused(409, "batch_stopped");
}

#[tokio::test]
async fn what_i_have_still_to_send_is_found_in_one_question() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let missing = announce(&a.operator, &a, &["1.wav"]).await;
    announce(&a.admin, &a, &["of somebody else.wav"]).await;
    let mut body = new_batch(&a, &["1.wav"]);
    body["files"][0]["sha256"] = sha256(b"RIFF").into();
    let damaged = a.operator.post("/batches", body).await.ok();
    send_file(&site, &a.operator, &damaged, 0, b"RIFX").await;
    let whole = announce(&a.operator, &a, &["1.wav"]).await;
    send_file(&site, &a.operator, &whole, 0, b"RIFF").await;
    finish_due(&site.state).await.unwrap();
    let asked = async |query: &str| {
        let v = a.operator.get(&format!("/batches?{query}")).await.ok();
        v["items"].as_array().unwrap().iter().map(|b| (b["id"].clone(), b["send_again"].as_i64().unwrap())).collect::<Vec<_>>()
    };
    assert_eq!(asked("unsent=true").await, [(damaged["id"].clone(), 1), (missing["id"].clone(), 0)]);
    assert_eq!(asked("unsent=false").await.len(), 4);
    assert_eq!(asked("").await.len(), 4);
}

#[tokio::test]
async fn another_system_sends_a_batch_and_hears_when_it_is_finished() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let host = site.mail.url.trim_start_matches("http://").to_owned();
    root.patch("/settings/ai", json!({"webhooks_enabled": true, "webhook_hosts": [host]})).await.ok();
    let hook = json!({"department_id": a.department, "url": format!("{}/hook", site.mail.url), "events": ["batch.finished"]});
    a.admin.post("/webhooks", hook).await.ok();
    let s = system(&site, &root, &a, "operator", json!(["items:read", "items:write"]), json!({})).await;
    let batch = s.client.post("/batches", new_batch(&a, &["1.wav", "2.wav"])).await.ok();
    for n in 0..2 {
        let item = send_file(&site, &s.client, &batch, n, b"RIFF").await;
        finish_due(&site.state).await.unwrap();
        site.transcribed(&item).await;
    }
    finish_due(&site.state).await.unwrap();
    finish_due(&site.state).await.unwrap();
    let told = "SELECT string_agg(payload::jsonb ->> 'data', '|') FROM webhook_deliveries WHERE event = 'batch.finished'";
    let told: Value = serde_json::from_str(&site.text(told).await).unwrap();
    let counts = json!({"missing": 0, "received": 0, "working": 0, "ready": 2, "failed": 0, "stopped": 0, "disposed": 0});
    assert_eq!(told, json!({"batch_id": batch["id"], "department_id": a.department, "counts": counts}));
    // Reading it again does not open the batch; trying a failed file of it again, for itself, does.
    let item = list(&s.client, &batch).await[0]["item_id"].as_str().unwrap().to_owned();
    a.operator.post(&format!("/items/{item}/reprocess"), json!({})).await.ok();
    assert_eq!(states(&s.client, &batch).await, ["ready", "ready"]);
    // What needs a person stays with people.
    let path = format!("/batches/{}", id(&batch));
    s.client.patch(&path, json!({"name": "x"})).await.refused(403, "key_scope");
    s.client.post(&format!("{path}/stop"), json!({})).await.refused(403, "key_scope");
    assert_eq!(a.operator.patch(&path, json!({"name": "Saturday"})).await.ok()["name"], "Saturday");
    let all = a.viewer.get(&format!("/batches?workspace_id={}", a.workspace)).await.ok();
    assert_eq!((all["items"].as_array().unwrap().len(), &all["items"][0]["name"]), (1, &json!("Saturday")));
}

#[tokio::test]
async fn a_single_file_of_another_goes_first_and_the_whole_batch_still_ends() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let names: Vec<String> = (0..40).map(|n| format!("{n}.wav")).collect();
    let batch = announce(&a.operator, &a, &names.iter().map(String::as_str).collect::<Vec<_>>()).await;
    let files = list(&a.operator, &batch).await;
    for f in &files {
        let upload = a.operator.post(&format!("/batches/{}/files/{}/upload", id(&batch), id(f)), json!({})).await.ok();
        put(&a.operator, &upload, 0, b"RIFF").await.ok();
    }
    join_pending(&site.state).await.unwrap();
    for n in 0..40 {
        if n == 20 {
            let single = b.operator.upload(&b.workspace, "one", "internal", b"RIFF").await.ok();
            site.transcribed(id(&single)).await;
        }
        let item = site.text(&format!("SELECT item_id::text FROM batch_files WHERE n = {}", n + 1)).await;
        site.transcribed(&item).await;
    }
    finish_due(&site.state).await.unwrap();
    let v = a.operator.get(&format!("/batches/{}", id(&batch))).await.ok();
    assert_eq!((v["counts"]["ready"].as_i64(), v["finished_at"].is_string()), (Some(40), true));
}
