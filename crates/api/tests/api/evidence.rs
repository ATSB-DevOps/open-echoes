//! What makes the records trustworthy: encryption, audit chain, statements, hold and disposal, packs.

use crate::common::*;
use serde_json::{Value, json};
use std::io::Read;

#[tokio::test]
async fn append_only_tables_refuse_changes_even_from_their_owner() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    site.recording(&a.operator, &a.workspace, "One", "internal").await;
    for table in ["audit_log", "segment_revisions", "model_calls"] {
        for sql in [format!("DELETE FROM {table}"), format!("UPDATE {table} SET department_id = department_id")] {
            let error = sqlx::raw_sql(sqlx::AssertSqlSafe(sql.clone())).execute(&site.db).await.unwrap_err();
            assert!(error.to_string().contains("append"), "{sql}: {error}");
        }
    }
}

#[tokio::test]
async fn tampering_with_the_audit_log_is_found() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let verify = format!("/audit/verify?department_id={}", a.department);
    a.admin.post("/audit/checkpoint", json!({"department_id": a.department})).await.ok();
    let good = a.admin.get(&verify).await.ok();
    assert_eq!((good["valid"].clone(), good["checkpoints"].as_i64()), (json!(true), Some(1)));
    root.post("/audit/checkpoint", json!({"platform": "true"})).await.ok();
    assert_eq!(root.get("/audit/verify?platform=true").await.ok()["valid"], true);
    a.viewer.post("/audit/checkpoint", json!({"department_id": a.department})).await.refused(403, "forbidden");
    let tamper = async |sql: &str| site.tamper(sql).await;
    let chain = format!("chain = '{}'", a.department);
    let save = format!("CREATE TABLE saved AS SELECT * FROM audit_log WHERE {chain}");
    site.sql(&save).await;
    let back = format!("DELETE FROM audit_log WHERE {chain}; INSERT INTO audit_log SELECT * FROM saved");
    for (sql, at) in [
        (format!("UPDATE audit_log SET actor = 'user:someone' WHERE {chain} AND seq = 3"), Some(3)),
        (format!("UPDATE audit_log SET detail = '{{}}' WHERE {chain} AND seq = 4"), Some(4)),
        (format!("DELETE FROM audit_log WHERE {chain} AND seq = 2"), Some(3)),
        // The tail is cut off: every remaining hash is right, but a signed checkpoint knows better.
        (format!("DELETE FROM audit_log WHERE {chain} AND seq > 3"), None),
    ] {
        tamper(&sql).await;
        let v = a.admin.get(&verify).await.ok();
        assert_eq!(v["valid"], false, "{sql}");
        if at.is_some() {
            assert!((v["broken_at"].as_i64().unwrap() - at.unwrap()).abs() <= 1, "{sql}: {v}");
        }
        tamper(&back).await;
        assert_eq!(a.admin.get(&verify).await.ok()["valid"], true);
    }
    // Someone who rewrites the whole chain cannot sign the checkpoint again.
    tamper("UPDATE audit_checkpoints SET entry_hash = repeat('0', 64)").await;
    assert_eq!(a.admin.get(&verify).await.ok()["valid"], false);
    echoes_api::background::seal_chains(&site.state).await.unwrap();
    echoes_api::measures::alerts::evaluate(&site.state).await.unwrap();
    let alerts = a.admin.get("/alerts").await.ok();
    assert!(alerts["items"].as_array().unwrap().iter().any(|x| x["kind"] == "chain_broken" && x["severity"] == "critical"));
}

#[tokio::test]
async fn ciphertext_opens_only_where_it_was_written() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let one = site.recording(&a.operator, &a.workspace, "Top secret title", "internal").await;
    let two = site.recording(&a.operator, &a.workspace, "Another", "internal").await;
    let title = async |id: &str| a.viewer.get(&format!("/items/{id}")).await;
    assert_eq!(title(&one).await.ok()["title"], "Top secret title");
    // Nothing readable is stored.
    for table in ["items", "segments", "segment_revisions", "blobs", "audit_log", "system_events", "jobs", "workspaces", "speakers"] {
        for word in ["Top secret", "invois", "interview.wav", "Alpha cases"] {
            assert_eq!(
                site.count(&format!("SELECT count(*) FROM {table} t WHERE t::text ILIKE '%{word}%' OR t::text LIKE '%{}%'", hex(word)))
                    .await,
                0,
                "{word} in {table}"
            );
        }
    }
    let swap = format!("UPDATE items SET title_sealed = (SELECT title_sealed FROM items WHERE id = '{one}') WHERE id = '{two}'");
    site.sql(&swap).await;
    title(&two).await.refused(500, "internal");
    // Not even with the key that belongs to it.
    site.sql(&format!("UPDATE items SET wrapped_key = (SELECT wrapped_key FROM items WHERE id = '{one}') WHERE id = '{two}'")).await;
    title(&two).await.refused(500, "internal");
    title(&one).await.ok();
}
fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

