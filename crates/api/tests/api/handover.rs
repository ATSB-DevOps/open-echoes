//! The device in the hands of a witness (CONTRACT section 22).

use crate::common::*;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::Duration;

/// A slanting stroke.
pub const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAKAAAAA8CAAAAADEAO7JAAAAyElEQVR42u3YuxXAIAwDQEbw/ssmVcqA/9ZLxARXgJG1LvCzCCSQQAIJJPCPQBGBBwoIcgtEQL7eQQFBbh8JAvL4iqeRqjEziVTPwSmkaVBPIM0/STfS9dV1It1/cRcyFBY6kOE0U41MiVuVyLQ8WIVMDawVyPREnY0sifyZyLKdJAtZujRlIMu3uiiyZe2MINv2Yi+ydXH3INubBStypPqwIMe6GS1ytDzSIMfbrRMSon6DBz5IaCDsHSSQQAIJJJBAAgn8NvAGEp4PUtJNtpUAAAAASUVORK5CYII=";

pub struct Room {
    pub a: Office,
    pub item: String,
    pub statement: String,
}
impl Room {
    pub fn path(&self, action: &str) -> String {
        format!("/statements/{}/{action}", self.statement)
    }
    pub fn start(&self, role: &str) -> Value {
        json!({"statement_id": self.statement, "expected_version": 2, "role": role})
    }
}
pub fn signature(role: &str, version: i64) -> Value {
    json!({"expected_version": version, "signer_name": "Ali bin Abu", "signer_role": role, "method": "drawn", "image_png_base64": PNG, "consent_text": "This is true."})
}
/// A statement that was read back through an interpreter and waits for signatures, at version 2.
pub async fn room(site: &Site, root: &Person) -> Room {
    let a = site.office(root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "Hidden title", "internal").await;
    a.operator
        .put(&format!("/items/{item}/speakers"), json!([{"label": "Speaker 1", "name": "Ali bin Abu", "role": "witness"}]))
        .await
        .ok();
    let segment = a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].clone();
    let templates = a.operator.get("/templates").await.ok();
    let template = templates["items"].as_array().unwrap().iter().find(|t| t["style"] == "qa").unwrap().clone();
    let s = a.operator.post(&format!("/items/{item}/statements"), json!({"template_id": template["id"], "language": "en"})).await.ok();
    let r = Room { a, item, statement: s["id"].as_str().unwrap().to_owned() };
    let mut header = json!({});
    for f in template["header_fields"].as_array().unwrap() {
        header[f["key"].as_str().unwrap()] = "filled in".into();
    }
    let blocks = json!([{"id": "b1", "type": "qa", "question": "When?", "answer": "In March.", "segment_ids": [segment]}]);
    r.a.operator
        .put(&format!("/statements/{}", r.statement), json!({"header": header, "blocks": blocks, "expected_version": 1}))
        .await
        .ok();
    r.a.operator.post(&r.path("submit"), json!({"expected_version": 2})).await.ok();
    let read = json!({"expected_version": 2, "language": "ms", "method": "interpreter", "interpreter_name": "Puan Lim", "corrections": [], "confirmed": true});
    r.a.operator.post(&r.path("readback"), read).await.ok();
    r
}
async fn audited(site: &Site, r: &Room, action: &str) -> i64 {
    let sql =
        format!("SELECT count(*) FROM audit_log WHERE chain = '{}' AND action = '{action}' AND object_id = '{}'", r.a.department, r.item);
    site.count(&sql).await
}

