//! Stored files, jobs and figures when something goes wrong in between.

use crate::common::*;
use echoes_api::routes::uploads::join_pending;
use serde_json::{Value, json};

async fn sent(site: &Site, a: &Office, name: &str) -> String {
    let data = format!("RIFF {name}").into_bytes();
    let ask = json!({"workspace_id": a.workspace, "filename": name, "size": data.len(), "classification": "internal"});
    let id = a.operator.post("/uploads", ask).await.ok()["id"].as_str().unwrap().to_owned();
    let put = a.operator.request("PUT", &format!("/uploads/{id}/parts/0")).header("x-part-sha256", sha256(&data)).body(data);
    a.operator.send(put).await.ok();
    let part = site.text(&format!("SELECT blob_id::text FROM upload_parts WHERE upload_id = '{id}'")).await;
    a.operator.post(&format!("/uploads/{id}/complete"), json!({})).await.ok();
    part
}

#[tokio::test]
async fn one_broken_upload_does_not_hold_up_the_others() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let broken = sent(&site, &a, "first.wav").await;
    sent(&site, &a, "second.wav").await;
    // The key of the stored part cannot be opened, for whatever reason.
    site.sql(&format!("UPDATE blobs SET wrapped_key = '\\x00' WHERE id = '{broken}'")).await;
    let _ = join_pending(&site.state).await;
    let state = "SELECT string_agg(i.status || ':' || (i.sha256 <> '')::text, ',' ORDER BY i.created_at) FROM items i";
    assert_eq!(site.text(state).await, "uploaded:false,uploaded:true");
    // After enough attempts the person is told.
    site.sql("UPDATE uploads SET join_attempts = 10, join_after = now() WHERE status = 'joining'").await;
    join_pending(&site.state).await.unwrap();
    assert_eq!(site.text("SELECT string_agg(coalesce(error_code, '-'), ',' ORDER BY created_at) FROM items").await, "upload_damaged,-");
}

#[tokio::test]
async fn a_passing_fault_does_not_end_a_job() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok();
    site.sql("CREATE TABLE aside AS SELECT wrapped_key FROM items; UPDATE items SET wrapped_key = '\\x00'").await;
    assert!(site.claim(&["ingest_media"]).await.is_none());
    assert_eq!(site.text("SELECT status FROM jobs").await, "queued");
    site.sql("UPDATE items SET wrapped_key = (SELECT wrapped_key FROM aside); UPDATE jobs SET run_after = now()").await;
    assert!(site.claim(&["ingest_media"]).await.is_some());
}

#[tokio::test]
async fn keeping_time_is_not_shortened_without_a_reason() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let path = format!("/items/{item}");
    a.admin.patch(&path, json!({"retention_until": "2090-01-01"})).await.ok();
    a.admin.patch(&path, json!({"retention_until": "2091-01-01"})).await.ok();
    for until in [Value::Null, json!("2030-01-01")] {
        a.admin.patch(&path, json!({"retention_until": until})).await.refused(400, "invalid_request");
        a.admin.patch(&path, json!({"retention_until": until, "reason": "set by mistake"})).await.ok();
        a.admin.patch(&path, json!({"retention_until": "2091-01-01"})).await.ok();
    }
}

#[tokio::test]
async fn report_figures_are_complete() {
    let site = Site::new().await;
    let root = site.setup().await;
    // More events than a table shows.
    site.sql("INSERT INTO audit_log (chain, seq, actor, action, detail, at_ms, prev_hash, body_hash, entry_hash) SELECT '00000000-0000-0000-0000-000000000000', 100000 + n, 'system', 'sign_in.failed', '{}', (extract(epoch FROM now()) * 1000)::bigint, 'x', 'x', 'x' FROM generate_series(1, 5200) n").await;
    root.post("/reports/security_events/run", json!({"format": "json", "from": "2025-01-01", "to": "2027-12-01"})).await.ok();
    let id = root.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    let v = root.get(&format!("/reports/runs/{id}/file")).await.ok();
    let failed = v["summary"].as_array().unwrap().iter().find(|f| f["label"] == "Failed sign-ins").unwrap();
    assert_eq!(failed["value"], 5200);
}

// The tests below use functions that came with the fixes.

#[tokio::test]
async fn a_file_that_could_not_be_removed_is_removed_later() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let blob = site.text("SELECT original_blob_id::text FROM items").await;
    // Something in the way: a folder cannot be removed like a file.
    let path = site.blob_path(&blob);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    a.admin
        .post(&format!("/items/{item}/dispose"), json!({"reason": "keeping time is over", "step_up": site.step_up(&a.admin).await}))
        .await
        .ok();
    assert_eq!(site.text("SELECT coalesce(string_agg(blob_id::text, ','), '') FROM blob_purges").await, blob);
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, b"still here").unwrap();
    echoes_api::blob::purge(&site.state).await.unwrap();
    assert!(!path.exists());
    assert_eq!(site.count("SELECT count(*) FROM blob_purges").await, 0);
    // A file that no row names, such as after a crash in the middle of an upload.
    let kept = site.recording(&a.operator, &a.workspace, "Two", "internal").await;
    let kept = site.blob_path(&site.text(&format!("SELECT original_blob_id::text FROM items WHERE id = '{kept}'")).await);
    let (old, new) = (site.blob_path("11111111-1111-4111-8111-111111111111"), site.blob_path("22222222-2222-4222-8222-222222222222"));
    for file in [&old, &new] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"x").unwrap();
    }
    let two_days_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 3600);
    for file in [&old, &kept] {
        std::fs::File::options().write(true).open(file).unwrap().set_modified(two_days_ago).unwrap();
    }
    echoes_api::blob::sweep(&site.state).await.unwrap();
    assert_eq!((old.exists(), new.exists(), kept.exists()), (false, true, true));
}
