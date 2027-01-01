//! Certificates and statements: what exactly was approved, by whom, and what was there before each change.

use crate::common::*;
use serde_json::{Value, json};

use crate::handover::PNG;

async fn segments(who: &Person, item: &str) -> Value {
    who.get(&format!("/items/{item}/segments")).await.ok()
}
fn path(v: &Value) -> String {
    format!("/segments/{}", v["id"].as_str().unwrap())
}
async fn last_audit(who: &Person, office: &Office, action: &str) -> Value {
    who.get(&format!("/audit?department_id={}&action={action}", office.department)).await.ok()["items"][0]["detail"].clone()
}

#[tokio::test]
async fn a_certificate_covers_the_text_that_was_read() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let certify = format!("/items/{item}/certify");
    let read = segments(&a.admin, &item).await;
    // While the administrator reads, someone changes a word, and then a name.
    a.operator.patch(&path(&read["items"][0]), json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    let body = certify_body;
    a.admin.post(&certify, body(&read)).await.refused(409, "transcript_changed");
    let read = segments(&a.admin, &item).await;
    a.operator.put(&format!("/items/{item}/speakers"), json!([{"label": "Speaker 1", "name": "Puan Lim", "role": "officer"}])).await.ok();
    a.admin.post(&certify, body(&read)).await.refused(409, "transcript_changed");
    let read = segments(&a.admin, &item).await;
    assert_eq!(a.admin.get(&format!("/items/{item}")).await.ok()["transcript_version"], read["transcript_version"]);
    a.admin.post(&certify, body(&read)).await.ok();
    // The hash can be made again from what the reader saw.
    let lines: Vec<Value> = read["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let (name, role) = if s["speaker"] == "Speaker 1" { (json!("Puan Lim"), json!("officer")) } else { (Value::Null, Value::Null) };
            // The word "invois" was replaced, so nothing is in dispute any more.
            json!([s["id"], s["revision"], s["start_ms"], s["end_ms"], s["speaker"], name, role, s["text"], []])
        })
        .collect();
    let covered = json!({"format": "echoes-transcript-v2", "segments": lines});
    let detail = last_audit(&a.admin, &a, "item.certified").await;
    assert_eq!(detail["transcript_sha256"], sha256(serde_json::to_string(&covered).unwrap().as_bytes()), "{detail}");
    // Taking a certificate back closes it; it does not go away.
    a.admin.post(&format!("/items/{item}/reopen"), json!({"reason": "a name is wrong"})).await.ok();
    a.admin.post(&certify, body(&read)).await.ok();
    let state = "SELECT string_agg(coalesce(reopen_reason, 'open'), ',' ORDER BY certified_at) FROM certifications";
    assert_eq!(site.text(state).await, "a name is wrong,open");
    for sql in ["DELETE FROM certifications", "UPDATE certifications SET transcript_sha256 = 'x'"] {
        assert!(sqlx::raw_sql(sql).execute(&site.db).await.is_err(), "{sql}");
    }
}

#[tokio::test]
async fn nobody_who_worked_on_a_transcript_certifies_it() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let (named, translated, fresh) =
        (site.admin_of(&root, &a, "named").await, site.admin_of(&root, &a, "translated").await, site.admin_of(&root, &a, "fresh").await);
    let segment = segments(&a.admin, &item).await["items"][0].clone();
    a.admin.patch(&path(&segment), json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    named.put(&format!("/items/{item}/speakers"), json!([{"label": "Speaker 1", "name": "Ali", "role": "witness"}])).await.ok();
    let made = a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let lines: Vec<Value> =
        work.context["segments"].as_array().unwrap().iter().map(|s| json!({"segment_id": s["id"], "text": "x"})).collect();
    assert_eq!(work.result(json!({"segments": lines})).await.0, 204);
    let line = format!("/renditions/{}/segments/{}", made["id"].as_str().unwrap(), segment["id"].as_str().unwrap());
    assert!(translated.patch(&line, json!({"text": "when do you pay", "expected_revision": 1})).await.status < 300);
    // Whoever comes last must not hide the others.
    a.operator.patch(&path(&segment), json!({"text": "bila anda bayar invois", "expected_revision": 2})).await.ok();
    let body = certify_body(&segments(&a.admin, &item).await);
    let certify = format!("/items/{item}/certify");
    for who in [&a.admin, &named, &translated] {
        who.post(&certify, body.clone()).await.refused(403, "self_certify");
        assert_eq!(who.get(&format!("/items/{item}")).await.ok()["worked_on_by_me"], true);
    }
    assert_eq!(fresh.get(&format!("/items/{item}")).await.ok()["worked_on_by_me"], false);
    fresh.post(&certify, body).await.ok();
}

