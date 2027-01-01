//! A statement that somebody signed can go back, and never quietly. See CONTRACT section 30.

use crate::common::*;
use crate::handover::{Room, room, signature};
use crate::packs::{ask, deliver, open};
use serde_json::{Value, json};

const WORDS: &str = "Encik Ali says the date is wrong";

fn read(version: i64, method: &str) -> Value {
    json!({"expected_version": version, "language": "ms", "method": method, "interpreter_name": "Puan Lim", "corrections": [], "confirmed": true})
}
/// The officer signs, then the witness refuses.
fn refusal() -> Value {
    json!({"code": "signer_refused", "signer": "witness", "reason": WORDS, "expected_version": 2})
}
async fn sign_all(r: &Room, version: i64) {
    r.a.operator.post(&r.path("submit"), json!({"expected_version": version})).await.ok();
    r.a.operator.post(&r.path("readback"), read(version, "officer_read")).await.ok();
    for role in ["witness", "officer"] {
        r.a.operator.sign(&r.statement, version, role).await;
    }
}
/// A pack made now, checked by the script inside it.
async fn pack(site: &Site, r: &Room) -> Value {
    let job = ask(&r.a.admin, &r.item).await;
    let work = site.claim(&["export"]).await.unwrap();
    let told = work.context["statements"][0]["sent_back"].clone();
    assert_eq!(deliver(&work).await.0, 204);
    let v = open(site, &r.a.admin, &job).await.json("statements.json")["statements"][0].clone();
    assert_eq!(
        (&told[0]["code"], &told[0]["signatures"]),
        (&v["sent_back"][0]["code"], &v["sent_back"][0]["signatures"]),
        "the worker is told too"
    );
    v
}

#[tokio::test]
async fn a_refusal_stays_visible_until_and_after_the_lock() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let (officer, second) = (&r.a.operator, site.admin_of(&root, &r.a, "second").await);
    let path = format!("/statements/{}", r.statement);
    officer.post(&r.path("sign"), signature("officer", 2)).await.ok();
    let before = officer.get(&path).await.ok();
    assert_eq!(before["sent_back"], json!([]));

    let v = officer.post(&r.path("return"), refusal()).await.ok();
    assert_eq!(
        (v["status"].as_str(), v["version"].as_i64(), &v["signatures"], &v["readback"], v["returned_reason"].as_str()),
        (Some("draft"), Some(3), &json!([]), &Value::Null, Some(WORDS))
    );
    let gone = &v["sent_back"][0];
    assert_eq!(
        (gone["version"].as_i64(), gone["by"]["id"].as_str(), gone["code"].as_str(), gone["signer"].as_str(), gone["reason"].as_str()),
        (Some(2), Some(officer.id.as_str()), Some("signer_refused"), Some("witness"), Some(WORDS))
    );
    assert_eq!((&gone["signatures"], &gone["readback"]), (&before["signatures"], &before["readback"]), "as they were given");
    // The words are the same, and nothing that was done for them counts any more.
    assert_eq!(v["blocks"], before["blocks"]);
    officer.post(&r.path("sign"), signature("witness", 3)).await.refused(409, "wrong_status");
    second.post(&r.path("lock"), json!({"expected_version": 3})).await.refused(409, "wrong_status");
    officer.post(&r.path("submit"), json!({"expected_version": 3})).await.ok();
    officer.post(&r.path("sign"), signature("witness", 3)).await.refused(409, "wrong_status");

    // Visible to every reader, in the history and in the list.
    let versions = r.a.viewer.get(&format!("{path}/versions")).await.ok()["items"].clone();
    assert_eq!(
        (versions[0]["sent_back"].clone(), &versions[1]["sent_back"], versions[1]["version"].as_i64()),
        (Value::Null, gone, Some(2))
    );
    let row = async || r.a.viewer.get(&format!("/items/{}", r.item)).await.ok()["statements"][0].clone();
    assert_eq!((row().await["sent_back"].as_i64(), row().await["signatures_done"].as_i64()), (Some(1), Some(0)));
    // The log has the code and who had signed, not the words.
    let log = r.a.admin.get(&format!("/audit?department_id={}&action=statement.returned", r.a.department)).await.ok();
    let detail = &log["items"][0]["detail"];
    assert_eq!(
        (detail["from"].as_str(), detail["version"].as_i64(), &detail["sent_back"]),
        (
            Some("signed"),
            Some(3),
            &json!({"version": 2, "content_sha256": gone["content_sha256"], "code": "signer_refused", "signer": "witness", "signed": ["officer"]})
        )
    );
    assert!(!log.to_string().contains("Encik Ali"));
    assert_eq!(site.count("SELECT count(*) FROM statement_versions WHERE position('signer_refused'::bytea IN reason_sealed) > 0").await, 0);

    let v = pack(&site, &r).await;
    let kept = &v["sent_back"][0];
    assert_eq!((&kept["reason"], &kept["signatures"], &kept["at"]), (&json!(WORDS), &before["signatures"], &gone["at"]));
    assert_eq!(sha256(kept["content"].as_str().unwrap().as_bytes()), kept["content_sha256"].as_str().unwrap());

    officer.post(&r.path("return"), json!({"reason": "to the start"})).await.ok();
    sign_all(&r, 3).await;
    let v = second.post(&r.path("lock"), json!({"expected_version": 3})).await.ok();
    assert_eq!((&v["lock_valid"], &v["sent_back"][0], row().await["sent_back"].as_i64()), (&json!(true), gone, Some(1)));
    let v = pack(&site, &r).await;
    let document: Value = serde_json::from_str(v["document"].as_str().unwrap()).unwrap();
    let locked = &document["sent_back"][0];
    assert_eq!(
        (&locked["code"], &locked["by"], &locked["signatures"][0]["signer_role"]),
        (&json!("signer_refused"), &json!(officer.id), &json!("officer"))
    );
    for who in [officer, &second] {
        who.post(&r.path("return"), refusal()).await.refused(409, "statement_locked");
    }
    // Whoever takes the refusal out of the database breaks the lock.
    site.tamper("UPDATE statement_versions SET reason_sealed = NULL WHERE version = 3").await;
    assert_eq!(officer.get(&path).await.ok()["lock_valid"], false);
}

