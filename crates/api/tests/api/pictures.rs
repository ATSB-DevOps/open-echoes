use crate::{common::*, packs, records};
use serde_json::{Value, json};

#[tokio::test]
async fn independent_reviews_and_evidence() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (id, p) = with_extra_pictures(
        &site,
        &a.operator,
        &a.workspace,
        "Van",
        vec![json!({"places":["page2"],"outcome":"not_described","reason":"page_scan"})],
    )
    .await;
    let path = format!("/items/{id}");
    let image = format!("/pictures/{p}/image");
    let url = format!("/pictures/{p}");
    let item = a.viewer.get(&path).await.ok();
    assert_eq!(item["status"], "needs_review");
    assert_eq!(item["open_warnings"], 1);
    let segments = format!("{path}/segments");
    let before = a.viewer.get(&segments).await.ok();
    assert_eq!(before["items"], json!([]));
    for kind in ["summary", "extraction", "translation", "translated_file"] {
        a.operator.post(&format!("{path}/renditions"), json!({"kind":kind,"language":"ms"})).await.refused(409, "no_words");
    }
    let template = a.operator.get("/templates").await.ok()["items"][0]["id"].clone();
    a.operator
        .post(&format!("{path}/statements"), json!({"template_id":template,"ai_draft":true,"language":"ms"}))
        .await
        .refused(409, "no_words");
    a.admin.certify(&id).await.refused(409, "warnings_open");
    let w = item["warnings"][0]["id"].as_str().unwrap();
    a.operator.post(&format!("{path}/warnings/{w}/acknowledge"), json!({"note":"Reviewed the original."})).await.ok();
    a.admin.certify(&id).await.ok();
    let cert = site.text("SELECT transcript_sha256 FROM certifications").await;
    let file = a.viewer.get(&image).await;
    assert_eq!(file.header("content-type"), "image/png");
    assert_eq!(file.header("cache-control"), "private, no-store");
    assert_eq!(file.header("x-content-type-options"), "nosniff");
    let mut live = site.state.events.subscribe();
    let confirm = json!({"expected_revision":1,"state":"confirmed"});
    a.viewer.patch(&url, confirm.clone()).await.refused(403, "forbidden");
    a.operator.patch(&url, confirm.clone()).await.ok();
    a.operator.patch(&url, confirm).await.refused(409, "revision_conflict");
    a.operator.patch(&url, json!({"expected_revision":2,"state":"rejected"})).await.refused(400, "invalid_request");
    a.operator.patch(&url, json!({"expected_revision":2,"state":"rejected","reason":"private reason"})).await.ok();
    a.operator
        .patch(&url, json!({"expected_revision":3,"state":"corrected","title":"New title","description":"private opinion"}))
        .await
        .ok();
    assert_eq!(site.count("SELECT count(*) FROM picture_revisions").await, 4);
    assert_eq!(before, a.viewer.get(&segments).await.ok());
    assert_eq!(cert, site.text("SELECT transcript_sha256 FROM certifications").await);
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE detail::text LIKE '%private%'").await, 0);
    let mut seen = 0;
    while let Ok(event) = live.try_recv() {
        assert!(!format!("{event:?}").contains("private"));
        seen += 1;
    }
    assert!(seen >= 3);
    for table in ["webhook_deliveries", "system_events", "jobs"] {
        assert_eq!(site.count(&format!("SELECT count(*) FROM {table} t WHERE to_jsonb(t)::text LIKE '%private opinion%' OR to_jsonb(t)::text LIKE '%private reason%'")).await, 0);
    }
    let list = format!("{path}/pictures");
    let old = a.viewer.get(&list).await.ok();
    let history = &old["items"][0]["revisions"];
    assert_eq!(history[0]["description"], "A blue van.");
    assert_eq!(history[2]["reason"], "private reason");
    assert_eq!(history[3]["description"], "private opinion");
    let scan = old["items"][1]["id"].as_str().unwrap();
    a.operator.post(&format!("/pictures/{scan}/describe"), json!({})).await.ok();
    let one = site.claim(&["describe_pictures"]).await.unwrap();
    assert_eq!(one.context["places"], json!(["page2"]));
    let (_, blob) = one.blob_as("picture", "image/png", b"scan").await;
    assert_eq!(
        one.result(json!({"tiny":1,"pictures":[{"index":1,"places":["page2"],"blob_id":blob["id"],"outcome":"blank"}]})).await.0,
        204
    );
    let now = a.viewer.get(&list).await.ok();
    assert_eq!(&now["items"][0]["revisions"], history);
    assert_eq!(now["items"][0]["state"], "corrected");
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE detail::jsonb->>'reviews_carried'='3'").await, 1);
    let ask = format!("{path}/describe-pictures");
    a.operator.post(&ask, json!({})).await.ok();
    a.operator.post(&ask, json!({})).await.refused(409, "pictures_running");
    let job = packs::ask(&a.admin, &id).await;
    let work = site.claim(&["export"]).await.unwrap();
    let ongoing = site.claim(&["describe_pictures"]).await.unwrap();
    let answer = ongoing
        .call(
            "generate",
            json!({"purpose":"describe_picture","input":{"language":"en","mime":"image/png","image_base64":crate::handover::PNG}}),
        )
        .await;
    assert_eq!(answer.0, 200);
    let reply = packs::deliver(&work).await;
    assert_eq!(reply.0, 204, "{reply:?}");
    let pack = a.admin.get(&format!("/exports/{job}/file")).await.file();
    let files: std::collections::HashMap<_, _> = records::members(&pack).into_iter().collect();
    let paper: Value = serde_json::from_slice(&files["pictures.json"]).unwrap();
    assert!(paper["items"][0].get("revisions").is_none());
    assert_eq!(paper["running"], true);
    assert_eq!(paper["items"][0]["machine"]["description"], "A blue van.");
    assert_eq!(paper["items"][0]["description"], "private opinion");
    assert!(!String::from_utf8_lossy(&files["transcript.canonical.json"]).contains("private"));
    let zip = site.dir.path().join("pictures.zip");
    std::fs::write(&zip, &pack).unwrap();
    let good = records::python(&site, &zip);
    assert_eq!(good, records::page(&site, &zip));
    assert!(good.verdict.starts_with("Complete"), "{good:?}");
    for name in ["pictures/1.png", "pictures.json", "pictures.pdf"] {
        let mut bad = records::members(&pack);
        bad.iter_mut().find(|(path, _)| path == name).unwrap().1.push(0);
        std::fs::write(&zip, records::zipped(bad)).unwrap();
        assert_ne!(records::python(&site, &zip).verdict, good.verdict);
        assert_ne!(records::page(&site, &zip).verdict, good.verdict);
    }
    let database = site.text("SELECT current_database()").await;
    site.sql(&format!("ALTER TABLE pictures ADD COLUMN future text; ALTER DATABASE \"{database}\" SET bytea_output='escape'; ALTER DATABASE \"{database}\" SET DateStyle='SQL, DMY'")).await;
    let result = site.program(&["verify-audit"], &[]).await;
    assert!(result.0, "{}", result.1);
    site.tamper("UPDATE picture_sets SET tiny=99").await;
    assert!(!site.program(&["verify-audit"], &[]).await.0);
}