#[tokio::test]
async fn every_other_route_is_closed_to_the_witness() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let officer = &r.a.operator;
    let v = officer.post("/me/handover", r.start("witness")).await.ok();
    assert_eq!(officer.get("/me").await.ok(), v, "nothing about the officer");
    assert_eq!(
        (v["handover"]["statement_id"].as_str(), v["handover"]["version"].as_i64(), v["handover"]["ends_with"].as_str()),
        (Some(r.statement.as_str()), Some(2), Some("password"))
    );
    assert_eq!(v.as_object().unwrap().len(), 1);
    let document = officer.get("/openapi.json").await.ok();
    let allowed = ["GET /me", "GET /statements/{id}/signing", "POST /statements/{id}/sign", "POST /me/handover/end", "POST /auth/step-up"];
    let mut walked = 0;
    for (path, ops) in document["paths"].as_object().unwrap() {
        for (method, op) in ops.as_object().unwrap() {
            let name = format!("{} {}", method.to_uppercase(), path.trim_start_matches("/api/v1"));
            if op["security"] == json!([]) {
                continue;
            }
            // Both the statement in hand and the item behind it, wherever an id goes.
            for id in [&r.statement, &r.item] {
                let mut real = path.trim_start_matches("/api/v1").to_owned();
                for part in ["id", "item_id", "segment_id", "job_id", "key_id", "warning_id"] {
                    real = real.replace(&format!("{{{part}}}"), id);
                }
                let real = real.replace("{kind}", "usage_and_cost").replace("{n}", "0");
                let answer = officer.send(officer.request(&method.to_uppercase(), &real).json(&json!({}))).await;
                if allowed.contains(&name.as_str()) && (id == &r.statement || !path.contains("{id}")) {
                    assert_ne!(answer.status, 403, "{name}: {}", answer.json());
                } else {
                    assert_eq!((answer.status, answer.json()["error"]["code"].as_str()), (403, Some("handed_over")), "{name} with {id}");
                }
                walked += 1;
            }
        }
    }
    assert!(walked > 200, "{walked}");
    // Signing out reads the session by itself. It must not leave the witness with a sign-in page and the officer's trail cut.
    officer.post("/auth/logout", json!({})).await.refused(403, "handed_over");
    // Ways round the comparison of the path.
    for path in [
        "/me/",
        "/ME",
        "/me/../items",
        "//api/v1/items",
        &format!("/statements/{}/signing/", r.statement),
        &format!("/items/{}/media?x=/signing", r.item),
    ] {
        let answer = officer.get(path).await;
        assert!(answer.status == 403 || answer.status == 404, "{path} answered {}", answer.status);
        assert!(!String::from_utf8_lossy(&answer.body).contains("Hidden title"));
    }
    // A new tab has the same session.
    let tab = Person { client: officer.client.clone(), id: officer.id.clone(), email: officer.email.clone() };
    tab.get(&format!("/items/{}", r.item)).await.refused(403, "handed_over");
    // The officer's other devices and other people go on.
    let elsewhere = site.sign_in(&officer.email, PASSWORD).await;
    elsewhere.get(&format!("/items/{}", r.item)).await.ok();
    r.a.admin.get(&format!("/items/{}", r.item)).await.ok();
    officer.get(&format!("/items/{}", r.item)).await.refused(403, "handed_over");
}