#[tokio::test]
async fn names_never_become_speaker_labels() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let segment = path(&segments(&a.operator, &item).await["items"][0]);
    a.operator.patch(&segment, json!({"speaker": "Encik Ali", "expected_revision": 1})).await.refused(400, "unknown_speaker");
    let v = a.operator.patch(&segment, json!({"speaker": "Speaker 2", "expected_revision": 1})).await.ok();
    assert_eq!(v["speaker"], "Speaker 2");
    a.operator.upload(&a.workspace, "Two", "internal", b"RIFF").await.ok();
    let work = site.claim(&["ingest_media"]).await.unwrap();
    let playback = work.blob("playback", b"x").await;
    let result = |start: i64, end: i64, speaker: &str| {
        json!({"duration_ms": 5000, "playback_blob_id": playback, "peaks": [], "step_ms": 50, "languages": [], "segments": [
            {"start_ms": start, "end_ms": end, "speaker": speaker, "language": "ms", "text": "a", "words": [{"t": "a", "s": start, "e": end}], "flags": []}]})
    };
    for (start, end, speaker) in [(0, 10, "Encik Ali"), (10, 5, "Speaker 1"), (-5, 5, "Speaker 1")] {
        let (status, v) = work.result(result(start, end, speaker)).await;
        assert_eq!((status, v["error"]["code"].as_str()), (400, Some("invalid_result")), "{start} {end} {speaker}: {v}");
    }
    assert_eq!(work.result(result(0, 10, "Channel 2")).await.0, 204);
    assert_eq!(site.count("SELECT count(*) FROM speakers WHERE label LIKE '%Ali%'").await, 0);
}

#[tokio::test]
async fn every_change_keeps_what_was_there_before() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let list = segments(&a.operator, &item).await;
    let segment = path(&list["items"][0]);
    a.operator.patch(&segment, json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    let first = last_audit(&a.admin, &a, "segment.edited").await;
    let (before, after) =
        (first["before_hmac_sha256"].as_str().unwrap().to_owned(), first["after_hmac_sha256"].as_str().unwrap().to_owned());
    assert!(before != after && before.len() == 64);
    // Keyed with the item's key: a guess at the text cannot be confirmed from the log.
    assert_ne!(after, sha256(b"bila anda bayar inbois"));
    a.operator.patch(&segment, json!({"text": "bila anda bayar invois", "expected_revision": 2})).await.ok();
    let second = last_audit(&a.admin, &a, "segment.edited").await;
    assert_eq!(
        (second["before_hmac_sha256"].as_str(), second["after_hmac_sha256"].as_str()),
        (Some(after.as_str()), Some(before.as_str()))
    );
    let speakers = format!("/items/{item}/speakers");
    for name in ["Ali", "Abu"] {
        a.operator.put(&speakers, json!([{"label": "Speaker 1", "name": name, "role": "witness"}])).await.ok();
    }
    // Saying the same again is no change.
    a.operator.put(&speakers, json!([{"label": "Speaker 1", "name": "Abu", "role": "witness"}])).await.ok();
    assert_eq!(site.count("SELECT count(*) FROM speaker_changes").await, 2);
    let named = last_audit(&a.admin, &a, "item.speakers_changed").await;
    assert!(named["speakers"][0]["name_before_hmac_sha256"].is_string() && !named.to_string().contains("Abu"), "{named}");
    // A translated line.
    let made = a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let id = &list["items"][1]["id"];
    assert_eq!(work.result(json!({"segments": [{"segment_id": id, "text": "last March"}]})).await.0, 204);
    let line = format!("/renditions/{}/segments/{}", made["id"].as_str().unwrap(), id.as_str().unwrap());
    for (n, text) in ["in March", "in March last year"].iter().enumerate() {
        a.operator.patch(&line, json!({"text": text, "expected_revision": n + 1})).await.ok();
    }
    let v = a.viewer.get(&format!("{line}/history")).await.ok();
    let all: Vec<_> =
        v["items"].as_array().unwrap().iter().map(|x| (x["rev"].as_i64(), x["text"].as_str(), x["source"].as_str())).collect();
    assert_eq!(
        all,
        [
            (Some(1), Some("last March"), Some("machine")),
            (Some(2), Some("in March"), Some("human")),
            (Some(3), Some("in March last year"), Some("human"))
        ]
    );
    assert_eq!(v["items"][2]["author"]["id"], a.operator.id.as_str());
    assert!(last_audit(&a.admin, &a, "rendition.edited").await["before_hmac_sha256"].is_string());
}

