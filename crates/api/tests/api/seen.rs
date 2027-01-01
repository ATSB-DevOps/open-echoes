//! Nobody's word stands for what he has not seen (B-29). The table is seen.txt.

use crate::common::*;
use crate::handover::signature;
use crate::older::{Case, every_route_has_an_answer};
use serde_json::{Value, json};

const TABLE: &str = include_str!("seen.txt");
struct Row {
    what: &'static str,
    route: String,
    fields: Vec<&'static str>,
    answer: &'static str,
}
fn table() -> (Vec<Row>, Vec<String>) {
    let (rows, rest) = TABLE.split_once("\n## ").unwrap();
    let rows = rows.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| {
        let part: Vec<&str> = l.split('|').map(str::trim).collect();
        assert_eq!(part.len(), 4, "{l}");
        Row { what: part[0], route: part[1].into(), fields: part[2].split(' ').filter(|f| *f != "-").collect(), answer: part[3] }
    });
    (rows.collect(), rest.lines().skip(1).filter_map(|l| Some(l.split_once(": ")?.0.to_owned())).collect())
}
#[test]
fn every_route_says_what_must_have_been_seen() {
    let (rows, rest) = table();
    let mut named: Vec<&String> = rows.iter().map(|r| &r.route).collect();
    named.dedup();
    every_route_has_an_answer("seen.txt", &named, &rest);
}

