//! The smaller rules of CONTRACT section 23, a disposal from beginning to end, and requests that nobody made.

use crate::common::*;
use crate::packs::{ask, deliver};
use echoes_api::routes::uploads::join_pending;
use serde_json::{Value, json};

/// Sends a file in parts, as the web app does, and returns the item.
async fn sent(site: &Site, a: &Office, title: &str, data: &[u8]) -> String {
    let body =
        json!({"workspace_id": a.workspace, "filename": "interview.wav", "title": title, "size": data.len(), "classification": "internal"});
    let id = a.operator.post("/uploads", body).await.ok()["id"].as_str().unwrap().to_owned();
    let put = a.operator.request("PUT", &format!("/uploads/{id}/parts/0")).header("x-part-sha256", sha256(data)).body(data.to_vec());
    a.operator.send(put).await.ok();
    let v = a.operator.post(&format!("/uploads/{id}/complete"), json!({})).await.ok();
    let _ = site;
    v["item"]["id"].as_str().unwrap().to_owned()
}
/// A list with a limit says how many there are, and the log holds the whole number of matches.
#[tokio::test]
async fn a_list_that_is_cut_says_how_many_there_are() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    let v = a.viewer.get(&path).await.ok();
    assert_eq!(v["jobs_total"].as_u64().unwrap() as usize, v["jobs"].as_array().unwrap().len());
    let department = &a.department;
    for sql in [
        format!("INSERT INTO jobs (id, department_id, item_id, kind, status) SELECT gen_random_uuid(), '{department}', '{item}', 'export', 'cancelled' FROM generate_series(1, 40)"),
        format!("INSERT INTO break_glass (id, user_id, department_id, reason, started_at, expires_at, ended_at)
            SELECT gen_random_uuid(), created_by, department_id, 'a reason that is long enough', now(), now(), now() FROM items, generate_series(1, 210) WHERE items.id = '{item}'"),
    ] {
        site.tamper(&sql).await;
    }
    let cut = |v: &Value, list: &str, total: &str| (v[list].as_array().unwrap().len(), v[total].as_i64().unwrap());
    assert_eq!(cut(&root.get("/break-glass").await.ok(), "items", "total"), (200, 210));
    assert_eq!(cut(&a.admin.get("/break-glass").await.ok(), "items", "total"), (200, 210));
    assert_eq!(cut(&a.viewer.get(&path).await.ok(), "jobs", "jobs_total"), (30, 40 + v["jobs_total"].as_i64().unwrap()));
    // The same recording under many names.
    let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    let sha = sha256(&file);
    for n in 0..52 {
        a.operator.upload(&a.workspace, &format!("Copy {n}"), "internal", &file).await.ok();
    }
    let known = a.viewer.post("/verify-file", json!({"sha256": sha, "size": file.len()})).await.ok();
    assert_eq!(cut(&known, "matches", "total"), (50, 52));
    let told = site.text("SELECT detail FROM audit_log WHERE action = 'file.checked' ORDER BY at_ms DESC LIMIT 1").await;
    assert_eq!(serde_json::from_str::<Value>(&told).unwrap()["matches"], 52);
}

fn stored(site: &Site) -> Vec<std::path::PathBuf> {
    let folders = std::fs::read_dir(site.state.blobs.root()).unwrap().flatten();
    folders.flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten()).map(|f| f.unwrap().path()).collect()
}

#[tokio::test]
async fn an_open_page_does_not_keep_a_session_alive() {
    let site = Site::new().await;
    let root = site.setup().await;
    let old = "UPDATE sessions SET last_seen_at = now() - interval '10 minutes'";
    let seen = "SELECT count(*) FROM sessions WHERE last_seen_at > now() - interval '1 minute'";
    site.sql(old).await;
    let r = root.send(root.request("GET", "/me").header("x-echoes-background", "1")).await;
    assert_eq!(r.status, 200);
    let stream = root.request("GET", "/events").header("x-echoes-background", "1").send().await.unwrap();
    assert_eq!((stream.status().as_u16(), site.count(seen).await), (200, 0));
    root.get("/me").await.ok();
    assert_eq!(site.count(seen).await, 1);
}

#[tokio::test]
async fn a_worker_names_neither_pages_nor_files_that_echoes_writes() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    for mime in ["text/html", "image/svg+xml", "application/octet-stream", "audio/mp4;x=text/html"] {
        assert_eq!(work.blob_as("playback", mime, b"<script>").await.0, 400, "{mime}");
    }
    for mime in ["audio/mp4", "video/mp4"] {
        assert_eq!(work.blob_as("playback", mime, b"x").await.0, 200, "{mime}");
    }
    let item = site.recording(&a.operator, &a.workspace, "Two", "internal").await;
    ask(&a.admin, &item).await;
    let work = site.claim(&["export"]).await.unwrap();
    let id = work.blob("export", b"%PDF").await;
    let member = |path: &str| json!({"path": path, "blob_id": id, "sha256": sha256(b"%PDF")});
    for name in ["verify.py", "Verify.html", "manifest.json", "AUDIT.JSON", "public-key.txt", "warnings.json", "item.json"] {
        assert_eq!(work.result(json!({"members": [member(name)]})).await.0, 400, "{name}");
    }
    assert_eq!(work.result(json!({"members": [member("a.pdf"), member("A.pdf")]})).await.0, 400);
    assert_eq!(deliver(&work).await.0, 204);
}