#[tokio::test]
async fn the_witness_reads_and_signs_once() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let officer = &r.a.operator;
    for (who, body, status, code) in [
        (&r.a.viewer, r.start("witness"), 403, "forbidden"),
        (&root, r.start("witness"), 404, "not_found"),
        (officer, r.start("officer"), 400, "invalid_request"),
        (officer, json!({"statement_id": r.statement, "expected_version": 1, "role": "witness"}), 409, "version_conflict"),
    ] {
        who.post("/me/handover", body).await.refused(status, code);
    }
    officer.post("/me/handover/end", json!({"password": PASSWORD})).await.refused(409, "not_handed_over");
    officer.post("/me/handover", r.start("witness")).await.ok();
    let text = officer.get(&r.path("signing")).await.ok();
    assert_eq!(
        (text["blocks"][0]["answer"].as_str(), text["suggested_name"].as_str(), text["signed"].clone()),
        (Some("In March."), Some("Ali bin Abu"), json!(false))
    );
    let all = text.to_string();
    for hidden in ["segment_ids", "item_id", "Hidden title", "gaps", "operator-alpha", "origin", "\"signatures\"", "readback"] {
        assert!(!all.contains(hidden), "{hidden}: {all}");
    }
    for body in [signature("officer", 2), signature("interpreter", 2), signature("witness", 1)] {
        officer.post(&r.path("sign"), body).await.refused(403, "handed_over");
    }
    let v = officer.post(&r.path("sign"), signature("witness", 2)).await.ok();
    assert_eq!((v["signed"].clone(), v.get("signatures")), (json!(true), None));
    officer.post(&r.path("sign"), signature("witness", 2)).await.refused(409, "already_signed");
    assert_eq!(officer.get(&r.path("signing")).await.ok()["signed"], true, "after a reload");
    assert_eq!(officer.post("/me/handover/end", json!({"password": PASSWORD})).await.status, 204);
    let s = officer.get(&format!("/statements/{}", r.statement)).await.ok();
    assert_eq!((s["status"].as_str(), s["signatures"].as_array().unwrap().len()), (Some("signed"), 1));
    // The interpreter next.
    officer.post("/me/handover", r.start("interpreter")).await.ok();
    let text = officer.get(&r.path("signing")).await.ok();
    assert_eq!((text["suggested_name"].as_str(), text["signed"].clone()), (Some("Puan Lim"), json!(false)));
    officer.post(&r.path("sign"), signature("interpreter", 2)).await.ok();
    assert_eq!((audited(&site, &r, "handover.started").await, audited(&site, &r, "handover.ended").await), (2, 1));
    let handed = format!(
        "SELECT count(*) FROM audit_log WHERE chain = '{}' AND action = 'statement.signed' AND detail LIKE '%\"handed_over\":true%'",
        r.a.department
    );
    assert_eq!(site.count(&handed).await, 2);
    // The officer signs without a handover, and the lock says so for each signature.
    assert_eq!(officer.post("/me/handover/end", json!({"password": PASSWORD})).await.status, 204);
    officer.post(&r.path("sign"), signature("officer", 2)).await.ok();
    let second = site.admin_of(&root, &r.a, "second").await;
    let s = second.post(&r.path("lock"), json!({"expected_version": 2})).await.ok();
    let marks =
        |list: &serde_json::Value| list["signatures"].as_array().unwrap().iter().map(|x| x["handed_over"].as_bool()).collect::<Vec<_>>();
    assert_eq!((marks(&s), &s["lock_valid"]), (vec![Some(true), Some(true), Some(false)], &json!(true)));
    let mut tx = echoes_api::db::Tx::system(&site.state).await.unwrap();
    let row = echoes_api::content::statements::row(&mut tx, r.statement.parse().unwrap(), false).await.unwrap();
    let key = echoes_api::content::ItemKey::by_id(&mut tx, &site.state, row.department_id, row.item_id).await.unwrap();
    let document = echoes_api::content::statements::signed_document(&key, &row).unwrap().unwrap();
    assert_eq!(marks(&serde_json::from_str(&document).unwrap()), [Some(true), Some(true), Some(false)]);
}

#[tokio::test]
async fn nobody_else_signs_in_the_session_of_the_officer() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let officer = &r.a.operator;
    let path = format!("/statements/{}", r.statement);
    for role in ["witness", "interpreter"] {
        officer.post(&r.path("sign"), signature(role, 2)).await.refused(409, "handover_needed");
        r.a.admin.post(&r.path("sign"), signature(role, 2)).await.refused(409, "handover_needed");
    }
    let key = crate::integration::system(&site, &root, &r.a, "admin", json!(["transcripts:read", "items:write"]), json!({})).await;
    assert_eq!(key.client.post(&r.path("sign"), signature("officer", 2)).await.status, 403);
    assert_eq!(site.count("SELECT count(*) FROM signatures").await, 0);
    assert_eq!(officer.get(&path).await.ok()["status"], "read_back");

    // One signature for each role, also under another name and from another device.
    let elsewhere = site.sign_in(&officer.email, PASSWORD).await;
    elsewhere.post("/me/handover", r.start("witness")).await.ok();
    officer.sign(&r.statement, 2, "witness").await;
    let mut other = signature("witness", 2);
    other["signer_name"] = "Somebody Else".into();
    let answer = elsewhere.post(&r.path("sign"), other).await;
    assert!(answer.json()["error"]["message"].as_str().unwrap().contains("hand the device back"), "{}", answer.json());
    answer.refused(409, "already_signed");
    officer.post("/me/handover", r.start("witness")).await.refused(409, "already_signed");
    officer.sign(&r.statement, 2, "officer").await;
    let mut other = signature("officer", 2);
    other["signer_name"] = "Somebody Else".into();
    officer.post(&r.path("sign"), other).await.refused(409, "already_signed");
    let v = officer.get(&path).await.ok();
    let given: Vec<(&str, bool)> = v["signatures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["signer_role"].as_str().unwrap(), s["handed_over"].as_bool().unwrap()))
        .collect();
    assert_eq!((given, &v["signed_without_handover"]), (vec![("witness", true), ("officer", false)], &json!([])));
    assert_eq!(
        site.text("SELECT string_agg((detail::json->>'signer_role') || ' ' || (detail::json->>'handed_over'), ', ' ORDER BY seq) FROM audit_log WHERE action = 'statement.signed'").await,
        "witness true, officer false"
    );
    // The way to correct one is to send the statement back. Then everybody signs again.
    let wrong = json!({"code": "signature_invalid", "signer": "witness"});
    assert_eq!(officer.post(&r.path("return"), wrong).await.ok()["version"], 3);
    officer.post(&r.path("submit"), json!({"expected_version": 3})).await.ok();
    let read = json!({"expected_version": 3, "language": "en", "method": "self_read", "corrections": [], "confirmed": true});
    officer.post(&r.path("readback"), read).await.ok();
    officer.sign(&r.statement, 3, "witness").await;
}