#[tokio::test]
async fn a_refusal_taken_out_of_the_database_is_found_by_the_check_of_the_pack() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    r.a.operator.post(&r.path("sign"), signature("officer", 2)).await.ok();
    r.a.operator.post(&r.path("return"), refusal()).await.ok();
    let check = async || {
        let job = ask(&r.a.admin, &r.item).await;
        assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
        let zip = site.dir.path().join("case.zip");
        std::fs::write(&zip, r.a.admin.get(&format!("/exports/{job}/file")).await.file()).unwrap();
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/verify.py");
        let out = std::process::Command::new("python3").arg(script).arg(zip).arg(site.state.signing.fingerprint()).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let said = check().await;
    assert!(said.contains("SENT BACK by") && said.contains("signer_refused (witness). It had been signed by: officer."), "{said}");
    assert!(said.contains("Complete, unchanged"), "{said}");
    site.tamper("DELETE FROM signatures").await;
    let job = ask(&r.a.admin, &r.item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
    let v = r.a.admin.get(&format!("/jobs/{job}")).await.ok();
    assert_eq!(v["status"], "done", "{v}");
    assert!(v["record_check"]["problems"].to_string().contains("sent back are not the ones that the audit log names"), "{v}");
    let said = check().await;
    assert!(said.contains(crate::records::RECORD_FAILED) && said.contains("PROBLEM: The versions of the statement"), "{said}");
}

#[tokio::test]
async fn an_interpreter_who_is_no_longer_there_is_said_everywhere() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let (officer, second) = (&r.a.operator, site.admin_of(&root, &r.a, "second").await);
    let path = format!("/statements/{}", r.statement);
    let now = async || r.a.viewer.get(&path).await.ok();
    officer.post(&r.path("return"), refusal()).await.ok();
    officer.post(&r.path("submit"), json!({"expected_version": 3})).await.ok();
    officer.post(&r.path("readback"), read(3, "interpreter")).await.ok();
    assert_eq!(now().await["interpreter_dropped"], json!([]), "an interpreter read this one");
    officer.post(&r.path("return"), json!({"code": "text_wrong", "expected_version": 3})).await.ok();
    officer.post(&r.path("submit"), json!({"expected_version": 4})).await.ok();
    assert_eq!(now().await["interpreter_dropped"], json!([]), "nobody has read this one yet");
    officer.post(&r.path("readback"), read(4, "officer_read")).await.ok();
    assert_eq!(now().await["interpreter_dropped"], json!([2, 3]), "the first one was read through one too");
    for role in ["witness", "officer"] {
        officer.sign(&r.statement, 4, role).await;
    }
    // Another statement was begun and left. The lock says so, and is not held up by it.
    let templates = officer.get("/templates").await.ok();
    let new = json!({"template_id": templates["items"][0]["id"], "language": "en"});
    let other = officer.post(&format!("/items/{}/statements", r.item), new).await.ok();
    let v = second.post(&r.path("lock"), json!({"expected_version": 4})).await.ok();
    assert_eq!((&v["lock_valid"], &v["interpreter_dropped"]), (&json!(true), &json!([2, 3])));
    let left = &v["other_unlocked"];
    assert_eq!((left.as_array().unwrap().len(), &left[0]["id"], &left[0]["status"]), (1, &other["id"], &json!("draft")));
    assert_eq!(
        (&left[0]["version"], &left[0]["template_name"], &left[0]["language"]),
        (&json!(1), &templates["items"][0]["name"], &json!("en"))
    );
    assert_eq!(&v["other_unlocked_at_lock"], left);
    // The lock keeps what was so at that moment, whatever becomes of the other one.
    let beside = format!("/statements/{}", other["id"].as_str().unwrap());
    let alone = officer.get(&beside).await.ok();
    assert_eq!((&alone["other_unlocked"], &alone["other_unlocked_at_lock"]), (&json!([]), &Value::Null));
    officer.put(&beside, json!({"header": {}, "blocks": [], "expected_version": 1})).await.ok();
    let v = second.get(&format!("/statements/{}", r.statement)).await.ok();
    assert_eq!((&v["other_unlocked"][0]["version"], &v["other_unlocked_at_lock"]), (&json!(2), left));
    assert_eq!(v["lock_valid"], true);
    let log = r.a.admin.get(&format!("/audit?department_id={}&action=statement.locked", r.a.department)).await.ok();
    assert_eq!(log["items"][0]["detail"]["other_unlocked"], json!([other["id"]]));

    let kept = pack(&site, &r).await;
    let document: Value = serde_json::from_str(kept["document"].as_str().unwrap()).unwrap();
    assert_eq!((&document["format"], &document["interpreter_dropped"]), (&json!("echoes-statement-v4"), &json!([2, 3])));
    assert_eq!(kept["interpreter_dropped"], json!([2, 3]));
    assert_eq!((&document["other_unlocked"], &document["signed_without_handover"]), (left, &json!([])));
    // What went back is signed with how it was read, not only that it went back.
    let earlier = &document["sent_back"][1];
    assert_eq!((&earlier["version"], &earlier["readback"]["method"]), (&json!(3), &json!("interpreter")));
    assert_eq!((&earlier["readback"]["interpreter_name"], &earlier["readback"]["by"]), (&json!("Puan Lim"), &json!(officer.id)));
    site.tamper("UPDATE readbacks SET method = 'officer_read' WHERE version = 3").await;
    assert_eq!(now().await["lock_valid"], false);
}