#[tokio::test]
async fn stored_files_can_be_read_in_ranges_and_not_shortened() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let data: Vec<u8> = (0..2_500_000u32).map(|i| (i % 253) as u8).collect();
    let v = a.operator.upload(&a.workspace, "One", "internal", &data).await.ok();
    let path = format!("/items/{}/original", v["id"].as_str().unwrap());
    assert_eq!(v["sha256"].as_str().unwrap_or(&sha256(&data)), sha256(&data));
    let range = async |r: &str| a.operator.send(a.operator.request("GET", &path).header("range", format!("bytes={r}"))).await;
    for (r, from, to) in [
        ("0-99", 0, 100),
        ("1048570-1048590", 1048570, 1048591),
        ("2499990-", 2499990, 2500000),
        ("-10", 2499990, 2500000),
        ("5-9999999", 5, 2500000),
    ] {
        let v = range(r).await;
        assert_eq!((v.status, v.header("content-range")), (206, format!("bytes {from}-{}/2500000", to - 1).as_str()));
        assert!(v.body == data[from..to], "{r}");
    }
    let all = a.operator.get(&path).await;
    assert_eq!((all.header("cache-control"), all.header("accept-ranges")), ("private, no-store", "bytes"));
    assert!(all.body == data);
    assert_eq!(range("2500000-").await.status, 416);
    let blob: uuid::Uuid = sqlx::query_scalar("SELECT original_blob_id FROM items").fetch_one(&site.db).await.unwrap();
    let file = site.blob_path(&blob.to_string());
    let stored = std::fs::read(&file).unwrap();
    assert!(!stored.windows(64).any(|w| w == &data[..64]), "the file is encrypted");
    let per_chunk = (stored.len() - data.len()) / 3;
    // Without its last chunk; with its chunks in another order; with one bit changed.
    let chunk = 1024 * 1024 + per_chunk;
    let mut swapped = stored.clone();
    let (x, y) = swapped.split_at_mut(chunk);
    x.swap_with_slice(&mut y[..chunk]);
    let mut flipped = stored.clone();
    flipped[chunk + 500] ^= 1;
    for broken in [stored[..2 * chunk].to_vec(), stored[..stored.len() - 1].to_vec(), swapped, flipped] {
        std::fs::write(&file, broken).unwrap();
        // The server breaks the connection off, sometimes before the client has read the first line.
        if let Ok(r) = a.operator.request("GET", &path).send().await {
            let whole = r.status() == 200 && r.bytes().await.is_ok_and(|b| b == data);
            assert!(!whole, "a damaged file must not look whole");
        }
    }
    std::fs::write(&file, stored).unwrap();
    assert!(a.operator.get(&path).await.body == data);
}