/// The log as an earlier version of Echoes wrote it: without the marks of the records, and with what the cases say.
async fn earlier_log(site: &Site, cases: &str) {
    site.tamper(&format!("UPDATE audit_log SET detail = ((CASE {cases} ELSE detail::jsonb END) - 'records')::text")).await;
}

/// The name of an interpreter would say that somebody interpreted.
#[tokio::test]
async fn an_interpreter_signs_only_what_was_read_through_one() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let (officer, second) = (&r.a.operator, site.admin_of(&root, &r.a, "second").await);
    // Handed over, and then the way it was read is another one.
    officer.post("/me/handover", r.start("interpreter")).await.ok();
    site.tamper("UPDATE readbacks SET method = 'self_read'").await;
    let answer = officer.post(&r.path("sign"), signature("interpreter", 2)).await;
    assert!(answer.json()["error"]["message"].as_str().unwrap().contains("give the device back"), "{}", answer.json());
    answer.refused(409, "signer_not_needed");
    assert_eq!(officer.post("/me/handover/end", json!({"password": PASSWORD})).await.status, 204);
    officer.post("/me/handover", r.start("interpreter")).await.refused(409, "signer_not_needed");
    officer.post(&r.path("sign"), signature("interpreter", 2)).await.refused(409, "signer_not_needed");
    assert_eq!(site.count("SELECT count(*) FROM signatures").await, 0);
    // One from before this rule stays, and so does the lock over it.
    site.tamper("UPDATE readbacks SET method = 'interpreter'").await;
    officer.sign(&r.statement, 2, "interpreter").await;
    site.tamper("UPDATE readbacks SET method = 'self_read'").await;
    earlier_log(&site, "WHEN action = 'statement.read_back' THEN (detail::jsonb || '{\"method\": \"self_read\"}') - 'record_sha256'").await;
    officer.sign(&r.statement, 2, "witness").await;
    officer.sign(&r.statement, 2, "officer").await;
    let v = second.post(&r.path("lock"), json!({"expected_version": 2})).await.ok();
    assert_eq!((&v["status"], &v["lock_valid"], v["signatures"].as_array().unwrap().len()), (&json!("locked"), &json!(true), 3));
}

