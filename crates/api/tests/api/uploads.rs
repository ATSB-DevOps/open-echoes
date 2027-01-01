use crate::common::*;
use echoes_api::routes::uploads::{PART_SIZE, join_pending, purge_expired};
use serde_json::{Value, json};

struct Sending<'a> {
    who: &'a Person,
    id: String,
    data: Vec<u8>,
}
impl Sending<'_> {
    fn part(&self, n: usize) -> &[u8] {
        let size = PART_SIZE as usize;
        &self.data[n * size..((n + 1) * size).min(self.data.len())]
    }
    async fn put(&self, who: &Person, n: usize, data: &[u8], sha: &str) -> Reply {
        who.send(who.request("PUT", &format!("/uploads/{}/parts/{n}", self.id)).header("x-part-sha256", sha).body(data.to_vec())).await
    }
    async fn send(&self, n: usize) -> Reply {
        self.put(self.who, n, self.part(n), &sha256(self.part(n))).await
    }
    async fn complete(&self) -> Reply {
        self.who.post(&format!("/uploads/{}/complete", self.id), json!({})).await
    }
}
/// Two full parts and a short one.
fn data() -> Vec<u8> {
    (0..PART_SIZE as usize * 2 + 1000).map(|i| (i * 31 % 251) as u8).collect()
}
async fn begin<'a>(who: &'a Person, office: &Office, data: Vec<u8>, sha: Option<String>) -> Sending<'a> {
    let v = who
        .post("/uploads", json!({"workspace_id": office.workspace, "filename": "long interview.wav", "size": data.len(), "classification": "internal", "language_hints": ["ms"], "client_sha256": sha}))
        .await
        .ok();
    assert_eq!((v["part_size"].as_i64(), &v["received"]), (Some(PART_SIZE), &json!([])));
    Sending { who, id: v["id"].as_str().unwrap().into(), data }
}

#[tokio::test]
async fn an_upload_goes_on_after_an_interruption() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let bytes = data();
    let sha = sha256(&bytes);
    let up = begin(&a.operator, &a, bytes, Some(sha.clone())).await;
    up.send(2).await.ok();
    up.send(0).await.ok();
    up.complete().await.refused(409, "upload_incomplete");
    // The browser was closed. It asks what has arrived and sends the rest.
    let v = a.operator.get(&format!("/uploads/{}", up.id)).await.ok();
    assert_eq!(v["received"], json!([0, 2]));
    assert_eq!(up.send(1).await.ok()["received"], json!([0, 1, 2]));
    let first = up.complete().await;
    assert_eq!(first.status, 202);
    let item = first.json()["item"].clone();
    assert_eq!((item["status"].as_str(), item["stage"].as_str()), (Some("uploaded"), Some("checking")));
    // The answer was lost: the same request gives the same item.
    for again in [up.complete().await.ok(), a.operator.get(&format!("/uploads/{}", up.id)).await.ok()] {
        assert_eq!((again["state"].as_str(), &again["item_id"], &again["item"]["id"]), (Some("complete"), &item["id"], &item["id"]));
    }
    assert_eq!(join_pending(&site.state).await.unwrap(), 1);
    let path = format!("/items/{}", item["id"].as_str().unwrap());
    let v = a.operator.get(&path).await.ok();
    assert_eq!((v["sha256"].as_str(), v["status"].as_str()), (Some(sha.as_str()), Some("uploaded")));
    let file = a.operator.get(&format!("{path}/original")).await;
    assert_eq!(sha256(&file.body), sha);
    assert_eq!(site.count("SELECT count(*) FROM blobs WHERE kind = 'upload_part' AND deleted_at IS NULL").await, 0);
    assert_eq!(
        std::fs::read_dir(site.state.blobs.root())
            .unwrap()
            .flatten()
            .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten())
            .count(),
        1,
        "only the joined file is left on disk"
    );
    site.transcribed(item["id"].as_str().unwrap()).await;
}

#[tokio::test]
async fn parts_are_checked_one_by_one() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let up = begin(&a.operator, &a, data(), None).await;
    up.send(0).await.ok();
    up.send(0).await.ok();
    let other: Vec<u8> = up.part(0).iter().map(|b| b ^ 1).collect();
    up.put(up.who, 0, &other, &sha256(&other)).await.refused(409, "part_conflict");
    up.put(up.who, 1, up.part(1), &sha256(b"something else")).await.refused(400, "hash_mismatch");
    up.put(up.who, 1, b"short", &sha256(b"short")).await.refused(400, "part_size");
    up.put(up.who, 3, b"beyond", &sha256(b"beyond")).await.refused(400, "part_size");
    // Two at the same moment: both may say yes, one is kept.
    let (x, y) = tokio::join!(up.send(1), up.send(1));
    x.ok();
    y.ok();
    assert_eq!(site.count("SELECT count(*) FROM upload_parts").await, 2);
    assert_eq!(site.count("SELECT count(*) FROM blobs WHERE kind = 'upload_part'").await, 2);
}