impl Case<'_> {
    async fn statement(&self) -> Value {
        self.a.admin.get(&format!("/statements/{}", self.statement)).await.ok()
    }
    async fn whole(&self) -> Value {
        self.a.admin.get(&self.path("")).await.ok()
    }
    /// The request with everything as a page has it that was loaded just now.
    async fn ask(&self, route: &str) -> (&Person, String, Value) {
        let a = self.a;
        let (segments, item, statement) = (self.segments().await, self.whole().await, self.statement().await);
        let places: Value = segments.iter().map(|s| (s["id"].as_str().unwrap().to_owned(), s["revision"].clone())).collect();
        let speaker = item["speakers"].as_array().unwrap().iter().find(|s| s["label"] == "Speaker 1").unwrap()["revision"].clone();
        let (version, signatures) = (statement["version"].clone(), statement["signatures"].as_array().map_or(0, Vec::len));
        let part = |n: usize| format!("/segments/{}", segments[n]["id"].as_str().unwrap());
        let of = |action: &str| format!("/statements/{}{action}", self.statement);
        match route {
            "PATCH /pictures/{id}" => {
                let id = self.site.text("SELECT id::text FROM pictures ORDER BY id LIMIT 1").await;
                let revision = self.site.count("SELECT max(revision)::bigint FROM picture_revisions").await;
                (&a.operator, format!("/pictures/{id}"), json!({"expected_revision":revision,"state":"confirmed"}))
            }
            "PATCH /renditions/{id}/segments/{segment_id}" => {
                let line = a.admin.get(&format!("/renditions/{}", self.renditions[0])).await.ok()["segments"][0].clone();
                let body =
                    json!({"text": "by hand", "expected_revision": line["revision"], "expected_source_revision": segments[0]["revision"]});
                (&a.operator, format!("/renditions/{}{}", self.renditions[0], part(0)), body)
            }
            "PATCH /segments/{id}" => {
                let body =
                    json!({"speaker": "Speaker 1", "expected_revision": segments[2]["revision"], "expected_speaker_revision": speaker});
                (&a.operator, part(2), body)
            }
            "POST /segments/{id}/split" => {
                (&a.operator, part(2) + "/split", json!({"at_char": 5, "expected_revision": segments[2]["revision"]}))
            }
            "POST /segments/{id}/merge-next" => {
                let body = json!({"expected_revision": segments[0]["revision"], "next_id": segments[1]["id"], "expected_next_revision": segments[1]["revision"]});
                (&a.operator, part(0) + "/merge-next", body)
            }
            "PUT /items/{id}/speakers" => (
                &a.operator,
                self.path("/speakers"),
                json!([{"label": "Speaker 1", "name": "Siti", "role": "witness", "expected_revision": speaker}]),
            ),
            "PUT /statements/{id}" => {
                let blocks =
                    json!([{"id": "b1", "type": "qa", "question": "When?", "answer": "In June.", "segment_ids": [segments[0]["id"]]}]);
                let body = json!({"header": {"name": "Ali"}, "blocks": blocks, "expected_version": version, "seen_segments": places});
                (&a.operator, of(""), body)
            }
            "POST /statements/{id}/confirm-speaker" => {
                (&a.operator, of("/confirm-speaker"), json!({"block_id": "b2", "expected_version": version, "seen_segments": places}))
            }
            "POST /statements/{id}/submit" => (&a.operator, of("/submit"), json!({"expected_version": version})),
            "POST /statements/{id}/readback" => {
                let body =
                    json!({"expected_version": version, "language": "ms", "method": "officer_read", "corrections": [], "confirmed": true});
                (&a.operator, of("/readback"), body)
            }
            "POST /statements/{id}/sign" => (&a.operator, of("/sign"), signature("officer", version.as_i64().unwrap())),
            "POST /statements/{id}/lock" => {
                (&a.admin, of("/lock"), json!({"expected_version": version, "expected_signatures": signatures}))
            }
            "POST /statements/{id}/return" => {
                let body = json!({"code": "text_wrong", "expected_version": version, "expected_signatures": signatures});
                (&a.operator, of("/return"), body)
            }
            "POST /items/{id}/certify" => {
                let mut body = certify_body(&a.admin.get(&self.path("/segments")).await.ok());
                let warnings = item["warnings"].as_array().unwrap().iter().filter(|w| !w["acknowledged_at"].is_null());
                body["warnings_read"] = warnings.map(|w| w["id"].clone()).collect::<Vec<_>>().into();
                (&a.admin, self.path("/certify"), body)
            }
            "POST /items/{id}/reopen" => (
                &a.admin,
                self.path("/reopen"),
                json!({"reason": "a name is wrong", "expected_certification_id": item["certification"]["id"]}),
            ),
            "POST /items/{id}/dispose" => {
                (&a.admin, self.path("/dispose"), json!({"reason": "keeping time is over", "expected_state": item["state"]}))
            }
            "POST /items/{id}/warnings/{warning_id}/acknowledge" => {
                let path = format!("/warnings/{}/acknowledge", item["warnings"][0]["id"].as_str().unwrap());
                (&a.operator, self.path(&path), json!({"note": "Compared with the notes"}))
            }
            other => panic!("nobody knows how to ask for {other}"),
        }
    }
    async fn send_back(&self) {
        let body = match self.statement().await["status"] == "in_review" {
            true => json!({"reason": "The date is wrong"}),
            false => json!({"code": "text_wrong"}),
        };
        self.a.operator.post(&format!("/statements/{}/return", self.statement), body).await.ok();
    }
    /// Sent back, written anew, and taken as far as it was.
    async fn anew(&self, to: usize) {
        self.send_back().await;
        self.save("In May.", self.statement().await["version"].as_i64().unwrap()).await;
        self.confirm().await;
        self.steps(1, to).await;
    }
    /// Unless an earlier confirmation of the same words still holds.
    async fn confirm(&self) {
        let body = json!({"block_id": "b2", "expected_version": self.statement().await["version"]});
        let reply = self.a.operator.post(&format!("/statements/{}/confirm-speaker", self.statement), body).await;
        if reply.status != 200 {
            reply.refused(409, "speaker_already_clear");
        }
    }
    async fn sign(&self, role: &str) {
        self.a.operator.sign(&self.statement, self.statement().await["version"].as_i64().unwrap(), role).await;
    }
    async fn name(&self, name: &str) {
        self.a.operator.put(&self.path("/speakers"), json!([{"label": "Speaker 1", "name": name, "role": "witness"}])).await.ok();
    }
    /// How the thing is when he opens the page.
    async fn before(&self, row: &Row) {
        if row.what == "the picture is checked" {
            with_picture(self.site, &self.a.operator, &self.a.workspace, "Seen").await;
        }
        match (row.route.rsplit('/').next().unwrap(), row.what) {
            ("dispose", what) if what.contains("restricted") => {
                self.a.admin.put(&self.path("/acl"), json!({"user_ids": [self.a.viewer.id]})).await.ok();
            }
            ("submit", _) => self.steps(0, 1).await,
            ("readback", _) => self.steps(0, 2).await,
            ("sign", _) => self.steps(0, 3).await,
            ("lock" | "return", what) if what.contains("written anew") => self.steps(0, 4).await,
            ("lock" | "return", _) => {
                self.steps(0, 3).await;
                self.sign("officer").await;
            }
            ("certify", what) if !what.contains("warning") => self.acknowledge().await,
            ("reopen", _) => {
                self.acknowledge().await;
                self.a.admin.certify(&self.item).await.ok();
            }
            _ => {}
        }
    }
    /// What somebody else does meanwhile.
    async fn meanwhile(&self, what: &str) {
        let text = async |n: usize| drop(self.change(n, json!({"text": "lain sekali"})).await.ok());
        match what {
            "the picture is checked" => {
                let (who, path, body) = self.ask("PATCH /pictures/{id}").await;
                who.patch(&path, body).await.ok();
            }
            "the source line beside his correction goes to another speaker" => {
                self.change(0, json!({"speaker": "Speaker 2"})).await.ok();
            }
            "the translated line is corrected" => self.correct(0).await,
            "the part is edited" | "the part is edited before it is split" => text(2).await,
            "the source line beside his correction is edited" | "the part is edited before it is joined" | "a cited part is edited" => {
                text(0).await
            }
            "the part after it is edited before they are joined" => text(1).await,
            "the words of the unknown speaker are edited" => text(3).await,
            "the text is edited before it is certified" | "the text is edited before everything is destroyed" => text(1).await,
            "a word in dispute is settled before it is certified" => drop(self.change(0, json!({"accept_at": [2]})).await.ok()),
            "the labels come from a new pass" => {
                self.a.operator.post(&self.path("/reprocess"), json!({})).await.ok();
                self.read().await;
            }
            "the warning is one of an earlier pass" => {
                self.a.operator.post(&self.path("/reprocess"), json!({})).await.ok();
                self.read().await;
            }
            "the statement is saved" | "the statement is saved before the speaker is confirmed" => self.save("In April.", 2).await,
            "the statement is saved before it is submitted" => {
                self.save("In April.", self.statement().await["version"].as_i64().unwrap()).await;
                self.confirm().await;
            }
            "the statement is sent back and written anew before the read-back" => self.anew(2).await,
            "the statement is sent back and written anew before it is signed" => self.anew(3).await,
            "the statement is sent back and written anew before it is locked" | "the statement is written anew before it is sent back" => {
                self.anew(4).await
            }
            "another signature comes before it is locked" | "it is signed before it is sent back" => self.sign("witness").await,
            "somebody is let in before everything is destroyed" => {
                self.a.admin.put(&self.path("/acl"), json!({"user_ids": [self.a.viewer.id]})).await.ok();
            }
            "it is restricted before everything is destroyed" => {
                self.a.admin.patch(&self.path(""), json!({"restricted": true})).await.ok();
            }
            w if w.contains("warning is answered") => self.acknowledge().await,
            "it is certified anew before the certification is taken back" => {
                self.a.admin.post(&self.path("/reopen"), json!({"reason": "for a look"})).await.ok();
                self.a.admin.certify(&self.item).await.ok();
            }
            w if w.starts_with("the speaker") || w.starts_with("a speaker") => self.name("Ali").await,
            other => panic!("nobody knows how to do: {other}"),
        }
    }
}