/// From before the server asked for the handover, and before it was written down at all. Such signatures can still be
/// locked, and whoever locks is told first.
#[tokio::test]
async fn earlier_signatures_without_a_handover_are_named() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let (officer, second) = (&r.a.operator, site.admin_of(&root, &r.a, "second").await);
    let path = format!("/statements/{}", r.statement);
    officer.sign(&r.statement, 2, "witness").await;
    officer.post(&r.path("return"), json!({"code": "signer_refused", "signer": "interpreter"})).await.ok();
    officer.post(&r.path("submit"), json!({"expected_version": 3})).await.ok();
    let read = json!({"expected_version": 3, "language": "ms", "method": "interpreter", "interpreter_name": "Puan Lim", "corrections": [], "confirmed": true});
    officer.post(&r.path("readback"), read).await.ok();
    for role in ["witness", "officer", "interpreter"] {
        officer.sign(&r.statement, 3, role).await;
    }
    site.tamper("UPDATE signatures SET handed_over = NULL WHERE version = 2 OR signer_role = 'officer'").await;
    site.tamper("UPDATE signatures SET handed_over = false WHERE version = 3 AND signer_role = 'interpreter'").await;
    earlier_log(
        &site,
        "WHEN action = 'statement.signed' AND (detail::jsonb->>'version' = '2' OR detail::jsonb->>'signer_role' = 'officer') THEN detail::jsonb - 'handed_over'
         WHEN action = 'statement.signed' AND detail::jsonb->>'signer_role' = 'interpreter' THEN detail::jsonb || '{\"handed_over\": false}'",
    )
    .await;
    let v = second.get(&path).await.ok();
    let before = v["signed_without_handover"].clone();
    let one = |version: i64, id: &Value, role: &str, handed_over: Value| json!({"version": version, "signature_id": id, "signer_role": role, "signer_name": "Ali bin Abu", "handed_over": handed_over});
    assert_eq!(
        before,
        json!([
            one(2, &v["sent_back"][0]["signatures"][0]["id"], "witness", Value::Null),
            one(3, &v["signatures"][2]["id"], "interpreter", json!(false))
        ])
    );
    let v = second.post(&r.path("lock"), json!({"expected_version": 3})).await.ok();
    assert_eq!((&v["lock_valid"], &v["signed_without_handover"]), (&json!(true), &before));
    let mut tx = echoes_api::db::Tx::system(&site.state).await.unwrap();
    let row = echoes_api::content::statements::row(&mut tx, r.statement.parse().unwrap(), false).await.unwrap();
    let key = echoes_api::content::ItemKey::by_id(&mut tx, &site.state, row.department_id, row.item_id).await.unwrap();
    drop(tx);
    let document: Value = serde_json::from_str(&echoes_api::content::statements::signed_document(&key, &row).unwrap().unwrap()).unwrap();
    assert_eq!(document["signed_without_handover"], before);
    assert_eq!(
        document["signatures"].as_array().unwrap().iter().map(|s| s["handed_over"].clone()).collect::<Vec<_>>(),
        [json!(true), Value::Null, json!(false)]
    );
    let log = r.a.admin.get(&format!("/audit?department_id={}&action=statement.locked", r.a.department)).await.ok();
    assert_eq!(log["items"][0]["detail"]["signed_without_handover"], json!([before[0]["signature_id"], before[1]["signature_id"]]));
    // The draft as PDF is told as well.
    officer.post(&format!("/items/{}/exports", r.item), json!({"format": "pdf", "statement_id": r.statement})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["statement"]["signed_without_handover"], before);
    // Nobody makes it better afterwards.
    site.tamper("UPDATE signatures SET handed_over = true WHERE signer_role = 'interpreter'").await;
    assert_eq!(second.get(&path).await.ok()["lock_valid"], false);
}

#[tokio::test]
async fn a_text_that_changed_in_the_meantime_is_not_shown() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let officer = &r.a.operator;
    officer.post("/me/handover", r.start("witness")).await.ok();
    r.a.admin.post(&r.path("return"), json!({"expected_version": 2, "code": "text_wrong", "reason": "the date is wrong"})).await.ok();
    officer.get(&r.path("signing")).await.refused(409, "version_conflict");
    officer.post(&r.path("sign"), signature("witness", 2)).await.refused(409, "version_conflict");
    assert_eq!(site.count("SELECT count(*) FROM signatures").await, 0);
}