#[tokio::test]
async fn disabled_and_manual() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.admin
        .patch(
            &format!("/departments/{}", a.department),
            json!({"settings":{"describe_pictures":false,"picture_language":"ms","ai_enabled":false}}),
        )
        .await
        .ok();
    a.admin
        .patch(
            &format!("/departments/{}", a.department),
            json!({"name":"Alpha","settings":{
                "ai_enabled":false,"max_ai_classification":"internal","second_opinion":false,"retention_days":null,
                "allow_self_certify":false,"daily_cost_cap_usd":20,"url_import_hosts":[],"default_classification":null
            }}),
        )
        .await
        .ok();
    let upload = a.operator.upload_as(&a.workspace, "A", "internal", "a.pdf", b"pdf").await.ok();
    let id = upload["id"].as_str().unwrap();
    assert_eq!(site.claim(&["ingest_document"]).await.unwrap().result(json!({"segments":[{"text":"A"}]})).await.0, 204);
    assert!(site.claim(&["describe_pictures"]).await.is_none());
    let path = format!("/items/{id}");
    a.operator.post(&format!("{path}/describe-pictures"), json!({})).await.ok();
    let work = site.claim(&["describe_pictures"]).await.unwrap();
    assert_eq!(work.context["language"], "ms");
    assert_eq!(
        work.call(
            "generate",
            json!({"purpose":"describe_picture","input":{"mime":"image/png","image_base64":crate::handover::PNG,"language":"ms"}})
        )
        .await
        .0,
        403
    );
    let input = site.text("SELECT input_sha256 FROM model_calls WHERE purpose='describe_picture'").await;
    let result = work
        .result(json!({"tiny":0,"pictures":[{
            "outcome":"not_described","reason":"ai_off","places":["page1"],"input_sha256":input
        }]}))
        .await;
    assert_eq!(result.0, 204);
    let set = a.viewer.get(&format!("{path}/pictures")).await.ok();
    assert_eq!(set["items"][0]["model_call_id"], site.text("SELECT id::text FROM model_calls WHERE purpose='describe_picture'").await);
    assert_eq!(a.viewer.get(&path).await.ok()["status"], "needs_review");
}