/// Locks from before the present form of the document stay valid.
#[tokio::test]
async fn an_earlier_lock_stays_valid() {
    use echoes_api::content::{ItemKey, statements};
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let (officer, second) = (&r.a.operator, site.admin_of(&root, &r.a, "second").await);
    officer.post(&r.path("return"), refusal()).await.ok();
    sign_all(&r, 3).await;
    let v = second.post(&r.path("lock"), json!({"expected_version": 3})).await.ok();
    let mut tx = echoes_api::db::Tx::system(&site.state).await.unwrap();
    let item: echoes_api::authz::ItemRow =
        sqlx::query_as("SELECT * FROM items WHERE id = $1").bind(r.item.parse::<uuid::Uuid>().unwrap()).fetch_one(&mut *tx).await.unwrap();
    let key = ItemKey::load(&mut tx, &site.state, &item).await.unwrap();
    drop(tx);
    let at = time::OffsetDateTime::parse(v["locked_at"].as_str().unwrap(), &time::format_description::well_known::Rfc3339).unwrap();
    let id = r.statement.parse::<uuid::Uuid>().unwrap();
    let mut whole = v.clone();
    let latest: Value = serde_json::from_str(pack(&site, &r).await["document"].as_str().unwrap()).unwrap();
    whole["content_sha256"] = latest["content_sha256"].clone();
    // As the versions before would have signed the same statement.
    for (format, has, lacks) in [
        ("echoes-statement-v2", vec![], ["marks_removed", "other_unlocked", "signed_without_handover"]),
        ("echoes-statement-v3", vec!["marks_removed", "interpreter_dropped", "speaker_named"], ["other_unlocked"; 3]),
    ] {
        let others = &json!([{"id": "not in there"}]);
        let (department, by) = (r.a.department.parse().unwrap(), second.id.parse().unwrap());
        let old = statements::lock_document(format, &whole, others, department, by, at);
        assert_eq!((&old["format"], &old["sent_back"][0]["code"]), (&json!(format), &json!("signer_refused")));
        assert_eq!(old["sent_back"][0].get("readback").is_some(), !has.is_empty());
        assert!(has.iter().all(|f| old.get(f).is_some()) && lacks.iter().all(|f| old.get(f).is_none()), "{old}");
        let text = echoes_api::crypto::canonical(&old);
        let sha = sha256(text.as_bytes());
        let sealed = key.seal("statements", "lock_document", id, &text).unwrap();
        let signature = site.state.signing.sign(statements::lock_message(id, &sha).as_bytes());
        let mut conn = site.db.acquire().await.unwrap();
        sqlx::raw_sql("SET session_replication_role = replica").execute(&mut *conn).await.unwrap();
        sqlx::query("UPDATE statements SET lock_document_sealed = $2, sha256 = $3, lock_signature = $4 WHERE id = $1")
            .bind(id)
            .bind(sealed)
            .bind(&sha)
            .bind(signature)
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::raw_sql("SET session_replication_role = DEFAULT").execute(&mut *conn).await.unwrap();
        drop(conn);
        let v = officer.get(&format!("/statements/{}", r.statement)).await.ok();
        assert_eq!((&v["lock_valid"], &v["sha256"], &v["other_unlocked_at_lock"]), (&json!(true), &json!(sha), &Value::Null), "{format}");
    }
}