#[tokio::test]
async fn made_up_methods_share_one_line_of_the_metrics() {
    let site = Site::new().await;
    let c = site.browser();
    for method in ["BREW", "XYZZY"] {
        let _ = c.request(method, "/status").send().await.unwrap();
    }
    let metrics = reqwest::Client::new().get(format!("{}/metrics", site.internal)).bearer_auth("metrics-token-for-tests");
    let text = metrics.send().await.unwrap().text().await.unwrap();
    assert!(text.contains("method=\"other\"") && !text.contains("BREW") && !text.contains("XYZZY"), "{text}");
}

#[tokio::test]
async fn a_database_that_does_not_answer_is_worth_another_try() {
    let site = Site::new().await;
    let root = site.setup().await;
    site.state.db.close().await;
    let r = root.get("/me").await;
    assert_eq!(r.header("retry-after"), "5");
    r.refused(503, "unavailable");
}

#[tokio::test]
async fn parts_are_kept_until_there_is_space_to_join_them() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = sent(&site, &a, "One", b"RIFF a recording").await;
    const GB: u64 = 1 << 30;
    let space = |v| *site.state.cfg.test_disk_space.lock().unwrap() = Some(v);
    space((GB, 100 * GB));
    for _ in 0..12 {
        site.sql("UPDATE uploads SET join_after = now()").await;
        let _ = join_pending(&site.state).await;
    }
    let v = a.operator.get(&format!("/items/{item}")).await.ok();
    assert_eq!((v["status"].as_str(), v["stage"].as_str()), (Some("uploaded"), Some("checking")), "{v}");
    assert_eq!(site.count("SELECT count(*) FROM blobs WHERE kind = 'upload_part' AND deleted_at IS NULL").await, 1);
    space((90 * GB, 100 * GB));
    site.sql("UPDATE uploads SET join_after = now()").await;
    assert_eq!(join_pending(&site.state).await.unwrap(), 1);
    assert_eq!(a.operator.get(&format!("/items/{item}")).await.ok()["sha256"], sha256(b"RIFF a recording"));
}

#[tokio::test]
async fn what_came_back_is_hashed_with_its_times_and_speakers() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    site.google.answer(
        200,
        json!({"status": "completed", "usage": {"total_input_tokens": 9, "total_output_tokens": 5}, "steps": [{"type": "model_output", "content": [
            {"type": "text", "text": "selamat pagi", "annotations": [
                {"type": "word_info", "text": "selamat", "speaker": "spk:0", "language_code": "ms-MY", "start_offset": "0.1s", "end_offset": "0.4s"},
                {"type": "word_info", "text": "pagi", "start_offset": "0.5s", "end_offset": "0.9s"}]}]}]}),
    );
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    let r =
        work.transcribe(json!({"start_ms": 0, "duration_ms": 1000, "language_hints": ["ms"], "diarize": true, "pass": "primary"})).await;
    assert_eq!(r.0, 200, "{}", r.1);
    let call = a.admin.get(&format!("/model-calls?department_id={}", a.department)).await.ok()["items"][0].clone();
    let covered = r#"{"text":"selamat pagi","words":[["selamat",100,400,"spk:0","ms"],["pagi",500,900,null,null]]}"#;
    assert_eq!(call["output_sha256"], sha256(covered.as_bytes()));
}

#[tokio::test]
async fn a_long_code_from_google_is_cut() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let said = "the witness said that ".repeat(20);
    site.google.answer(200, json!({"status": "failed", "errors": [{"code": said}]}));
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    work.transcribe(json!({"start_ms": 0, "duration_ms": 1000, "language_hints": [], "diarize": true, "pass": "primary"})).await;
    let code = a.admin.get(&format!("/model-calls?department_id={}", a.department)).await.ok()["items"][0]["error_code"].clone();
    assert!(code.as_str().is_some_and(|c| c.len() <= 60 && !c.contains(' ')), "{code}");
}

