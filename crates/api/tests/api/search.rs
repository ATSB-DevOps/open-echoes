use crate::common::*;
use echoes_api::{
    content::{ItemKey, search, segments::revision_row},
    crypto::DataKey,
    keys,
};
use serde_json::{Value, json};
use std::time::Instant;
use uuid::Uuid;

async fn find(p: &Person, q: &str) -> Value {
    p.post("/search", json!({"q":q})).await.ok()
}

#[tokio::test]
async fn changes_and_recovery() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let one = site.recording(&a.operator, &a.workspace, "Kelabu", "internal").await;
    let two = site.recording(&a.operator, &a.workspace, "Kelabu", "internal").await;
    let raw: Vec<Vec<u8>> = sqlx::query_scalar("SELECT filter_sealed FROM search_summaries").fetch_all(&site.db).await.unwrap();
    assert_eq!(raw.len(), 2);
    assert_ne!(raw[0], raw[1]);
    assert!(raw.iter().all(|v| !v.windows(6).any(|w| w == b"invois")));
    let p = &a.viewer;
    assert_eq!(find(p, "xelabu bulan").await["items"][0]["similar"], true);
    assert_eq!(find(p, "mac invois").await["items"][0]["item_id"], two);
    assert_eq!(find(p, "\"invois pada\"").await["items"], json!([]));
    let path = format!("/items/{one}");
    a.operator.patch(&path, json!({"title":"cerulean"})).await.ok();
    assert_eq!(find(p, "cerulean").await["items"][0]["item_id"], one);
    assert_eq!(find(p, "kelabu").await["items"].as_array().unwrap().len(), 1);
    let seg = p.get(&format!("{path}/segments")).await.ok();
    let line = |i: usize| format!("/segments/{}", seg["items"][i]["id"].as_str().unwrap());
    let (x, y) = (line(0), line(1));
    let (r, s) = tokio::join!(
        a.operator.patch(&x, json!({"expected_revision":1,"text":"lavender flower"})),
        a.operator.patch(&y, json!({"expected_revision":1,"text":"hibiscus"}))
    );
    r.ok();
    s.ok();
    assert_eq!(find(p, "cerulean invois").await["items"], json!([]));
    assert_eq!(find(p, "hibiscus lavender").await["items"][0]["item_id"], one);
    let id = Uuid::parse_str(&one).unwrap();
    for sql in [
        "UPDATE search_summaries SET format=0 WHERE item_id=$1",
        "UPDATE search_summaries SET transcript_version=-1 WHERE item_id=$1",
        "UPDATE search_summaries SET filter_sealed='bad' WHERE item_id=$1",
        "DELETE FROM search_summaries WHERE item_id=$1",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(sql)).bind(id).execute(&site.db).await.unwrap();
        assert_eq!(find(p, "lavender").await["items"][0]["item_id"], one);
        search::backfill(&site.state, &mut Uuid::nil()).await.unwrap();
        assert_eq!(search::missing(&mut site.db.acquire().await.unwrap()).await.unwrap(), 0);
    }
    assert!(search::DAMAGED.load(std::sync::atomic::Ordering::Relaxed) > 0);
}