#[tokio::test]
async fn a_segment_can_be_split_anywhere() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let list = segments(&a.operator, &item).await;
    // Times that run backwards came in before they were checked.
    site.sql(&format!("UPDATE segments SET start_ms = 3900, end_ms = 2000 WHERE id = '{}'", list["items"][1]["id"].as_str().unwrap()))
        .await;
    a.operator.post(&format!("{}/split", path(&list["items"][1])), json!({"at_char": 4, "expected_revision": 1})).await.ok();
    // In the middle of "anda": both halves of the word stay in step with the text.
    a.operator.post(&format!("{}/split", path(&list["items"][0])), json!({"at_char": 7, "expected_revision": 1})).await.ok();
    let list = segments(&a.operator, &item).await;
    for s in list["items"].as_array().unwrap().iter().take(2) {
        let words: Vec<_> = s["words"].as_array().unwrap().iter().map(|w| w["t"].as_str().unwrap()).collect();
        assert_eq!(words.join(" "), s["text"].as_str().unwrap());
    }
    assert_eq!((list["items"][0]["text"].as_str(), list["items"][1]["text"].as_str()), (Some("bila an"), Some("da bayar invois")));
}

#[tokio::test]
async fn corrections_compare_the_first_text_with_the_last() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let list = segments(&a.operator, &item).await;
    let segment = path(&list["items"][0]);
    // A word is changed and changed back; another one is really corrected, and the segments are joined.
    for (n, text) in ["bila dia bayar invois", "bila anda bayar invois", "bila anda bayar inbois"].into_iter().enumerate() {
        a.operator.patch(&segment, json!({"text": text, "expected_revision": n + 1})).await.ok();
    }
    let same = json!({"speaker": "Speaker 1", "expected_revision": 1});
    a.operator.patch(&path(&list["items"][1]), same).await.ok();
    a.operator.post(&format!("{segment}/merge-next"), json!({"expected_revision": 4})).await.ok();
    let read = segments(&a.admin, &item).await;
    a.admin.post(&format!("/items/{item}/certify"), certify_body(&read)).await.ok();
    let v = a.admin.get(&format!("/dashboards/department?department_id={}", a.department)).await.ok();
    assert_eq!(v["corrections_per_100_words"][0]["value"], 12.5, "one of eight words: {}", v["corrections_per_100_words"]);
    // The certificate is about the text as it stands, not about the segment that went into it.
    let certified = async |s: &Value| a.viewer.get(&format!("{}/lineage", path(s))).await.ok()["certified"].clone();
    assert!(certified(&list["items"][0]).await.is_object());
    assert!(certified(&list["items"][1]).await.is_null());
}

#[tokio::test]
async fn statements_are_approved_as_they_were_read() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let second = site.admin_of(&root, &a, "second").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let segment = segments(&a.viewer, &item).await["items"][0]["id"].clone();
    let templates = a.operator.get("/templates").await.ok();
    let template = templates["items"].as_array().unwrap().iter().find(|t| t["style"] == "qa").unwrap().clone();
    let s = a.operator.post(&format!("/items/{item}/statements"), json!({"template_id": template["id"], "language": "en"})).await.ok();
    let path = format!("/statements/{}", s["id"].as_str().unwrap());
    let mut header = json!({});
    for f in template["header_fields"].as_array().unwrap() {
        header[f["key"].as_str().unwrap()] = "filled in".into();
    }
    let save = |answer: &str, version: i64| {
        json!({"header": header, "expected_version": version,
        "blocks": [{"id": "b1", "type": "qa", "question": "When?", "answer": answer, "segment_ids": [segment]}]})
    };
    a.admin.put(&path, save("In March.", 1)).await.ok();
    a.operator.put(&path, save("In April.", 2)).await.ok();
    let post = async |who: &Person, action: &str, version: i64, mut body: Value| {
        body["expected_version"] = version.into();
        who.post(&format!("{path}/{action}"), body).await
    };
    let read = json!({"language": "ms", "method": "officer_read", "corrections": [], "confirmed": true});
    let sign = |role: &str| json!({"signer_name": "Ali bin Abu", "signer_role": role, "method": "drawn", "image_png_base64": PNG, "consent_text": "This is true."});
    // Each step names the version that was on the screen.
    post(&a.operator, "submit", 2, json!({})).await.refused(409, "version_conflict");
    post(&a.operator, "submit", 3, json!({})).await.ok();
    post(&a.operator, "readback", 2, read.clone()).await.refused(409, "version_conflict");
    let unnamed = a.operator.post(&format!("{path}/readback"), read.clone()).await;
    assert!((400..500).contains(&unnamed.status), "a confirmation of no version in particular is refused: {}", unnamed.status);
    let v = post(&a.operator, "readback", 3, read).await.ok();
    assert_eq!(v["readback"]["confirmed"], true);
    post(&a.operator, "sign", 2, sign("witness")).await.refused(409, "version_conflict");
    for role in ["witness", "officer"] {
        a.operator.sign(s["id"].as_str().unwrap(), 3, role).await;
    }
    assert_eq!(a.admin.get(&path).await.ok()["worked_on_by_me"], true);
    post(&a.admin, "lock", 3, json!({})).await.refused(403, "self_certify");
    post(&second, "lock", 2, json!({})).await.refused(409, "version_conflict");
    let v = post(&second, "lock", 3, json!({})).await.ok();
    assert_eq!((v["status"].as_str(), v["lock_valid"].clone()), (Some("locked"), json!(true)));
    let submitted = last_audit(&a.admin, &a, "statement.submitted").await;
    assert_eq!(submitted["content_sha256"], last_audit(&a.admin, &a, "statement.locked").await["content_sha256"]);
    // A name can change without touching the lock; what was signed cannot.
    site.sql("UPDATE users SET display_name = 'Someone Else'").await;
    assert_eq!(a.viewer.get(&path).await.ok()["lock_valid"], true);
    site.tamper("UPDATE signatures SET method = 'thumbprint' WHERE signer_role = 'witness'").await;
    assert_eq!(a.viewer.get(&path).await.ok()["lock_valid"], false);
}