#[tokio::test]
async fn certifying_needs_a_second_person() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    let segments = a.admin.get(&format!("{path}/segments")).await.ok();
    let segment = format!("/segments/{}", segments["items"][0]["id"].as_str().unwrap());
    assert_eq!(segments["items"][0]["words"][3]["d"], true);
    let v = a.admin.patch(&segment, json!({"text": "bila anda bayar inbois itu", "expected_revision": 1, "reason": "misheard"})).await.ok();
    assert_eq!((v["revision"].as_i64(), v["words"][0]["s"].as_i64(), v["edited"].clone()), (Some(2), Some(0), json!(true)));
    a.operator.patch(&segment, json!({"text": "x", "expected_revision": 1})).await.refused(409, "revision_conflict");
    a.admin.certify(&item).await.refused(403, "self_certify");
    a.operator.patch(&segment, json!({"text": "bila anda bayar invois itu", "expected_revision": 2})).await.ok();
    // Someone else changed something since, but the administrator's own work is still in it.
    a.admin.certify(&item).await.refused(403, "self_certify");
    let second = site.admin_of(&root, &a, "second").await;
    let version = a.admin.get(&path).await.ok()["transcript_version"].clone();
    let body = json!({"note": "checked against the recording", "expected_transcript_version": version});
    let v = second.post(&format!("{path}/certify"), body).await.ok();
    assert_eq!((v["status"].as_str(), v["certified_by"]["id"].as_str()), (Some("certified"), Some(second.id.as_str())));
    a.operator.patch(&segment, json!({"text": "x", "expected_revision": 3})).await.refused(409, "item_certified");
    let lineage = a.viewer.get(&format!("{segment}/lineage")).await.ok();
    let revisions = lineage["revisions"].as_array().unwrap();
    assert_eq!(
        (revisions.len(), revisions[0]["text"].as_str(), revisions[1]["reason"].as_str()),
        (3, Some("bila anda bayar invois"), Some("misheard"))
    );
    assert!(revisions[0]["model_call"]["model"].is_string() && lineage["certified"].is_object());
    a.admin.post(&format!("{path}/reopen"), json!({"reason": "a name is wrong"})).await.ok();
    // The department may allow it; the log then says so.
    let mut settings = json!({"settings": {}});
    settings["settings"]["allow_self_certify"] = true.into();
    a.admin.patch(&format!("/departments/{}", a.department), settings).await.ok();
    a.admin.patch(&segment, json!({"accept_words": true, "expected_revision": 3})).await.ok();
    a.admin.certify(&item).await.ok();
    let log = a.admin.get(&format!("/audit?department_id={}&action=item.certified", a.department)).await.ok();
    assert_eq!(
        (log["items"][0]["detail"]["self_certified"].clone(), log["items"][1]["detail"]["self_certified"].clone()),
        (json!(true), json!(false))
    );
}

use crate::handover::PNG;

#[tokio::test]
async fn a_statement_goes_through_its_states_and_then_never_changes() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let segment = a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].clone();
    let templates = a.operator.get("/templates").await.ok();
    let template = templates["items"].as_array().unwrap().iter().find(|t| t["style"] == "qa" && t["language"] == "en").unwrap().clone();
    // The first draft comes from the model and names its sources.
    let s = a
        .operator
        .post(&format!("/items/{item}/statements"), json!({"template_id": template["id"], "language": "en", "ai_draft": true}))
        .await
        .ok();
    let path = format!("/statements/{}", s["id"].as_str().unwrap());
    assert!(s["drafting"].is_object());
    let work = site.claim(&["statement_draft"]).await.unwrap();
    let blocks = json!({"blocks": [{"type": "qa", "question": "When?", "answer": "In March.", "segment_ids": [segment]}, {"type": "qa", "question": "Invented", "answer": "x", "segment_ids": []}], "model_call_ids": [], "rejected": 0});
    assert_eq!(work.result(blocks).await.0, 204);
    let s = a.operator.get(&path).await.ok();
    assert_eq!(
        (s["blocks"].as_array().unwrap().len(), s["blocks"][0]["origin"].as_str(), s["version"].as_i64()),
        (1, Some("ai"), Some(2)),
        "an uncited block is dropped"
    );
    let post = async |who: &Person, action: &str, mut body: Value| {
        body["expected_version"] = who.get(&path).await.ok()["version"].clone();
        who.post(&format!("{path}/{action}"), body).await
    };
    let read = |corrections: Value| json!({"language": "ms", "method": "officer_read", "corrections": corrections, "confirmed": true});
    let sign = |role: &str| json!({"signer_name": "Ali bin Abu", "signer_role": role, "method": "drawn", "image_png_base64": PNG, "consent_text": "This is true."});
    post(&a.operator, "submit", json!({})).await.refused(409, "incomplete");
    let mut header = json!({});
    for f in template["header_fields"].as_array().unwrap() {
        header[f["key"].as_str().unwrap()] = "filled in".into();
    }
    let put = json!({"header": header, "blocks": s["blocks"], "expected_version": 2});
    a.operator.put(&path, put.clone()).await.ok();
    a.operator.put(&path, put).await.refused(409, "version_conflict");
    assert_eq!(post(&a.operator, "sign", sign("witness")).await.status, 409);
    assert_eq!(post(&a.operator, "readback", read(json!([]))).await.status, 409);
    post(&a.operator, "submit", json!({})).await.ok();
    post(&a.operator, "return", json!({"reason": "date is missing"})).await.ok();
    assert_eq!(a.operator.get(&path).await.ok()["returned_reason"], "date is missing");
    post(&a.operator, "submit", json!({})).await.ok();
    let block = s["blocks"][0]["id"].clone();
    let v = post(&a.operator, "readback", read(json!([{"block_id": block, "before": "In March.", "after": "In March 2026."}]))).await.ok();
    assert_eq!(
        (v["status"].as_str(), v["blocks"][0]["answer"].as_str(), v["blocks"][0]["origin"].as_str()),
        (Some("read_back"), Some("In March 2026."), Some("human"))
    );
    let (id, version) = (v["id"].as_str().unwrap(), v["version"].as_i64().unwrap());
    a.operator.sign(id, version, "witness").await;
    assert_eq!(post(&a.operator, "return", json!({"reason": "no code"})).await.status, 400);
    post(&a.admin, "lock", json!({})).await.refused(409, "signatures_missing");
    post(&a.operator, "sign", sign("officer")).await.ok();
    post(&a.operator, "lock", json!({})).await.refused(403, "forbidden");
    let v = post(&a.admin, "lock", json!({})).await.ok();
    assert_eq!(
        (v["status"].as_str(), v["sha256"].as_str().map(str::len), v["signatures"].as_array().unwrap().len()),
        (Some("locked"), Some(64), 2)
    );
    // Locked for good: over HTTP and in the database.
    for (action, body) in [
        ("submit", json!({})),
        ("return", json!({"reason": "changed my mind"})),
        ("sign", sign("officer")),
        ("lock", json!({})),
        ("readback", read(json!([]))),
    ] {
        assert_eq!(post(&a.admin, action, body).await.status, 409, "{action}");
    }
    let put = json!({"header": {}, "blocks": [], "expected_version": v["version"]});
    assert_eq!(a.admin.put(&path, put).await.status, 409);
    for sql in [
        "UPDATE statements SET status = 'draft'",
        "DELETE FROM statements",
        "UPDATE statement_versions SET version = 9",
        "DELETE FROM signatures",
    ] {
        assert!(sqlx::raw_sql(sql).execute(&site.db).await.is_err(), "{sql}");
    }
    let next = post(&a.operator, "supplementary", json!({})).await.ok();
    assert_eq!((next["status"].as_str(), &next["supplementary_to"]), (Some("draft"), &v["id"]));
    site.state.viewed.lock().unwrap().clear();
    let views = "SELECT count(*) FROM audit_log WHERE action = 'item.statement_view'";
    let before = site.count(views).await;
    assert!(a.viewer.get(&format!("{path}/versions")).await.ok()["items"].as_array().unwrap().len() >= 4);
    assert_eq!(site.count(views).await, before + 1);
    // The statement as PDF.
    a.operator.post(&format!("/items/{item}/exports"), json!({"format": "pdf", "statement_id": v["id"]})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    let c = &work.context;
    assert_eq!((c["format"].as_str(), c["statement"]["signatures"][0]["image_png_base64"].as_str()), (Some("statement_pdf"), Some(PNG)));
    assert!(c["statement"]["locked_at"].is_string() && c["statement"]["signatures"][0]["signed_at"].is_string());
}