#[tokio::test]
async fn an_answer_to_something_that_has_changed_is_not_saved() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let new = json!({"department_id": a.department, "name": "Ours", "language": "en", "style": "qa",
        "header_fields": [{"key": "name", "label": "Name", "required": true}], "opening": "I say:", "closing": "That is all."});
    let template = a.admin.post("/templates", new).await.ok()["id"].as_str().unwrap().to_owned();
    let log = format!("SELECT count(*) FROM audit_log WHERE chain = '{}'", a.department);
    let mut wrong = vec![];
    for row in table().0 {
        let c = Case::new(&site, &root, &a, &template, true).await;
        c.before(&row).await;
        let method = row.route.split(' ').next().unwrap();
        let (who, path, body) = c.ask(&row.route).await;
        let mut said = |what: String, reply: &Reply, wanted: (u16, &str)| {
            let v = if reply.status == 204 { Value::Null } else { reply.json() };
            let found = (reply.status, v["error"]["code"].as_str().unwrap_or("").to_owned());
            if found != (wanted.0, wanted.1.to_owned()) {
                wrong.push(format!("{}, {what}: {found:?} instead of {wanted:?}: {}", row.what, v["error"]));
            }
        };
        for field in &row.fields {
            let mut less = body.clone();
            let place = if less.is_array() { &mut less[0] } else { &mut less };
            assert!(place.as_object_mut().unwrap().remove(*field).is_some(), "{}: {field}", row.what);
            said(format!("without {field}"), &who.as_it_is(method, &path, less).await, (400, "invalid_request"));
        }
        c.meanwhile(row.what).await;
        let before = site.count(&log).await;
        let status = if row.answer == "not_found" { 404 } else { 409 };
        said("sent as it was".into(), &who.as_it_is(method, &path, body).await, (status, row.answer));
        let saved = site.count(&log).await - before;
        if row.answer != "already_acknowledged" && saved == 0 {
            let (who, path, mut body) = c.ask(&row.route).await;
            if row.route.ends_with("/dispose") {
                body["step_up"] = site.step_up(who).await;
            }
            said("after another look".into(), &who.as_it_is(method, &path, body).await, (200, ""));
        }
        if saved != 0 {
            wrong.push(format!("{}: something was saved", row.what));
        }
        site.sql("UPDATE jobs SET status = 'cancelled' WHERE status = 'queued'").await;
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