#[tokio::test]
#[ignore = "three million encrypted lines"]
async fn ten_thousand() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let first =
        a.operator.upload_as(&a.workspace, "Minutes", "internal", "notes.txt", b"minutes").await.ok()["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["ingest_document"]).await.unwrap();
    let segments: Vec<_> =
        (0..300).map(|j| json!({"text":format!("meeting 0 payment number {j} approved"),"language":"en","words":[],"flags":[]})).collect();
    assert_eq!(work.result(json!({"segments":segments,"languages":["en"],"warnings":[]})).await.0, 204);
    let first_id = Uuid::parse_str(&first).unwrap();
    let mut conn = site.db.acquire().await.unwrap();
    let dept = Uuid::parse_str(&a.department).unwrap();
    let parent = keys::department(&mut conn, &site.state, dept).await.unwrap();
    let start = Instant::now();
    // Keep the real item for timing an ordinary correction. All the others need only searchable fields.
    let mut keys = vec![];
    for n in 0..10000 {
        let id = if n == 0 { first_id } else { Uuid::new_v4() };
        let key = if n == 0 {
            ItemKey::by_id(&mut conn, &site.state, dept, id).await.unwrap()
        } else {
            ItemKey { item: id, key: DataKey::random() }
        };
        if n == 0 {
            keys.push(key);
            continue;
        }
        sqlx::query(
            "INSERT INTO items(id, department_id, workspace_id, kind, wrapped_key, title_sealed, mime, size, sha256, source,
                classification, status, options, original_blob_id, created_by, generation, transcript_version)
             SELECT $1, department_id, workspace_id, kind, $2, $3, mime, size, sha256, source, classification, status,
                options, gen_random_uuid(), created_by, 1, 1 FROM items WHERE id = $4",
        )
        .bind(id)
        .bind(keys::wrap_item(&parent, id, &key.key).unwrap())
        .bind(key.seal("items", "title", id, "Minutes").unwrap())
        .bind(first_id)
        .execute(&mut *conn)
        .await
        .unwrap();
        let mut ids = vec![];
        let mut lines = vec![];
        for j in 0..300 {
            let seg = Uuid::new_v4();
            let text = if n == 1 && j == 299 { "periwinkle".to_string() } else { format!("meeting {n} payment number {j} approved") };
            ids.push(seg);
            lines.push(key.seal("segment_revisions", "text", revision_row(seg, 1), &text).unwrap());
        }
        sqlx::query(
            "WITH added AS (
               INSERT INTO segments(id, department_id, item_id, generation, idx)
               SELECT id, $1, $2, 1, i FROM unnest($3::uuid[]) WITH ORDINALITY x(id,i) RETURNING id)
             INSERT INTO segment_revisions(segment_id, revision, department_id, item_id, text_sealed, words_sealed, source, action)
             SELECT id, 1, $1, $2, t, '', 'machine', 'created' FROM unnest($3::uuid[], $4::bytea[]) x(id,t) JOIN added USING(id)",
        )
        .bind(dept)
        .bind(id)
        .bind(ids)
        .bind(lines)
        .execute(&mut *conn)
        .await
        .unwrap();
        keys.push(key);
    }
    eprintln!("seed {:?}", start.elapsed());
    let start = Instant::now();
    for key in keys {
        search::refresh(&mut conn, &key, None).await.unwrap()
    }
    let bytes: i64 = sqlx::query_scalar("SELECT pg_total_relation_size('search_summaries')").fetch_one(&mut *conn).await.unwrap();
    eprintln!("build {:?} table {bytes}", start.elapsed());
    for (label, query) in [("rare", "periwinkle"), ("frequent", "meeting"), ("absent", "marigold"), ("similar", "xeriwinkle")] {
        for pass in 1..=2 {
            let start = Instant::now();
            let v = find(&a.viewer, query).await;
            eprintln!("{label} {pass} {:?} hits {} left {}", start.elapsed(), v["items"].as_array().unwrap().len(), v["unsearched"]);
            if v["unsearched"] == 0 {
                assert_eq!(
                    v["items"].as_array().unwrap().len(),
                    match label {
                        "frequent" => 50,
                        "absent" => 0,
                        _ => 1,
                    }
                );
                if label == "similar" {
                    assert_eq!(v["items"][0]["similar"], true);
                }
            } else {
                assert_eq!(v["truncated"], true);
            }
        }
    }
    let seg: Uuid =
        sqlx::query_scalar("SELECT id FROM segments WHERE item_id=$1 AND idx=0").bind(first_id).fetch_one(&mut *conn).await.unwrap();
    let start = Instant::now();
    a.operator.patch(&format!("/segments/{seg}"), json!({"expected_revision":1,"text":"correction"})).await.ok();
    eprintln!("correction {:?}", start.elapsed());
}