#[tokio::test]
async fn only_the_officer_takes_the_device_back() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let officer = &r.a.operator;
    officer.post("/me/handover", r.start("witness")).await.ok();
    officer.post("/me/handover/end", json!({})).await.refused(400, "invalid_request");
    let wrong = json!({"password": "not the password"});
    officer.post("/me/handover/end", wrong.clone()).await.refused(400, "wrong_password");
    // With a fresh code.
    let step = site.step_up(officer).await;
    let mut bad = step.clone();
    bad["code"] = format!("{:06}", (step["code"].as_str().unwrap().parse::<u32>().unwrap() + 1) % 1_000_000).into();
    officer.post("/me/handover/end", json!({"step_up": bad})).await.refused(400, "invalid_code");
    assert_eq!(officer.post("/me/handover/end", json!({"step_up": step})).await.status, 204);
    officer.get(&format!("/items/{}", r.item)).await.ok();
    // Guessing is held up, also for the right password.
    officer.post("/me/handover", r.start("witness")).await.ok();
    let mut held = None;
    for _ in 0..12 {
        let answer = officer.post("/me/handover/end", wrong.clone()).await;
        if answer.status == 429 {
            held = Some(answer);
            break;
        }
        answer.refused(400, "wrong_password");
    }
    let held = held.expect("guessing goes on for ever");
    assert!(held.header("retry-after").parse::<u32>().is_ok());
    held.refused(429, "rate_limited");
    officer.post("/me/handover/end", json!({"password": PASSWORD})).await.refused(429, "rate_limited");
    officer.get("/me").await.ok()["handover"].as_object().unwrap();
    assert!(audited(&site, &r, "handover.end_failed").await >= 5);
    // Signing in again in the same browser ends it too, and the old session with it.
    let old = officer.client.clone();
    let v = old.post("/auth/login", json!({"email": officer.email, "password": PASSWORD})).await.ok();
    let mut new = old.clone();
    new.sign_in(json!({"ticket": v["ticket"], "code": site.code_for(&officer.email).await})).await;
    new.get(&format!("/items/{}", r.item)).await.ok();
    old.get("/me").await.refused(401, "unauthenticated");
    assert_eq!(audited(&site, &r, "handover.ended").await, 2);
}

#[tokio::test]
async fn a_device_left_lying_about_ends_its_session() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let officer = &r.a.operator;
    officer.post("/me/handover", r.start("witness")).await.ok();
    echoes_api::handover::expire(&site.state).await.unwrap();
    // Looking at the text does not keep it alive.
    site.sql("UPDATE sessions SET last_seen_at = now() - interval '20 minutes' WHERE handover_at IS NOT NULL").await;
    officer.get(&r.path("signing")).await.ok();
    assert_eq!(
        site.count("SELECT count(*) FROM sessions WHERE handover_at IS NOT NULL AND last_seen_at < now() - interval '19 minutes'").await,
        1
    );
    officer.post(&r.path("sign"), signature("witness", 2)).await.ok();
    assert_eq!(
        site.count("SELECT count(*) FROM sessions WHERE handover_at IS NOT NULL AND last_seen_at > now() - interval '1 minute'").await,
        1
    );
    site.sql("UPDATE sessions SET last_seen_at = now() - interval '31 minutes' WHERE handover_at IS NOT NULL").await;
    officer.get("/me").await.refused(401, "unauthenticated");
    echoes_api::handover::expire(&site.state).await.unwrap();
    echoes_api::handover::expire(&site.state).await.unwrap();
    assert_eq!(audited(&site, &r, "handover.expired").await, 1);
}

#[tokio::test]
async fn live_events_stop_with_the_handover() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let officer = &r.a.operator;
    let mut stream = officer.request("GET", "/events").send().await.unwrap().bytes_stream();
    let mut read = async || {
        let mut text = String::new();
        let mut ended = false;
        while let Ok(next) = tokio::time::timeout(Duration::from_millis(1500), stream.next()).await {
            match next {
                Some(Ok(b)) => text.push_str(&String::from_utf8_lossy(&b)),
                _ => {
                    ended = true;
                    break;
                }
            }
        }
        (text, ended)
    };
    let change = async |title: &str| drop(r.a.admin.patch(&format!("/items/{}", r.item), json!({"title": title})).await.ok());
    change("One").await;
    let (text, ended) = read().await;
    assert!(text.contains(&r.item) && !ended, "{text}");
    officer.post("/me/handover", r.start("witness")).await.ok();
    change("Two").await;
    let (text, ended) = read().await;
    assert!(!text.contains("event: item") && ended, "{text}");
}