#[tokio::test]
async fn the_previous_set_is_retained_until_disposal() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (id, p) = with_picture(&site, &a.operator, &a.workspace, "Photograph").await;
    let path = format!("/items/{id}");
    let image = format!("/pictures/{p}/image");
    root.get(&image).await.refused(404, "not_found");
    let step = site.step_up(&root).await;
    let glass=root.post("/break-glass",json!({"department_id":a.department,"reason":"The case officer cannot be reached and the court needs the file.","minutes":10,"step_up":step})).await.ok();
    assert_eq!(root.get(&image).await.status, 200);
    root.patch(&format!("/pictures/{p}"), json!({"expected_revision":1,"state":"confirmed"})).await.refused(403, "forbidden");
    root.post(&format!("/break-glass/{}/end", glass["id"].as_str().unwrap()), json!({})).await.ok();
    root.get(&image).await.refused(404, "not_found");
    a.operator.post(&format!("{path}/reprocess"), json!({"options":{}})).await.ok();
    let ingest = site.claim(&["ingest_document"]).await.unwrap();
    assert_eq!(ingest.result(json!({"segments":[{"text":"abc"}]})).await.0, 204);
    let job = site.claim(&["describe_pictures"]).await.unwrap();
    let list = format!("{path}/pictures");
    let during = a.viewer.get(&list).await.ok();
    assert_eq!(during["running"], true);
    assert_eq!(during["items"][0]["id"], p);
    let copy = site.blob_path(during["items"][0]["blob_id"].as_str().unwrap());
    assert!(copy.exists());
    assert_eq!(job.result(json!({"tiny":2,"pictures":[]})).await.0, 204);
    assert_eq!(a.viewer.get(&list).await.ok()["items"], json!([]));
    assert_eq!(site.count("SELECT count(*) FROM picture_sets").await, 2);
    assert_eq!(a.viewer.get(&image).await.status, 200);
    a.admin.patch(&path, json!({"restricted":true,"legal_hold":true,"retention_until":"2020-01-01","reason":"court case"})).await.ok();
    a.viewer.get(&image).await.refused(404, "not_found");
    a.viewer.get(&list).await.refused(404, "not_found");
    assert_eq!(a.admin.get(&image).await.status, 200);
    let step = site.step_up(&a.admin).await;
    a.admin.post(&format!("{path}/dispose"), json!({"reason":"keeping time is over","step_up":step})).await.refused(409, "legal_hold");
    assert!(copy.exists());
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    a.admin.patch(&path, json!({"restricted":false,"legal_hold":false,"reason":"case closed"})).await.ok();
    let step = site.step_up(&a.admin).await;
    a.admin.post(&format!("{path}/dispose"), json!({"reason":"keeping time is over","step_up":step})).await.ok();
    a.viewer.get(&image).await.refused(409, "item_disposed");
    assert!(!copy.exists());
    assert_eq!(site.count("SELECT count(*) FROM blobs WHERE kind='picture' AND (wrapped_key IS NOT NULL OR deleted_at IS NULL)").await, 0);
    assert_eq!(site.count("SELECT count(*) FROM items WHERE wrapped_key IS NOT NULL").await, 0);
}