#[tokio::test]
async fn split_join_restore_and_new_pass() {
    let site = Site::new().await;
    let a = site.office(&site.setup().await, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "Minutes", "internal").await;
    let id = Uuid::parse_str(&item).unwrap();
    let rows = a.viewer.get(&format!("/items/{item}/segments")).await.ok();
    let part = format!("/segments/{}", rows["items"][0]["id"].as_str().unwrap());
    let phrase = "\"anda bayar\"";
    a.operator.post(&format!("{part}/split"), json!({"at_char":10,"at_ms":800,"expected_revision":1})).await.ok();
    assert_eq!(find(&a.viewer, phrase).await["items"], json!([]));
    assert_eq!(find(&a.viewer, "bayar").await["items"][0]["item_id"], item);
    a.operator.post(&format!("{part}/merge-next"), json!({"expected_revision":2})).await.ok();
    assert_eq!(find(&a.viewer, phrase).await["items"][0]["item_id"], item);
    for (revision, new, old) in [(3, "oranges", "invois"), (4, "bila anda bayar invois", "oranges"), (5, "lemons", "invois")] {
        a.operator.patch(&part, json!({"text":new,"expected_revision":revision})).await.ok();
        assert_eq!(find(&a.viewer, new).await["items"][0]["item_id"], item);
        assert_eq!(find(&a.viewer, old).await["items"], json!([]));
        assert_eq!(search::missing(&mut site.db.acquire().await.unwrap()).await.unwrap(), 0);
    }
    let dept = Uuid::parse_str(&a.department).unwrap();
    let mut snap = echoes_api::db::search_snapshot(&site.state, &[dept]).await.unwrap();
    let key = ItemKey::by_id(&mut snap, &site.state, dept, id).await.unwrap();
    a.operator.post(&format!("/items/{item}/reprocess"), json!({"options":{"diarize":true}})).await.ok();
    site.transcribed(&item).await;
    let g: i32 =
        sqlx::query_scalar("SELECT generation FROM search_summaries WHERE item_id=$1").bind(id).fetch_one(&mut *snap).await.unwrap();
    assert_eq!(g, 1);
    assert_eq!(search::lines(&mut snap, &key, g).await.unwrap()[0].2, "lemons");
    assert_eq!(find(&a.viewer, "lemons").await["items"], json!([]));
    assert_eq!(find(&a.viewer, "invois").await["items"][0]["item_id"], item);
}

#[tokio::test]
async fn resume_with_bad_item() {
    let site = Site::new().await;
    let a = site.office(&site.setup().await, "Alpha").await;
    for _ in 0..10 {
        site.recording(&a.operator, &a.workspace, "Notes", "internal").await;
    }
    site.sql("DELETE FROM search_summaries; UPDATE items SET wrapped_key='broken' WHERE id=(SELECT id FROM items ORDER BY id LIMIT 1)")
        .await;
    let missing = async || search::missing(&mut site.db.acquire().await.unwrap()).await.unwrap();
    let mut cursor = Uuid::nil();
    search::backfill(&site.state, &mut cursor).await.unwrap();
    assert_eq!(missing().await, 3);
    search::backfill(&site.state, &mut Uuid::nil()).await.unwrap();
    assert_eq!(missing().await, 1);
    assert!(search::FAILURES.load(std::sync::atomic::Ordering::Relaxed) >= 2);
}

#[tokio::test]
async fn answers_do_not_depend_on_inaccessible_text() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let b = site.office(&root, "Beta").await;
    let item = site.recording(&a.operator, &a.workspace, "Minutes", "internal").await;
    let path = format!("/items/{item}");
    a.admin.patch(&path, json!({"restricted":true})).await.ok();
    let before = find(&b.viewer, "orange").await;
    let restricted = find(&a.viewer, "orange").await;
    a.admin.patch(&path, json!({"title":"orange"})).await.ok();
    assert_eq!(find(&b.viewer, "orange").await, before);
    assert_eq!(find(&a.viewer, "orange").await, restricted);
    assert_eq!(find(&a.admin, "orange").await["items"][0]["item_id"], item);
}