#[tokio::test]
async fn real_use_keeps_a_session_and_typing_counts() {
    let site = Site::new().await;
    let root = site.setup().await;
    site.sql("UPDATE sessions SET last_seen_at = now() - interval '29 minutes'").await;
    assert_eq!(root.post("/me/active", json!({})).await.status, 204);
    assert_eq!(site.count("SELECT count(*) FROM sessions WHERE last_seen_at > now() - interval '1 minute'").await, 1);
    site.sql("UPDATE sessions SET last_seen_at = now() - interval '31 minutes'").await;
    root.post("/me/active", json!({})).await.refused(401, "unauthenticated");
}

#[tokio::test]
async fn a_statement_read_through_an_interpreter_is_not_locked_without_the_interpreter() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let (officer, second) = (&r.a.operator, site.admin_of(&root, &r.a, "second").await);
    let refused = async |version: i64, signers: serde_json::Value| {
        let answer = second.post(&r.path("lock"), json!({"expected_version": version})).await;
        let e = answer.json()["error"].clone();
        assert_eq!((answer.status, e["code"].as_str(), &e["signers"]), (409, Some("signatures_missing"), &signers), "{e}");
        for role in signers.as_array().unwrap() {
            assert!(e["message"].as_str().unwrap().contains(role.as_str().unwrap()), "{e}");
        }
    };
    let counts = async || {
        let s = r.a.viewer.get(&format!("/items/{}", r.item)).await.ok()["statements"][0].clone();
        (s["status"].as_str().unwrap().to_owned(), s["version"].as_i64(), s["signatures_done"].as_i64(), s["signatures_needed"].as_i64())
    };
    officer.sign(&r.statement, 2, "officer").await;
    refused(2, json!(["witness", "interpreter"])).await;
    officer.sign(&r.statement, 2, "witness").await;
    refused(2, json!(["interpreter"])).await;
    assert_eq!(counts().await, ("signed".into(), Some(2), Some(2), Some(3)));

    // The interpreter is gone. The way out is to read it again without one, and everybody signs again.
    let v = officer.post(&r.path("return"), json!({"code": "signer_unavailable", "signer": "interpreter"})).await.ok();
    assert_eq!(
        (v["status"].as_str(), v["version"].as_i64(), &v["signatures"], &v["readback"]),
        (Some("draft"), Some(3), &json!([]), &json!(null))
    );
    officer.post(&r.path("submit"), json!({"expected_version": 3})).await.ok();
    let read = json!({"expected_version": 3, "language": "en", "method": "officer_read", "corrections": [], "confirmed": true});
    officer.post(&r.path("readback"), read).await.ok();
    assert_eq!(counts().await, ("read_back".into(), Some(3), Some(0), Some(2)));
    officer.sign(&r.statement, 3, "witness").await;
    refused(3, json!(["officer"])).await;
    officer.post(&r.path("sign"), signature("officer", 3)).await.ok();
    second.post(&r.path("lock"), json!({"expected_version": 3})).await.ok();
    assert_eq!(counts().await, ("locked".into(), Some(3), Some(2), Some(2)));
}

#[tokio::test]
async fn a_change_of_mind_before_signing_counts_the_last_reading() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let (officer, second) = (&r.a.operator, site.admin_of(&root, &r.a, "second").await);
    // Nobody has signed yet. The new version is read without the interpreter.
    officer.post(&r.path("return"), json!({"code": "other", "reason": "the witness reads English after all"})).await.ok();
    officer.post(&r.path("submit"), json!({"expected_version": 3})).await.ok();
    let read = json!({"expected_version": 3, "language": "en", "method": "self_read", "corrections": [], "confirmed": true});
    officer.post(&r.path("readback"), read).await.ok();
    for role in ["witness", "officer"] {
        officer.sign(&r.statement, 3, role).await;
    }
    second.post(&r.path("lock"), json!({"expected_version": 3})).await.ok();
}
