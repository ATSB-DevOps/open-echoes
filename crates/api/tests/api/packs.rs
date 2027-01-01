//! Evidence packs describe one moment, and what is in them can be checked against the signed log.

use crate::common::*;
use serde_json::{Value, json};
use std::io::Read;

pub async fn ask(who: &Person, item: &str) -> String {
    who.post(&format!("/items/{item}/exports"), json!({"format": "evidence_pack"})).await.ok()["id"].as_str().unwrap().to_owned()
}
/// Hands in every rendering that a pack needs, except those left out.
pub async fn deliver_without(work: &Work, left_out: &[&str]) -> (u16, Value) {
    let statements = work.context["statements"].as_array().map_or(0, Vec::len);
    let mut members = vec![];
    if !work.context["pictures"].is_null() {
        let id = work.blob("export", b"%PDF pictures").await;
        members.push(json!({"path":"pictures.pdf","blob_id":id}));
    }
    for name in echoes_api::evidence::renderings(statements).iter().filter(|n| !left_out.contains(&n.as_str())) {
        let id = work.blob("export", b"%PDF").await;
        members.push(json!({"path": name, "blob_id": id, "sha256": sha256(b"%PDF")}));
    }
    work.result(json!({"members": members})).await
}
pub async fn deliver(work: &Work) -> (u16, Value) {
    deliver_without(work, &[]).await
}
pub struct Opened(zip::ZipArchive<std::io::Cursor<Vec<u8>>>);
impl Opened {
    fn text(&mut self, name: &str) -> String {
        let mut out = String::new();
        self.0.by_name(name).unwrap_or_else(|e| panic!("{name}: {e}")).read_to_string(&mut out).unwrap();
        out
    }
    pub fn json(&mut self, name: &str) -> Value {
        serde_json::from_str(&self.text(name)).unwrap()
    }
}
/// Downloads a pack and runs the script inside it.
pub async fn open(site: &Site, who: &Person, job: &str) -> Opened {
    let file = who.get(&format!("/exports/{job}/file")).await;
    assert_eq!(file.status, 200, "{}", file.json());
    let mut pack = Opened(zip::ZipArchive::new(std::io::Cursor::new(file.body.to_vec())).unwrap());
    let (zip, script) = (site.dir.path().join("pack.zip"), site.dir.path().join("verify.py"));
    std::fs::write(&zip, &file.body).unwrap();
    std::fs::write(&script, pack.text("verify.py")).unwrap();
    let out = std::process::Command::new("python3").arg(&script).arg(&zip).arg(site.state.signing.fingerprint()).output().unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if let Ok(keep) = std::env::var("ECHOES_KEEP_PACKS") {
        std::fs::copy(&zip, format!("{keep}/{job}.zip")).unwrap();
    }
    pack
}
pub async fn locked_statement(site: &Site, root: &Person, a: &Office, item: &str) -> String {
    let (second, id) = signed_statement(site, root, a, item).await;
    second.post(&format!("/statements/{id}/lock"), json!({"expected_version": 2})).await.ok();
    id
}
/// Signed by both, and an administrator who can lock it.
pub async fn signed_statement(site: &Site, root: &Person, a: &Office, item: &str) -> (Person, String) {
    let second = site.admin_of(root, a, "second").await;
    let segment = a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].clone();
    let templates = a.operator.get("/templates").await.ok();
    let template = templates["items"].as_array().unwrap().iter().find(|t| t["style"] == "qa").unwrap().clone();
    let s = a.operator.post(&format!("/items/{item}/statements"), json!({"template_id": template["id"], "language": "en"})).await.ok();
    let id = s["id"].as_str().unwrap().to_owned();
    let mut header = json!({});
    for f in template["header_fields"].as_array().unwrap() {
        header[f["key"].as_str().unwrap()] = "filled in".into();
    }
    let blocks = json!([{"id": "b1", "type": "qa", "question": "When?", "answer": "In March.", "segment_ids": [segment]}]);
    a.operator.put(&format!("/statements/{id}"), json!({"header": header, "blocks": blocks, "expected_version": 1})).await.ok();
    let read = json!({"expected_version": 2, "language": "ms", "method": "officer_read", "corrections": [], "confirmed": true});
    a.operator.post(&format!("/statements/{id}/submit"), json!({"expected_version": 2})).await.ok();
    a.operator.post(&format!("/statements/{id}/readback"), read).await.ok();
    a.operator.sign(&id, 2, "witness").await;
    a.operator.sign(&id, 2, "officer").await;
    (second, id)
}