#[tokio::test]
async fn a_wrong_whole_file_ends_in_a_failed_item() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let up = begin(&a.operator, &a, b"not what was hashed".to_vec(), Some(sha256(b"what was hashed"))).await;
    up.send(0).await.ok();
    let id = up.complete().await.ok()["item"]["id"].as_str().unwrap().to_owned();
    join_pending(&site.state).await.unwrap();
    let v = a.operator.get(&format!("/items/{id}")).await.ok();
    assert_eq!((v["status"].as_str(), v["error"]["code"].as_str()), (Some("failed"), Some("hash_mismatch")));
    assert!(site.claim(&["ingest_media"]).await.is_none());
    a.operator.post(&format!("/items/{id}/reprocess"), json!({"options": {"diarize": true}})).await.refused(409, "no_original");
    // The same with a single request.
    let form = reqwest::multipart::Form::new()
        .text("workspace_id", a.workspace.clone())
        .text("classification", "internal")
        .text("client_sha256", sha256(b"other"));
    let form = form.part("file", reqwest::multipart::Part::bytes(b"abc".to_vec()).file_name("a.wav"));
    a.operator.send(a.operator.request("POST", "/items").multipart(form)).await.refused(400, "hash_mismatch");
}

#[tokio::test]
async fn only_the_person_who_started_can_go_on() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let up = begin(&a.operator, &a, b"mine".to_vec(), None).await;
    let path = format!("/uploads/{}", up.id);
    for other in [&a.admin, &root] {
        other.get(&path).await.refused(404, "not_found");
        up.put(other, 0, b"mine", &sha256(b"mine")).await.refused(404, "not_found");
        other.post(&format!("{path}/complete"), json!({})).await.refused(404, "not_found");
        other.delete(&path).await.refused(404, "not_found");
    }
    up.send(0).await.ok();
    assert_eq!(a.operator.delete(&path).await.status, 204);
    a.operator.get(&path).await.refused(404, "not_found");
    a.viewer
        .post("/uploads", json!({"workspace_id": a.workspace, "filename": "a.wav", "size": 5, "classification": "internal"}))
        .await
        .refused(403, "forbidden");
}

#[tokio::test]
async fn size_is_limited_before_anything_is_sent() {
    let site = Site::with(&[("ECHOES_MAX_UPLOAD_MB", "1")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let ask = |size: i64| json!({"workspace_id": a.workspace, "filename": "a.wav", "size": size, "classification": "internal"});
    a.operator.post("/uploads", ask(1024 * 1024 + 1)).await.refused(413, "too_large");
    a.operator.post("/uploads", ask(0)).await.refused(400, "invalid_request");
    a.operator.post("/uploads", ask(1024 * 1024)).await.ok();
    a.operator.upload(&a.workspace, "x", "internal", &vec![7; 1024 * 1024 + 1]).await.refused(413, "too_large");
    assert_eq!(site.count("SELECT count(*) FROM items").await, 0);
}

#[tokio::test]
async fn unfinished_uploads_are_purged_after_two_days() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let up = begin(&a.operator, &a, b"half".to_vec(), None).await;
    up.send(0).await.ok();
    let blob: uuid::Uuid = sqlx::query_scalar("SELECT blob_id FROM upload_parts").fetch_one(&site.db).await.unwrap();
    let file = site.blob_path(&blob.to_string());
    assert!(file.exists());
    assert_eq!(purge_expired(&site.state).await.unwrap(), 0);
    assert_eq!(
        site.count("SELECT count(*) FROM uploads WHERE expires_at BETWEEN now() + interval '47 hours' AND now() + interval '49 hours'")
            .await,
        1
    );
    site.sql("UPDATE uploads SET expires_at = now() - interval '1 minute'").await;
    a.operator.get(&format!("/uploads/{}", up.id)).await.refused(404, "not_found");
    assert_eq!(up.send(0).await.status, 404);
    assert_eq!(purge_expired(&site.state).await.unwrap(), 1);
    assert!(!file.exists());
    let v: Value = a.admin.get(&format!("/audit?department_id={}&action=upload.", a.department)).await.ok();
    assert_eq!(v["items"][0]["action"], "upload.expired");
}