#[tokio::test]
async fn the_same_job_does_not_pay_twice() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (id, p) = with_picture(&site, &a.operator, &a.workspace, "Retry").await;
    a.operator.post(&format!("/pictures/{p}/describe"), json!({})).await.ok();
    let job = site.claim(&["describe_pictures"]).await.unwrap();
    assert_eq!(job.context["index"], 0);
    let ask = json!({"purpose":"describe_picture","input":{"language":"en","mime":"image/png","image_base64":crate::handover::PNG}});
    let answer = job.call("generate", ask.clone()).await;
    assert_eq!(answer.0, 200);
    assert_eq!(job.call("fail", json!({"code":"worker_stopped","message":"Stopped.","retryable":true})).await.0, 204);
    site.sql("UPDATE jobs SET run_after=now() WHERE status='queued'").await;
    let retry = site.claim(&["describe_pictures"]).await.unwrap();
    assert_eq!(retry.call("generate", ask).await, answer);
    assert_eq!(site.count("SELECT count(*) FROM model_calls WHERE purpose='describe_picture'").await, 2);
    let (_, blob) = retry.blob_as("picture", "image/png", b"clean picture").await;
    let result=retry.result(json!({"tiny":1,"pictures":[{"index":0,"places":["page1"],"blob_id":blob["id"],"model_call_id":answer.1["model_call_id"],"outcome":"described","title":"A vehicle","description":"A blue van.","width":10,"height":10}]})).await;
    assert_eq!(result.0, 204, "{result:?}");
    let now = a.viewer.get(&format!("/items/{id}/pictures")).await.ok();
    assert_ne!(now["items"][0]["id"], p);
    assert_eq!(now["items"][0]["state"], "unreviewed");
}

#[tokio::test]
async fn a_certificate_and_transcript_before_and_after_a_picture_run() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let made = a.operator.upload_as(&a.workspace, "Photo", "internal", "photo.png", b"a photo").await.ok();
    let id = made["id"].as_str().unwrap();
    let ingest = site.claim(&["ingest_document"]).await.unwrap();
    assert_eq!(ingest.result(json!({"segments":[{"text":"A sign","locator":"page1/p1"}]})).await.0, 204);
    a.admin.certify(id).await.ok();
    let cert = site.text("SELECT transcript_sha256 FROM certifications").await;
    let original = a.viewer.get(&format!("/items/{id}")).await.ok();
    let get = || async {
        let job = packs::ask(&a.admin, id).await;
        let work = site.claim(&["export"]).await.unwrap();
        assert_eq!(packs::deliver(&work).await.0, 204);
        let pack = a.admin.get(&format!("/exports/{job}/file")).await.file();
        records::members(&pack).into_iter().collect::<std::collections::HashMap<_, _>>()
    };
    let before = get().await;
    assert!(!before.contains_key("pictures.json"));
    let work = site.claim(&["describe_pictures"]).await.unwrap();
    let reply = work.call("fail", json!({"code":"worker_stopped","message":"private opinion","retryable":false})).await;
    assert_eq!(reply.0, 204);
    let item = a.viewer.get(&format!("/items/{id}")).await.ok();
    for field in ["status", "warnings", "certification", "transcript_version"] {
        assert_eq!(original[field], item[field]);
    }
    a.operator.post(&format!("/items/{id}/describe-pictures"), json!({})).await.ok();
    let work = site.claim(&["describe_pictures"]).await.unwrap();
    let call = work
        .call(
            "generate",
            json!({"purpose":"describe_picture","input":{"mime":"image/png","image_base64":crate::handover::PNG,"language":"en"}}),
        )
        .await;
    let blob = work.blob_as("picture", "image/png", b"clean picture").await;
    let result = work
        .result(json!({"tiny":0,"pictures":[{
            "places":["page1"],"blob_id":blob.1["id"],"model_call_id":call.1["model_call_id"],
            "outcome":"described","title":"Vehicle","description":"A blue van.","width":10,"height":10
        }]}))
        .await;
    assert_eq!(result.0, 204);
    let after = get().await;
    assert!(after.contains_key("pictures.json"));
    assert_eq!(before["transcript.canonical.json"], after["transcript.canonical.json"]);
    assert_eq!(cert, site.text("SELECT transcript_sha256 FROM certifications").await);
}