#[tokio::test]
async fn a_pack_is_made_from_one_moment() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let job = ask(&a.admin, &item).await;
    let work = site.claim(&["export"]).await.unwrap();
    // While the worker draws the PDFs, someone corrects the text.
    let segment = a.operator.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    a.operator.patch(&format!("/segments/{segment}"), json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    assert_eq!(deliver(&work).await.0, 204);
    assert_eq!(a.admin.get(&format!("/jobs/{job}")).await.ok()["status"], "queued", "PDFs of the old text do not go into a pack");
    site.sql("UPDATE jobs SET run_after = now() WHERE status = 'queued'").await;
    let work = site.claim(&["export"]).await.unwrap();
    assert!(work.context.to_string().contains("inbois"));
    // Other work in the department does not matter.
    site.sql("UPDATE jobs SET run_after = now() + interval '1 hour' WHERE status = 'queued'").await;
    a.operator.upload(&a.workspace, "Two", "internal", b"RIFF two").await.ok();
    assert_eq!(deliver(&work).await.0, 204);
    let mut pack = open(&site, &a.admin, &job).await;
    let (manifest, facts) = (pack.json("manifest.json"), pack.json("item.json"));
    let version = a.admin.get(&format!("/items/{item}")).await.ok()["transcript_version"].clone();
    assert_eq!((&manifest["moment"]["transcript_version"], &facts["transcript_version"]), (&version, &version));
    assert_eq!(manifest["moment"]["transcript_sha256"], sha256(pack.text("transcript.canonical.json").as_bytes()));
}

#[tokio::test]
async fn the_audit_extract_starts_at_the_checkpoint_before_the_item() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    site.recording(&a.operator, &a.workspace, "Earlier", "internal").await;
    let before = a.admin.post("/audit/checkpoint", json!({"department_id": a.department})).await.ok();
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    a.admin.certify(&item).await.ok();
    // More than is read at a time.
    let mut tx = echoes_api::db::Tx::system(&site.state).await.unwrap();
    for n in 0..2100 {
        tx.audit(Some(a.department.parse().unwrap()), "workspace.updated", ("workspace", &a.workspace), json!({"n": n}));
    }
    tx.commit().await.unwrap();
    let job = ask(&a.admin, &item).await;
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(deliver(&work).await.0, 204);
    let mut pack = open(&site, &a.admin, &job).await;
    let log = pack.json("audit.json");
    assert_eq!(log["start_checkpoint"]["seq"], before["seq"], "{}", log["start_checkpoint"]);
    assert_eq!(log["entries"][0]["seq"].as_i64(), before["seq"].as_i64().map(|s| s + 1));
    let certificates = pack.json("item.json")["certifications"].clone();
    assert_eq!(certificates[0]["transcript_sha256"], sha256(pack.text("transcript.canonical.json").as_bytes()));
    // The pack says that words were still in dispute, how many, and why that was accepted.
    let manifest = pack.json("manifest.json");
    assert_eq!(manifest["certification"], certificates[0]);
    assert_eq!(certificates[0]["open_marks"], 1);
    assert!(certificates[0]["note"].as_str().unwrap().starts_with("The words in dispute"));
}

#[tokio::test]
async fn a_pack_carries_what_the_lock_signed() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let id = locked_statement(&site, &root, &a, &item).await;
    let job = ask(&a.admin, &item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
    let mut pack = open(&site, &a.admin, &job).await;
    let s = pack.json("statements.json")["statements"][0].clone();
    let locked = a.viewer.get(&format!("/statements/{id}")).await.ok();
    assert_eq!((&s["id"], &s["sha256"]), (&locked["id"], &locked["sha256"]));
    assert_eq!(sha256(s["document"].as_str().unwrap().as_bytes()), locked["sha256"].as_str().unwrap());
    assert!(s["lock_signature"].is_string());
    // What no longer fits its lock is passed on with that finding, and nobody can take it for sound.
    site.tamper("UPDATE signatures SET method = 'thumbprint' WHERE signer_role = 'witness'").await;
    let job = ask(&a.admin, &item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
    let v = a.admin.get(&format!("/jobs/{job}")).await.ok();
    let problems = v["record_check"]["problems"].to_string();
    assert!(v["status"] == "done" && problems.contains(&format!("The locked statement {id} was changed.")), "{v}");
}
