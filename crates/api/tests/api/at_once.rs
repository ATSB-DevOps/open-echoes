//! Two people at the same moment: one of them wins, the other is told why not, and the log says what happened. The item is
//! held until both requests wait for it, so that they really come at once, and each pair is tried in both orders.

use crate::common::*;
use crate::handover::{Room, room, signature};
use crate::packs::{ask, deliver};
use serde_json::{Value, json};
use sqlx::Connection;
use std::future::Future;
use std::time::Duration;

/// Both requests, waiting for the item in this order.
async fn at_once(site: &Site, item: &str, first: impl Future<Output = Reply>, second: impl Future<Output = Reply>) -> (Reply, Reply) {
    let mut other = site.db.acquire().await.unwrap();
    let mut block = other.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM items WHERE id = $1::uuid FOR UPDATE").bind(item).execute(&mut *block).await.unwrap();
    let waiting = async |n: i64| {
        let sql = "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'";
        for _ in 0..200 {
            if site.count(sql).await >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{n} requests should wait for the item");
    };
    let second = async {
        waiting(1).await;
        second.await
    };
    let release = async {
        waiting(2).await;
        block.commit().await.unwrap();
    };
    let (a, b, ()) = tokio::join!(first, second, release);
    (a, b)
}
/// How often the log has each of these about the item.
async fn logged(site: &Site, item: &str, actions: &[&str]) -> Vec<i64> {
    let mut out = vec![];
    for action in actions {
        out.push(site.count(&format!("SELECT count(*) FROM audit_log WHERE object_id = '{item}' AND action = '{action}'")).await);
    }
    out
}
/// The records and the log agree, and the chain is whole.
async fn sound(site: &Site, who: &Person, item: &str) {
    let job = ask(who, item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
    let v = who.get(&format!("/jobs/{job}")).await.ok();
    assert_eq!((&v["record_check"]["problems"], &v["record_check"]["not_checked"]), (&json!([]), &json!([])), "{v}");
    assert_eq!((&v["audit_check"]["department"]["valid"], &v["audit_check"]["platform"]["valid"]), (&json!(true), &json!(true)), "{v}");
}
struct Office2 {
    site: Site,
    r: Room,
    /// Two administrators who did not write the statement.
    second: Person,
    third: Person,
}
async fn office() -> Office2 {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = room(&site, &root).await;
    let second = site.admin_of(&root, &r.a, "second").await;
    let third = site.admin_of(&root, &r.a, "third").await;
    Office2 { site, r, second, third }
}
impl Office2 {
    /// Everybody signs version 2.
    async fn signed(&self) {
        for role in ["witness", "interpreter", "officer"] {
            self.r.a.operator.sign(&self.r.statement, 2, role).await;
        }
    }
}

#[tokio::test]
async fn one_signature_for_each_role() {
    for role in ["witness", "officer"] {
        let o = office().await;
        let (site, r) = (&o.site, &o.r);
        if role == "witness" {
            // Two devices, both handed to the witness.
            for who in [&r.a.operator, &o.second] {
                who.post("/me/handover", r.start(role)).await.ok();
            }
        }
        let path = r.path("sign");
        let (a, b) = at_once(site, &r.item, r.a.operator.post(&path, signature(role, 2)), o.second.post(&path, signature(role, 2))).await;
        a.ok();
        b.refused(409, "already_signed");
        assert_eq!(site.count(&format!("SELECT count(*) FROM signatures WHERE signer_role = '{role}'")).await, 1);
        assert_eq!(logged(site, &r.item, &["statement.signed"]).await, [1]);
        let by = site.text("SELECT actor FROM audit_log WHERE action = 'statement.signed'").await;
        assert_eq!(by, format!("user:{}", r.a.operator.id));
        sound(site, &o.third, &r.item).await;
    }
}

#[tokio::test]
async fn one_lock() {
    let o = office().await;
    o.signed().await;
    let (site, r) = (&o.site, &o.r);
    let (path, body) = (r.path("lock"), json!({"expected_version": 2}));
    let (a, b) = at_once(site, &r.item, o.second.post(&path, body.clone()), o.third.post(&path, body.clone())).await;
    let locked = a.ok();
    b.refused(409, "statement_locked");
    let v = o.third.get(&format!("/statements/{}", r.statement)).await.ok();
    assert_eq!((&v["sha256"], &v["lock_valid"]), (&locked["sha256"], &json!(true)));
    assert_eq!(logged(site, &r.item, &["statement.locked"]).await, [1]);
    sound(site, &o.third, &r.item).await;
}

#[tokio::test]
async fn a_lock_against_a_change() {
    let give_back = json!({"code": "text_wrong", "reason": "a date is wrong", "expected_version": 2});
    for lock_first in [true, false] {
        let o = office().await;
        o.signed().await;
        let (site, r) = (&o.site, &o.r);
        let (lock, back) = (r.path("lock"), r.path("return"));
        let lock = o.second.post(&lock, json!({"expected_version": 2}));
        let change = r.a.operator.post(&back, give_back.clone());
        let wanted = if lock_first {
            let (a, b) = at_once(site, &r.item, lock, change).await;
            a.ok();
            b.refused(409, "statement_locked");
            ("locked", 2, [1, 0])
        } else {
            let (a, b) = at_once(site, &r.item, change, lock).await;
            a.ok();
            b.refused(409, "wrong_status");
            ("draft", 3, [0, 1])
        };
        let v = o.third.get(&format!("/statements/{}", r.statement)).await.ok();
        assert_eq!((v["status"].as_str().unwrap(), v["version"].as_i64().unwrap()), (wanted.0, wanted.1));
        assert_eq!(logged(site, &r.item, &["statement.locked", "statement.returned"]).await, wanted.2);
        sound(site, &o.third, &r.item).await;
    }
}

#[tokio::test]
async fn new_words_against_a_lock() {
    // A signed statement cannot be edited at all, whoever comes first.
    let o = office().await;
    o.signed().await;
    let (site, r) = (&o.site, &o.r);
    let path = format!("/statements/{}", r.statement);
    let before = o.third.get(&path).await.ok();
    let edit = json!({"header": before["header"], "blocks": [], "expected_version": 2});
    let lock = r.path("lock");
    let (a, b) = at_once(site, &r.item, r.a.operator.put(&path, edit), o.second.post(&lock, json!({"expected_version": 2}))).await;
    a.refused(409, "wrong_status");
    assert_eq!(b.ok()["content_sha256"], before["content_sha256"]);
    assert_eq!(logged(site, &r.item, &["statement.locked", "statement.saved"]).await, [1, 1], "saved once, before all this");
    sound(site, &o.third, &r.item).await;
}

#[tokio::test]
async fn a_certificate_against_a_correction() {
    for certificate_first in [true, false] {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
        let read = a.admin.get(&format!("/items/{item}/segments")).await.ok();
        let (certify, segment) = (format!("/items/{item}/certify"), format!("/segments/{}", read["items"][1]["id"].as_str().unwrap()));
        let certificate = a.admin.post(&certify, certify_body(&read));
        let correction = a.operator.patch(&segment, json!({"text": "pada bulan April lalu", "expected_revision": 1}));
        let (text, wanted) = if certificate_first {
            let (x, y) = at_once(&site, &item, certificate, correction).await;
            x.ok();
            y.refused(409, "item_certified");
            ("pada bulan Mac lalu", [1, 0])
        } else {
            let (x, y) = at_once(&site, &item, correction, certificate).await;
            x.ok();
            y.refused(409, "transcript_changed");
            ("pada bulan April lalu", [0, 1])
        };
        let now = a.admin.get(&format!("/items/{item}/segments")).await.ok();
        assert_eq!(now["items"][1]["text"], text);
        let status = a.admin.get(&format!("/items/{item}")).await.ok()["status"].clone();
        assert_eq!(status, if certificate_first { "certified" } else { "needs_review" });
        assert_eq!(logged(&site, &item, &["item.certified", "segment.edited"]).await, wanted);
        sound(&site, &a.admin, &item).await;
    }
}

#[tokio::test]
async fn a_disposal_against_an_export() {
    // An export that is asked for, and one whose file is just being handed in.
    for (asked, disposal_first) in [(true, true), (true, false), (false, true), (false, false)] {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
        let path = format!("/items/{item}");
        a.admin.patch(&path, json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
        let step = site.step_up(&a.admin).await;
        let dispose = format!("{path}/dispose");
        let disposal = a.admin.post(&dispose, json!({"reason": "keeping time is over", "step_up": step}));
        let exports = format!("{path}/exports");
        let export = async || a.operator.post(&exports, json!({"format": "txt"})).await;
        if asked {
            if disposal_first {
                let (x, y) = at_once(&site, &item, disposal, export()).await;
                x.ok();
                y.refused(409, "item_disposed");
                assert_eq!(logged(&site, &item, &["item.disposed", "export.requested"]).await, [1, 0]);
            } else {
                let (x, y) = at_once(&site, &item, export(), disposal).await;
                let job = x.ok()["id"].as_str().unwrap().to_owned();
                y.ok();
                let status = site.text(&format!("SELECT status FROM jobs WHERE id = '{job}'")).await;
                assert_eq!(status, "cancelled", "the export was asked for and ended with the item");
                assert_eq!(logged(&site, &item, &["item.disposed", "export.requested", "export.created"]).await, [1, 1, 0]);
            }
        } else {
            let job = export().await.ok()["id"].as_str().unwrap().to_owned();
            let work = site.claim(&["export"]).await.unwrap();
            let blob = work.blob("export", b"the text").await;
            let hand_in = async || work.result(json!({"blob_id": blob})).await.0;
            // The file does not wait for the item, so there is nothing to line them up by: they simply start together.
            let (handed_in, disposed) = if disposal_first {
                let (d, h) = tokio::join!(disposal, hand_in());
                (h, d)
            } else {
                tokio::join!(hand_in(), disposal)
            };
            disposed.ok();
            let status = site.text(&format!("SELECT status FROM jobs WHERE id = '{job}'")).await;
            assert_eq!(status, if handed_in == 204 { "done" } else { "cancelled" });
            let made = i64::from(handed_in == 204);
            assert_eq!(logged(&site, &item, &["item.disposed", "export.created"]).await, [1, made]);
            a.operator.get(&format!("/exports/{job}/file")).await.refused(404, "not_found");
        }
        // Whoever came first: nothing of the item is left, and nothing is still to be done for it.
        assert_eq!(site.count(&format!("SELECT count(*) FROM blobs WHERE item_id = '{item}' AND deleted_at IS NULL")).await, 0);
        assert_eq!(site.count("SELECT count(*) FROM jobs WHERE status IN ('queued', 'running')").await, 0);
        let v: Value = a.admin.get(&path).await.ok();
        assert_eq!((&v["status"], &v["disposal"]["valid"]), (&json!("disposed"), &json!(true)));
    }
}