#[tokio::test]
async fn reprocessing_queues_behind_an_unfinished_description() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let made = a.operator.upload_as(&a.workspace, "Image", "internal", "a.png", b"photo").await.ok();
    let id = made["id"].as_str().unwrap();
    let read = || async {
        let ingest = site.claim(&["ingest_document"]).await.unwrap();
        assert_eq!(ingest.result(json!({"segments":[{"text":"Words"}]})).await.0, 204);
    };
    read().await;
    let first = site.claim(&["describe_pictures"]).await.unwrap();
    a.operator.post(&format!("/items/{id}/reprocess"), json!({"options":{}})).await.ok();
    read().await;
    assert!(site.claim(&["describe_pictures"]).await.is_none());
    assert_eq!(first.result(json!({"tiny":0,"pictures":[]})).await.0, 204);
    let second = site.claim(&["describe_pictures"]).await.unwrap();
    assert_eq!(second.result(json!({"tiny":1,"pictures":[]})).await.0, 204);
    assert_eq!(site.count("SELECT count(*) FROM picture_sets").await, 2);
}

#[tokio::test]
async fn automatic_pictures_wait_for_ingest() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let kinds = ["describe_pictures", "ingest_document"];
    for i in 0..20 {
        a.operator.upload_as(&a.workspace, "Photos", "internal", "a.pdf", format!("pdf {i}").as_bytes()).await.ok();
        let job = site.claim(&["ingest_document"]).await.unwrap();
        assert_eq!(job.result(json!({"segments":[{"text":"words"}]})).await.0, 204);
    }
    for i in 0..20 {
        if i == 10 {
            let batch = crate::batches::announce(&a.operator, &a, &["late.pdf"]).await;
            crate::batches::send_file(&site, &a.operator, &batch, 0, b"late").await;
            let job = site.claim(&kinds).await.unwrap();
            assert_eq!(job.job["kind"], "ingest_document");
            assert_eq!(job.result(json!({"segments":[{"text":"words"}]})).await.0, 204);
            // A batch at its cap still waits, even for its automatic pictures.
            a.admin.patch(&format!("/departments/{}", a.department), json!({"settings":{"daily_cost_cap_usd":0}})).await.ok();
        }
        let job = site.claim(&kinds).await.unwrap();
        assert_eq!(job.job["kind"], "describe_pictures");
        let pictures: Vec<_> =
            (1..=10).map(|n| json!({"places":[format!("page{n}")],"outcome":"not_described","reason":"page_scan"})).collect();
        assert_eq!(job.result(json!({"tiny":0,"pictures":pictures})).await.0, 204);
    }
    assert!(site.claim(&kinds).await.is_none());
    a.admin.patch(&format!("/departments/{}", a.department), json!({"settings":{"daily_cost_cap_usd":20}})).await.ok();
    let last = site.claim(&kinds).await.unwrap();
    assert_eq!(last.result(json!({"tiny":0,"pictures":[]})).await.0, 204);
}