#[tokio::test]
async fn hold_and_keeping_time_stop_disposal() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    let blob: uuid::Uuid = sqlx::query_scalar("SELECT original_blob_id FROM items").fetch_one(&site.db).await.unwrap();
    let dispose = async || {
        let step = site.step_up(&a.admin).await;
        site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
        a.admin.post(&format!("{path}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await
    };
    a.admin.post(&format!("{path}/dispose"), json!({"reason": "keeping time is over"})).await.refused(403, "step_up_required");
    a.operator.patch(&path, json!({"legal_hold": true})).await.refused(403, "forbidden");
    a.admin.patch(&path, json!({"legal_hold": true, "retention_until": "2020-01-01", "reason": "court case"})).await.ok();
    dispose().await.refused(409, "legal_hold");
    assert_eq!(a.viewer.post("/search", json!({"q":"invois"})).await.ok()["items"][0]["item_id"], item);
    for sql in [
        format!("DELETE FROM items WHERE id = '{item}'"),
        format!("UPDATE items SET status = 'disposed', wrapped_key = NULL WHERE id = '{item}'"),
    ] {
        assert!(sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&site.db).await.is_err(), "the database holds it too");
    }
    a.admin.patch(&path, json!({"legal_hold": false, "retention_until": "2099-01-01", "reason": "case closed"})).await.ok();
    dispose().await.refused(409, "retention_active");
    a.admin.patch(&path, json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
    let v = dispose().await.ok();
    assert_eq!(a.viewer.post("/search", json!({"q":"invois"})).await.ok()["items"], json!([]));
    assert_eq!(site.count("SELECT count(*) FROM search_summaries").await, 0);
    assert_eq!(v["status"], "disposed");
    assert!(v["disposal"].is_object());
    assert!(!site.blob_path(&blob.to_string()).exists());
    assert_eq!(site.count("SELECT count(*) FROM items WHERE wrapped_key IS NOT NULL OR title_sealed IS NOT NULL").await, 0);
    assert!(site.count("SELECT count(*) FROM segment_revisions").await > 0, "the rows stay and can no longer be read");
    for part in ["segments", "original", "media"] {
        assert!(a.admin.get(&format!("{path}/{part}")).await.status >= 400, "{part}");
    }
    a.admin.post(&format!("{path}/exports"), json!({"format": "disposal_certificate"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!((work.context["disposal"]["key_destroyed"].clone(), work.context["disposal"]["segments"].as_i64()), (json!(true), Some(2)));
    let blob = work.blob("export", b"%PDF").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
}

#[tokio::test]
async fn an_evidence_pack_can_be_checked_without_echoes() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    // Other work in between: its entries show in the pack only as hashes.
    site.recording(&a.operator, &a.workspace, "Unrelated", "internal").await;
    a.admin.certify(&item).await.ok();
    let sheet = a.admin.post(&format!("/items/{item}/exports"), json!({"format": "section90a_pdf"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    let e = &work.context["evidence"];
    assert_eq!(
        (e["model_calls"].as_i64(), e["revisions"].as_i64(), e["model_names"][0].as_str()),
        (Some(1), Some(2), Some("gemini-transcribe-1")),
        "{}",
        work.context
    );
    assert_eq!((&e["hosts"], e.get("engine_host")), (&json!([site.state.cfg.provider_host()]), None), "as the calls have it");
    let blob = work.blob("export", b"%PDF").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    let _ = sheet;
    let job = a.admin.post(&format!("/items/{item}/exports"), json!({"format": "evidence_pack"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert!(work.context["statements"].is_array());
    let mut members = vec![];
    for name in ["transcript.pdf", "transcript.docx", "transcript.json", "section-90a-particulars.pdf"] {
        let id = work.blob("export", format!("content of {name}").as_bytes()).await;
        members.push(json!({"path": name, "blob_id": id, "sha256": sha256(format!("content of {name}").as_bytes())}));
    }
    assert_eq!(work.result(json!({"members": members})).await.0, 204);
    let file = a.admin.get(&format!("/exports/{}/file", job["id"].as_str().unwrap())).await;
    assert_eq!(file.header("content-type"), "application/zip");
    let path = site.dir.path().join("pack.zip");
    std::fs::write(&path, &file.body).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(file.body.to_vec())).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    for name in [
        "original/interview.wav",
        "transcript.pdf",
        "revisions.json",
        "model-calls.json",
        "audit.json",
        "manifest.json",
        "manifest.sig",
        "public-key.txt",
        "VERIFY.html",
        "verify.py",
    ] {
        assert!(names.iter().any(|n| n == name), "{name} is missing in {names:?}");
    }
    let mut log = String::new();
    zip.by_name("audit.json").unwrap().read_to_string(&mut log).unwrap();
    let log: Value = serde_json::from_str(&log).unwrap();
    assert!(log["entries"].as_array().unwrap().iter().any(|e| e.get("action").is_none()), "entries about other items are hidden");
    // With the script from the pack itself.
    let mut script = String::new();
    zip.by_name("verify.py").unwrap().read_to_string(&mut script).unwrap();
    let script_path = site.dir.path().join("verify.py");
    std::fs::write(&script_path, script).unwrap();
    let run = |pack: &std::path::Path| {
        let out = std::process::Command::new("python3").arg(&script_path).arg(pack).arg(site.state.signing.fingerprint()).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let (ok, said) = run(&path);
    assert!(ok, "{said}");
    if let Ok(keep) = std::env::var("ECHOES_KEEP_PACK") {
        std::fs::copy(&path, keep).unwrap();
    }
    // One changed byte in a stored member.
    let mut bytes = file.body.to_vec();
    let at = bytes.windows(25).position(|w| w == b"content of transcript.pdf").unwrap();
    bytes[at] = b'C';
    std::fs::write(&path, bytes).unwrap();
    let (ok, said) = run(&path);
    assert!(!ok, "{said}");
    // Echoes knows the file again by its hash.
    let v = a.viewer.post("/verify-file", json!({"sha256": sha256(&file.body), "size": file.body.len()})).await.ok();
    assert_eq!(v["matches"][0]["type"], "export");
    assert_eq!(
        a.viewer.post("/verify-file", json!({"sha256": sha256(b"RIFFdata of a recording"), "size": 23})).await.ok()["matches"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