#[tokio::test]
async fn sending_back_is_no_way_round_anything() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let beta = site.office(&root, "Beta").await;
    let (officer, second) = (&r.a.operator, site.admin_of(&root, &r.a, "second").await);
    // The witness holds the device, before and after signing.
    officer.post("/me/handover", r.start("witness")).await.ok();
    officer.post(&r.path("return"), refusal()).await.refused(403, "handed_over");
    officer.post(&r.path("sign"), signature("witness", 2)).await.ok();
    officer.post(&r.path("return"), refusal()).await.refused(403, "handed_over");
    assert_eq!(officer.post("/me/handover/end", json!({"password": PASSWORD})).await.status, 204);
    r.a.viewer.post(&r.path("return"), refusal()).await.refused(403, "forbidden");
    beta.admin.post(&r.path("return"), refusal()).await.refused(404, "not_found");
    let key = crate::integration::system(&site, &root, &r.a, "admin", json!(["transcripts:read", "items:write"]), json!({})).await;
    assert_eq!(key.client.post(&r.path("return"), refusal()).await.status, 403);

    // A reason from the list, whole and about somebody who has to sign.
    for bad in [
        json!({}),
        json!({"reason": WORDS}),
        json!({"code": "signer_refused"}),
        json!({"code": "signer_refused", "signer": "Encik Ali"}),
        json!({"code": "text_wrong", "signer": "witness"}),
        json!({"code": "other"}),
        json!({"code": "other", "reason": " "}),
        json!({"code": "no_idea", "reason": WORDS}),
        json!({"code": "text_wrong", "reason": "x"}),
    ] {
        officer.post(&r.path("return"), bad).await.refused(400, "invalid_request");
    }
    let mut old = refusal();
    old["expected_version"] = 1.into();
    officer.post(&r.path("return"), old).await.refused(409, "version_conflict");
    assert_eq!(officer.get(&format!("/statements/{}", r.statement)).await.ok()["status"], "signed");

    // Whoever sends it back has worked on it and cannot be the second person. The earlier writers stay writers.
    second.post(&r.path("return"), refusal()).await.ok();
    sign_all(&r, 3).await;
    // Read back without an interpreter this time, so one cannot be named.
    officer.post(&r.path("return"), json!({"code": "signer_refused", "signer": "interpreter"})).await.refused(400, "invalid_request");
    second.post(&r.path("lock"), json!({"expected_version": 3})).await.refused(403, "self_certify");
    let third = site.admin_of(&root, &r.a, "third").await;
    third.post(&r.path("lock"), json!({"expected_version": 3})).await.ok();
}

#[tokio::test]
async fn a_refusal_before_anybody_signed_is_recorded_too() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let officer = &r.a.operator;
    officer.post(&r.path("return"), json!({"reason": WORDS})).await.refused(400, "invalid_request");
    let v = officer.post(&r.path("return"), refusal()).await.ok();
    assert_eq!(
        (v["version"].as_i64(), &v["sent_back"][0]["signatures"], &v["sent_back"][0]["signer"]),
        (Some(3), &json!([]), &json!("witness"))
    );
    officer.post(&r.path("submit"), json!({"expected_version": 3})).await.ok();
    // Before the read-back there is nobody who could refuse.
    officer.post(&r.path("return"), json!({"code": "text_wrong"})).await.refused(400, "invalid_request");
    // It goes back as before: the same version, and nothing in the history.
    let v = officer.post(&r.path("return"), json!({"reason": "a comma is missing"})).await.ok();
    assert_eq!((v["version"].as_i64(), v["sent_back"].as_array().unwrap().len()), (Some(3), 1));
}