/// Everything of an item goes, and what is left proves it.
#[tokio::test]
async fn a_disposal_leaves_nothing_to_read_and_a_certificate() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let bytes = b"RIFF the words of a witness";
    let item = sent(&site, &a, "Hidden title of a case", bytes).await;
    assert_eq!(join_pending(&site.state).await.unwrap(), 1);
    site.transcribed(&item).await;
    let path = format!("/items/{item}");
    let version = a.operator.get(&path).await.ok()["transcript_version"].clone();
    let list = a.operator.post(&format!("{path}/masks"), json!({"expected_version":version})).await.ok();
    a.operator
        .post(&format!("{path}/masks"), json!({"expected_version":version,"version": list["version"],"value":"invois","kind":"name"}))
        .await
        .ok();
    assert!(site.count("SELECT count(*) FROM item_masks").await > 0);
    // An export that worked, and two jobs that failed with a message of a worker that had the text open.
    ask(&a.admin, &item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
    a.operator.post(&format!("{path}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let message = "could not read: bila anda bayar invois";
    assert_eq!(work.call("fail", json!({"code": "x", "message": message, "retryable": false})).await.0, 204);
    ask(&a.admin, &item).await;
    assert_eq!(
        site.claim(&["export"]).await.unwrap().call("fail", json!({"code": "x", "message": message, "retryable": false})).await.0,
        204
    );
    a.admin.certify(&item).await.ok();
    // Before there was a list of sentences, the words of a worker were kept.
    site.sql(&format!("UPDATE items SET error_message = '{message}' WHERE id = '{item}'")).await;
    for table in ["jobs", "renditions"] {
        site.sql(&format!("UPDATE {table} SET error_message = '{message}' WHERE item_id = '{item}' AND status = 'failed'")).await;
    }
    let holds = async |text: &str| {
        let mut found = vec![];
        for table in ["items", "jobs", "renditions", "uploads"] {
            if site.count(&format!("SELECT count(*) FROM {table} t WHERE t::text LIKE '%{text}%'")).await > 0 {
                found.push(table);
            }
        }
        found
    };
    assert_eq!(holds("bayar invois").await, ["items", "jobs", "renditions"]);
    assert_eq!(site.count("SELECT count(*) FROM uploads").await, 1);
    assert!(stored(&site).len() >= 3, "the original, the playable copy and the pack");

    // One file cannot be removed at once.
    let original = site.blob_path(&site.text("SELECT original_blob_id::text FROM items").await);
    let aside = std::fs::read(&original).unwrap();
    std::fs::remove_file(&original).unwrap();
    std::fs::create_dir(&original).unwrap();
    let step = site.step_up(&a.admin).await;
    let v = a.admin.post(&format!("{path}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
    std::fs::remove_dir(&original).unwrap();
    std::fs::write(&original, aside).unwrap();
    assert_eq!(stored(&site), [original], "only the one that was in the way is left");
    assert_eq!(site.count("SELECT count(*) FROM blob_purges").await, 1);
    echoes_api::blob::purge(&site.state).await.unwrap();
    assert_eq!((stored(&site).len(), site.count("SELECT count(*) FROM blob_purges").await), (0, 0));

    assert_eq!(holds("bayar invois").await, Vec::<&str>::new());
    assert_eq!(site.count("SELECT count(*) FROM uploads").await, 0, "the title was kept there under the key of the department");
    let sealed = "SELECT count(*) FROM items WHERE coalesce(wrapped_key, title_sealed, filename_sealed, url_sealed, waveform_sealed, certify_note_sealed) IS NOT NULL";
    assert_eq!(site.count(sealed).await, 0);
    assert!(a.operator.post(&format!("{path}/masks"), json!({"expected_version":version})).await.status >= 400);

    // The certificate can be checked with the public key alone, and the log names it.
    let (certificate, signature) = (v["disposal"]["certificate"].clone(), v["disposal"]["signature"].as_str().unwrap().to_owned());
    assert_eq!((&certificate["sha256"], &certificate["disposal"]["key_destroyed"]), (&json!(sha256(bytes)), &json!(true)));
    let signed = echoes_api::crypto::canonical(&certificate);
    let logged = "SELECT detail FROM audit_log WHERE action = 'item.disposed'";
    let detail: Value = serde_json::from_str(&site.text(logged).await).unwrap();
    assert_eq!(detail["certificate_sha256"], sha256(signed.as_bytes()));
    let key = site.browser().get("/signing-key").await.ok();
    assert_eq!(certificate["key_fingerprint"], key["fingerprint"]);
    use base64::Engine;
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.decode(s).unwrap();
    let public = ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, b64(key["public_key"].as_str().unwrap()));
    assert!(public.verify(signed.as_bytes(), &b64(&signature)).is_ok());
    // And printed, although the item's key is gone.
    a.admin.post(&format!("{path}/exports"), json!({"format": "disposal_certificate"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(
        (&work.context["disposal"]["reason"], work.context.to_string().contains("Hidden title")),
        (&json!("keeping time is over"), false)
    );
    let blob = work.blob("export", b"%PDF").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    // Nothing in the logs of the server either.
    let texts = "SELECT count(*) FROM audit_log WHERE detail LIKE '%Hidden title%' OR detail LIKE '%invois%'";
    assert_eq!(site.count(texts).await, 0);
}