#[tokio::test]
async fn words_in_dispute_do_not_pass_silently() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let certify = format!("/items/{item}/certify");
    let read = segments(&a.admin, &item).await;
    let count = certify_body(&read)["accept_open_marks"].as_i64().expect("the recording has a word in dispute");
    let version = &read["transcript_version"];
    // The figure that dashboards use is not what counts.
    site.sql("UPDATE segments SET disputed_words = 0").await;
    let note = "Heard it twice, it is not clear";
    for body in [
        json!({"expected_transcript_version": version}),
        json!({"expected_transcript_version": version, "note": note}),
        json!({"expected_transcript_version": version, "note": note, "accept_open_marks": count + 1}),
        json!({"expected_transcript_version": version, "note": note, "accept_open_marks": 0}),
        json!({"expected_transcript_version": version, "note": "  ", "accept_open_marks": count}),
        json!({"expected_transcript_version": version, "accept_open_marks": count}),
    ] {
        let r = a.admin.post(&certify, body).await;
        assert_eq!((r.status, &r.json()["error"]["code"], &r.json()["error"]["count"]), (409, &json!("open_marks"), &json!(count)));
    }
    assert_eq!(a.admin.get(&format!("/items/{item}")).await.ok()["status"], "needs_review");
    assert_eq!(
        site.count("SELECT (SELECT count(*) FROM certifications) + (SELECT count(*) FROM audit_log WHERE action = 'item.certified')").await,
        0
    );
    assert_eq!(read["open_marks"], count);
    let body = json!({"expected_transcript_version": version, "note": note, "accept_open_marks": count});
    a.admin.post(&certify, body).await.ok();
    let detail = last_audit(&a.admin, &a, "item.certified").await;
    assert_eq!(detail["open_marks"], count);
    assert!(!detail.to_string().contains(note));
    let certified = a.viewer.get(&format!("{}/lineage", path(&read["items"][0]))).await.ok()["certified"].clone();
    assert_eq!((&certified["open_marks"], &certified["note"]), (&json!(count), &json!(note)));
    a.admin.post(&format!("/items/{item}/exports"), json!({"format": "docx"})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["certification"], json!({"open_marks": count, "note": note}));
    // Once a person has settled the word there is nothing to accept.
    a.admin.post(&format!("/items/{item}/reopen"), json!({"reason": "the word is clear now"})).await.ok();
    a.admin.post(&format!("/items/{item}/exports"), json!({"format": "docx"})).await.ok();
    assert!(site.claim(&["export"]).await.unwrap().context["certification"].is_null());
    for s in read["items"].as_array().unwrap() {
        a.operator.patch(&path(s), json!({"accept_words": true, "expected_revision": s["revision"]})).await.ok();
    }
    let read = segments(&a.admin, &item).await;
    assert_eq!(read["open_marks"], 0);
    a.admin.post(&certify, json!({"expected_transcript_version": read["transcript_version"]})).await.ok();
    assert_eq!(last_audit(&a.admin, &a, "item.certified").await["open_marks"], 0);
}
