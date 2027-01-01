//! Every record of an item carries a mark in the audit log, and everything that a paper says is held against these marks: by
//! the server, and by both checkers inside a pack. Whoever writes in the database is found out. See CONTRACT, "The records
//! and the log".

use crate::common::*;
use crate::packs::{ask, deliver, locked_statement};
use crate::records::{NOT_ALL, RECORD_FAILED, Said, members, page, python, without_findings};
use serde_json::{Value, json};
use std::collections::HashMap;

const CONFIRMED: &str = "Complete, unchanged and signed by this Echoes";

/// A recording with a model call, a correction, named speakers, a certificate that was taken back, one that holds, a
/// statement that is locked and one that is not.
pub struct Case {
    pub site: Site,
    pub a: Office,
    pub item: String,
    pub locked: String,
    pub draft: String,
}
impl Case {
    pub async fn new() -> Self {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
        let segments = a.operator.get(&format!("/items/{item}/segments")).await.ok()["items"].clone();
        let segment = format!("/segments/{}", segments[1]["id"].as_str().unwrap());
        a.operator.patch(&segment, json!({"text": "pada bulan April lalu", "expected_revision": 1})).await.ok();
        let names = json!([{"label": "Speaker 1", "name": "Puan Lim", "role": "officer"}]);
        a.operator.put(&format!("/items/{item}/speakers"), names).await.ok();
        a.admin.certify(&item).await.ok();
        a.admin.post(&format!("/items/{item}/reopen"), json!({"reason": "a name is wrong"})).await.ok();
        a.admin.certify(&item).await.ok();
        let locked = locked_statement(&site, &root, &a, &item).await;
        let template = a.operator.get("/templates").await.ok()["items"][0]["id"].clone();
        let made = a.operator.post(&format!("/items/{item}/statements"), json!({"template_id": template, "language": "en"})).await.ok();
        let draft = made["id"].as_str().unwrap().to_owned();
        Self { site, a, item, locked, draft }
    }
    async fn pack(&self) -> (Vec<u8>, Value) {
        let job = ask(&self.a.admin, &self.item).await;
        let work = self.site.claim(&["export"]).await;
        assert_eq!(deliver(&work.unwrap()).await.0, 204);
        let v = self.a.admin.get(&format!("/jobs/{job}")).await.ok();
        assert_eq!(v["status"], "done", "a contradiction must not stop the evidence: {v}");
        (self.a.admin.get(&format!("/exports/{job}/file")).await.file(), v["record_check"].clone())
    }
    /// What a new pack says. The server and both checkers have to find the same.
    async fn said(&self) -> Said {
        let (pack, check) = self.pack().await;
        let zip = self.site.dir.path().join("marks.zip");
        std::fs::write(&zip, &pack).unwrap();
        let (a, b) = (python(&self.site, &zip), page(&self.site, &zip));
        assert_eq!(a, b);
        // Some things only the server can see, as whether the columns of a locked statement still say what its document says. Both quote it.
        let quoted = "When this pack was made, Echoes itself found: ";
        let mut found: Vec<String> = a.problems.iter().map(|p| p.strip_prefix(quoted).unwrap_or(p).to_owned()).collect();
        found.sort();
        let mut server: Vec<String> = check["problems"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_owned()).collect();
        server.sort();
        assert_eq!(found, server);
        let mut kinds: Vec<String> = serde_json::from_value(check["not_checked"].clone()).unwrap();
        kinds.sort();
        assert_eq!(a.kinds(), kinds);
        // They find it by themselves, not because the pack tells them: without the findings of the server it is the same.
        std::fs::write(&zip, without_findings(&self.site, &pack)).unwrap();
        let (alone, b) = (python(&self.site, &zip), page(&self.site, &zip));
        assert_eq!(alone, b);
        assert_eq!((&alone.verdict, alone.kinds()), (&a.verdict, a.kinds()));
        // Only the server sees the columns behind a locked statement. That it differs from its mark is seen by all.
        let missed: Vec<&String> = server.iter().filter(|p| !alone.problems.contains(p)).collect();
        assert!(missed.iter().all(|p| p.starts_with("The locked statement ") && p.ends_with(" was changed.")), "{missed:?}");
        assert!(alone.problems.iter().all(|p| server.contains(p)), "{alone:?}");
        a
    }
    /// Runs the SQL of somebody who owns the database, and puts the tables back afterwards.
    pub async fn while_changed<T>(&self, tables: &[&str], sql: &str, work: impl AsyncFnOnce() -> T) -> T {
        let each = |f: &dyn Fn(&str) -> String| tables.iter().map(|t| f(t)).collect::<String>();
        let mut columns = HashMap::new();
        for t in tables {
            columns.insert(*t, self.site.columns(t).await);
        }
        self.site.sql(&each(&|t| format!("CREATE TABLE kept_{t} AS SELECT {} FROM {t};", columns[t]))).await;
        self.site.tamper(sql).await;
        let out = work().await;
        let back = each(&|t| format!("DELETE FROM {t}; INSERT INTO {t} ({}) OVERRIDING SYSTEM VALUE SELECT * FROM kept_{t};", columns[t]));
        self.site.tamper(&back).await;
        self.site.sql(&each(&|t| format!("DROP TABLE kept_{t};"))).await;
        out
    }
}

#[tokio::test]
async fn whatever_is_changed_in_the_database_is_found() {
    let c = Case::new().await;
    let said = c.said().await;
    assert_eq!((said.verdict.as_str(), said.problems.len()), (CONFIRMED, 0), "{said:?}");
    let (item, locked, draft) = (&c.item, &c.locked, &c.draft);
    let pass = "Pass 1 of the transcript with its revisions is not what".to_owned();
    let the_item = "The record of the item is not what".to_owned();
    let of_lock = format!("The statement {locked} is not what");
    let old = c.site.text("SELECT id::text FROM certifications WHERE reopened_at IS NOT NULL").await;
    let now = c.site.text("SELECT id::text FROM certifications WHERE reopened_at IS NULL").await;
    let call = c.site.text("SELECT id::text FROM model_calls WHERE item_id IS NOT NULL LIMIT 1").await;
    let nobody = "00000000-0000-4000-8000-000000000000";
    let viewer = "(SELECT id FROM users WHERE email = 'viewer-alpha@echoes.test')";
    let copy = |table: &str, id: &str| {
        format!(
            "CREATE TEMP TABLE one AS SELECT * FROM {table} WHERE id = '{id}'; UPDATE one SET id = '{nobody}'; INSERT INTO {table} SELECT * FROM one; DROP TABLE one; UPDATE {table} SET id = id WHERE id = '{nobody}'"
        )
    };
    // The table, what is done to it, and what has to be said.
    let cases: Vec<(&str, String, String)> = vec![
        ("items", format!("UPDATE items SET last_edited_by = {viewer} WHERE id = '{item}'"), the_item.clone()),
        ("items", format!("UPDATE items SET certified_by = {viewer} WHERE id = '{item}'"), the_item.clone()),
        ("items", format!("UPDATE items SET duration_ms = 1 WHERE id = '{item}'"), the_item.clone()),
        ("items", format!("UPDATE items SET created_at = created_at - interval '1 year' WHERE id = '{item}'"), the_item.clone()),
        ("items", format!("UPDATE items SET retention_until = now() - interval '1 day' WHERE id = '{item}'"), the_item.clone()),
        (
            "items",
            format!("UPDATE items SET sha256 = repeat('0', 64) WHERE id = '{item}'"),
            "The original file is not the one that the audit log names.".into(),
        ),
        (
            "items",
            format!("UPDATE items SET size = 5 WHERE id = '{item}'"),
            "The original file is not the one that the record of the item names.".into(),
        ),
        ("certifications", format!("DELETE FROM certifications WHERE id = '{old}'"), format!("The certificate {old} is missing.")),
        (
            "certifications",
            format!("UPDATE certifications SET self_certified = NOT self_certified WHERE id = '{now}'"),
            format!("The certificate {now} is not what"),
        ),
        (
            "certifications",
            format!("UPDATE certifications SET certified_by = {viewer} WHERE id = '{now}'"),
            format!("The certificate {now} is not what"),
        ),
        (
            "certifications",
            format!("UPDATE certifications SET certified_at = certified_at - interval '1 day' WHERE id = '{now}'"),
            format!("The certificate {now} is not what"),
        ),
        (
            "certifications",
            format!("UPDATE certifications SET reopen_reason = 'nothing' WHERE id = '{old}'"),
            format!("The certificate {old} is not what"),
        ),
        ("certifications", copy("certifications", &old), format!("The certificate {nobody} is not in the audit log.")),
        (
            "segment_revisions",
            "DELETE FROM segment_revisions WHERE revision = 1 AND segment_id IN (SELECT id FROM segments WHERE revision > 1)".into(),
            pass.clone(),
        ),
        ("segment_revisions", format!("UPDATE segment_revisions SET author_id = {viewer} WHERE revision = 2"), pass.clone()),
        ("segment_revisions", "UPDATE segment_revisions SET source = 'machine' WHERE revision = 2".into(), pass.clone()),
        (
            "segment_revisions",
            "UPDATE segment_revisions SET created_at = created_at - interval '1 day' WHERE revision = 2".into(),
            pass.clone(),
        ),
        ("segment_revisions", "UPDATE segment_revisions SET model_call_id = NULL WHERE revision = 1".into(), pass.clone()),
        ("segments", "UPDATE segments SET speaker = 'Speaker 2' WHERE idx = 0".into(), pass.clone()),
        ("segments", "UPDATE segments SET start_ms = start_ms + 1000 WHERE idx = 1".into(), pass.clone()),
        ("segments", "UPDATE segments SET revision = 1 WHERE revision > 1".into(), pass.clone()),
        ("segments", "DELETE FROM segments WHERE idx = 1".into(), pass.clone()),
        (
            "speakers",
            "UPDATE speakers SET role = 'witness' WHERE label = 'Speaker 1'".into(),
            "The record of the speakers is not what".into(),
        ),
        ("speaker_changes", "DELETE FROM speaker_changes".into(), "The record of the speakers is not what".into()),
        ("statements", format!("DELETE FROM statements WHERE id = '{draft}'"), format!("The statement {draft} is missing.")),
        (
            "statements",
            format!("UPDATE statements SET created_by = {viewer} WHERE id = '{draft}'"),
            format!("The statement {draft} is not what"),
        ),
        ("statements", format!("UPDATE statements SET language = 'ta' WHERE id = '{locked}'"), of_lock.clone()),
        ("statements", format!("UPDATE statements SET locked_by = {viewer} WHERE id = '{locked}'"), of_lock.clone()),
        ("statements", format!("UPDATE statements SET supplementary_to = '{draft}' WHERE id = '{locked}'"), of_lock.clone()),
        (
            "statement_versions",
            format!("UPDATE statement_versions SET author_id = {viewer} WHERE statement_id = '{locked}' AND version = 1"),
            of_lock.clone(),
        ),
        ("statement_versions", format!("DELETE FROM statement_versions WHERE statement_id = '{locked}' AND version = 1"), of_lock.clone()),
        (
            "signatures",
            "UPDATE signatures SET created_at = created_at - interval '1 day' WHERE signer_role = 'witness'".into(),
            of_lock.clone(),
        ),
        ("signatures", "DELETE FROM signatures WHERE signer_role = 'witness'".into(), of_lock.clone()),
        ("readbacks", "DELETE FROM readbacks".into(), of_lock.clone()),
        (
            "model_calls",
            format!("UPDATE model_calls SET model = 'another' WHERE id = '{call}'"),
            format!("The model call {call} is not what"),
        ),
        (
            "model_calls",
            format!("UPDATE model_calls SET created_at = created_at - interval '1 day' WHERE id = '{call}'"),
            format!("The model call {call} is not what"),
        ),
        ("model_calls", format!("DELETE FROM model_calls WHERE id = '{call}'"), format!("The model call {call} is missing.")),
        ("model_calls", copy("model_calls", &call), format!("The model call {nobody} is not in the audit log.")),
        (
            "model_call_outcomes",
            format!("UPDATE model_call_outcomes SET attempts = 9 WHERE call_id = '{call}'"),
            format!("The model call {call} is not what"),
        ),
    ];
    for (table, sql, sentence) in cases {
        let said = c.while_changed(&[table], &sql, async || c.said().await).await;
        assert_eq!(said.verdict, RECORD_FAILED, "{sql}: {said:?}");
        assert!(said.problems.iter().any(|p| p.starts_with(&sentence)), "{sql}: {said:?}");
    }
    let said = c.said().await;
    assert_eq!((said.verdict.as_str(), said.problems.len()), (CONFIRMED, 0), "everything is as it was: {said:?}");
}

/// The next change through Echoes does not cover up what was done before it.
#[tokio::test]
async fn a_change_between_two_entries_is_found_later() {
    let c = Case::new().await;
    c.a.admin.post(&format!("/items/{}/reopen", c.item), json!({"reason": "one more look"})).await.ok();
    c.site.tamper("UPDATE segment_revisions SET created_at = created_at - interval '1 day' WHERE revision = 2").await;
    let segments = c.a.operator.get(&format!("/items/{}/segments", c.item)).await.ok()["items"].clone();
    let segment = format!("/segments/{}", segments[0]["id"].as_str().unwrap());
    c.a.operator.patch(&segment, json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    let said = c.said().await;
    let sentence = "Pass 1 of the transcript with its revisions was changed between two entries of the audit log.";
    assert_eq!((said.verdict.as_str(), said.problems), (RECORD_FAILED, vec![sentence.to_owned()]));
}

/// Papers that stand alone are not made, and nobody certifies, signs, locks or destroys on the word of such a database.
#[tokio::test]
async fn nothing_is_built_on_records_that_contradict_the_log() {
    let c = Case::new().await;
    let (admin, item) = (&c.a.admin, &c.item);
    let made = c.a.operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = c.site.claim(&["translate"]).await.unwrap();
    let ids: Vec<Value> = work.context["segments"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
    let lines: Vec<Value> = ids.iter().map(|id| json!({"segment_id": id, "text": "in March"})).collect();
    assert_eq!(work.result(json!({"segments": lines})).await.0, 204);
    let export = async |body: Value| {
        let job = admin.post(&format!("/items/{item}/exports"), body).await.ok()["id"].as_str().unwrap().to_owned();
        let work = c.site.claim(&["export"]).await;
        (work, admin.get(&format!("/jobs/{job}")).await.ok())
    };
    let translation = json!({"format": "docx", "rendition_id": made["id"], "allow_stale": true});
    let (work, _) = export(translation.clone()).await;
    assert_eq!(work.expect("it is made").result(json!({})).await.0, 400);
    c.site.sql("UPDATE jobs SET status = 'cancelled' WHERE status = 'running'").await;

    let refused = |(work, v): (Option<Work>, Value), part: &str| {
        assert!(work.is_none(), "{}", v);
        assert_eq!((v["status"].as_str(), v["error"]["code"].as_str()), (Some("failed"), Some("record_differs")), "{v}");
        assert!(v["error"]["message"].as_str().unwrap().contains(part), "{v}");
    };
    // Only what the paper shows counts for a rendition.
    let line = "UPDATE rendition_segments SET source_revision = 9";
    let (alone, other) =
        c.while_changed(&["rendition_segments"], line, async || (export(translation).await, export(json!({"format": "txt"})).await)).await;
    refused(alone, "The rendition ");
    assert!(other.0.is_some(), "{}", other.1);
    c.site.sql("UPDATE jobs SET status = 'cancelled' WHERE status = 'running'").await;

    admin.patch(&format!("/items/{item}"), json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
    let sql = format!("UPDATE model_calls SET model = 'another' WHERE item_id = '{item}'");
    c.while_changed(&["model_calls"], &sql, async || {
        for body in [json!({"format": "section90a_pdf"}), json!({"format": "txt"}), json!({"format": "pdf", "statement_id": c.locked})] {
            refused(export(body).await, "The model call ");
        }
        admin.post(&format!("/items/{item}/reopen"), json!({"reason": "one more look"})).await.ok();
        admin.certify(item).await.refused(409, "record_differs");
        let step = c.site.step_up(admin).await;
        let body = json!({"reason": "keeping time is over", "step_up": step});
        admin.post(&format!("/items/{item}/dispose"), body).await.refused(409, "record_differs");
    })
    .await;
    assert_eq!(c.site.count("SELECT count(*) FROM alerts WHERE kind = 'record_differs' AND resolved_at IS NULL").await, 1);
}

#[tokio::test]
async fn a_statement_is_not_signed_or_locked_on_changed_records() {
    let site = Site::new().await;
    let root = site.setup().await;
    let r = crate::handover::room(&site, &root).await;
    let sql = "UPDATE segment_revisions SET created_at = created_at - interval '1 day'";
    let c = Case { site, item: r.item.clone(), locked: String::new(), draft: String::new(), a: r.a };
    let path = format!("/statements/{}", r.statement);
    let officer_signs = crate::handover::signature("officer", 2);
    let sign = async || c.a.operator.post(&format!("{path}/sign"), officer_signs.clone()).await;
    c.while_changed(&["segment_revisions"], sql, async || sign().await.refused(409, "record_differs")).await;
    sign().await.ok();
}

/// An item from before there were marks: what the log cannot tell is said, never confirmed and never called wrong.
#[tokio::test]
async fn an_item_from_an_earlier_version_is_not_checked_and_says_so() {
    let c = Case::new().await;
    let own = format!("chain = '{}'", c.a.department);
    c.site.tamper(&format!("UPDATE audit_log SET detail = (detail::jsonb - 'records')::text WHERE {own}")).await;
    crate::chain::write_again(&c.site, &own, |_| {}).await;
    let (_, check) = c.pack().await;
    assert_eq!(check["problems"], json!([]));
    let kinds = [
        "certificates",
        "flags and word times of the transcript",
        "model calls",
        "passes of the transcript",
        "record of the item",
        "record of the speakers",
        "statements",
    ];
    let mut told: Vec<&str> = check["not_checked"].as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect();
    told.sort();
    assert_eq!(told, kinds);
    // So nobody gets it confirmed without a word about them.
    let said = c.said().await;
    assert_eq!((said.verdict.as_str(), said.problems.len()), (NOT_ALL, 0), "{said:?}");
    assert!(kinds.iter().all(|k| said.not_checked[0].contains(k)), "{said:?}");
    // From its next change on a record is in the log.
    c.a.admin.post(&format!("/items/{}/reopen", c.item), json!({"reason": "one more look"})).await.ok();
    let (_, check) = c.pack().await;
    assert_eq!(check["problems"], json!([]));
    assert!(!check["not_checked"].to_string().contains("record of the item"), "{check}");
    c.site.tamper("UPDATE items SET duration_ms = 1").await;
    let (_, check) = c.pack().await;
    assert!(check["problems"][0].as_str().unwrap().starts_with("The record of the item is not what"), "{check}");
}

/// The sheet for section 90A names where the calls that it counts went, not what is set today, and says where that is not known.
#[tokio::test]
async fn the_hosts_on_the_sheet_are_those_of_the_calls() {
    let c = Case::new().await;
    let own = format!("chain = '{}'", c.a.department);
    // Of an earlier version, so that no mark is in the way.
    c.site.tamper(&format!("UPDATE audit_log SET detail = (detail::jsonb - 'records')::text WHERE {own}")).await;
    crate::chain::write_again(&c.site, &own, |_| {}).await;
    let hosts = async || {
        let mut found = vec![];
        for format in ["section90a_pdf", "evidence_pack"] {
            c.a.admin.post(&format!("/items/{}/exports", c.item), json!({"format": format})).await.ok();
            let work = c.site.claim(&["export"]).await.unwrap();
            found.push(work.context["evidence"]["hosts"].clone());
            c.site.sql("UPDATE jobs SET status = 'cancelled' WHERE status IN ('queued', 'running')").await;
        }
        assert_eq!(found[0], found[1]);
        found.remove(0)
    };
    let now = c.site.state.cfg.provider_host();
    c.site.tamper("UPDATE model_calls SET host = 'first.example.test'").await;
    assert_ne!(now, "first.example.test");
    assert_eq!(hosts().await, json!(["first.example.test"]));
    c.site.tamper("UPDATE model_calls SET host = ''").await;
    assert_eq!(hosts().await, json!([null]));
}

/// An item from when there were marks, but none yet for what stands beside the text.
#[tokio::test]
async fn a_kind_of_mark_that_came_later_is_not_missed_in_older_items() {
    let c = Case::new().await;
    let own = format!("chain = '{}'", c.a.department);
    let older = "jsonb_set(detail::jsonb #- '{records,also}', '{records,marks}', (detail::jsonb #> '{records,marks}') - 'signs:1')::text";
    c.site.tamper(&format!("UPDATE audit_log SET detail = {older} WHERE {own} AND detail::jsonb ? 'records'")).await;
    crate::chain::write_again(&c.site, &own, |_| {}).await;
    let said = c.said().await;
    assert_eq!(
        (said.verdict.as_str(), said.problems.len(), said.kinds()),
        (NOT_ALL, 0, vec!["flags and word times of the transcript".to_owned()])
    );
    // The next change names what was there before, which the log did not know. That is no contradiction.
    c.a.admin.post(&format!("/items/{}/reopen", c.item), json!({"reason": "one more look"})).await.ok();
    let segments = c.a.operator.get(&format!("/items/{}/segments", c.item)).await.ok()["items"].clone();
    let segment = format!("/segments/{}", segments[0]["id"].as_str().unwrap());
    c.a.operator.patch(&segment, json!({"text": "bila anda bayar inbois", "expected_revision": 1})).await.ok();
    let said = c.said().await;
    assert_eq!((said.verdict.as_str(), said.problems.len()), (CONFIRMED, 0), "{said:?}");
    let said = c.while_changed(&["segments"], "UPDATE segments SET flags = '{overlap}'", async || c.said().await).await;
    let sentence =
        "The list of flags and word times of pass 1 of the transcript is not what the audit log says it was after its last change.";
    assert_eq!((said.verdict.as_str(), said.problems), (RECORD_FAILED, vec![sentence.to_owned()]));
}

#[tokio::test]
async fn a_disposal_is_held_against_its_signature_and_the_log() {
    let c = Case::new().await;
    let path = format!("/items/{}", c.item);
    let other = c.site.recording(&c.a.operator, &c.a.workspace, "Two", "internal").await;
    c.a.admin.patch(&path, json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
    let step = c.site.step_up(&c.a.admin).await;
    let v = c.a.admin.post(&format!("{path}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
    assert_eq!((&v["disposal"]["valid"], &v["disposal"]["problems"]), (&json!(true), &json!([])));
    let period = json!({"department_id": c.a.department, "format": "json", "from": "2026-12-01", "to": "2027-12-31"});
    let report = async |kind: &str| {
        c.a.admin.post(&format!("/reports/{kind}/run"), period.clone()).await.ok();
        let id = c.a.admin.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
        c.a.admin.get(&format!("/reports/runs/{id}/file")).await.json().to_string()
    };
    let named = |text: &str| text.contains("CONTRADICTIONS WITH THE AUDIT LOG");
    assert!(!named(&report("retention_and_disposal").await));
    let changed = [
        ("disposals", "UPDATE disposals SET certificate = replace(certificate, 'keeping time is over', 'the file was damaged')".to_owned()),
        ("disposals", "UPDATE disposals SET signature = repeat('A', 86) || '=='".to_owned()),
        ("disposals", "DELETE FROM disposals".to_owned()),
        ("items", format!("UPDATE items SET sha256 = repeat('0', 64) WHERE id = '{}'", c.item)),
    ];
    for (table, sql) in changed {
        let (v, job, text) = c
            .while_changed(&[table], &sql, async || {
                let v = c.a.admin.get(&path).await.ok();
                let job = c.a.admin.post(&format!("{path}/exports"), json!({"format": "disposal_certificate"})).await;
                let made = match job.status {
                    200 => c.site.claim(&["export"]).await.is_some(),
                    _ => false,
                };
                (v, made, report("retention_and_disposal").await)
            })
            .await;
        assert_eq!(v["disposal"]["valid"], false, "{sql}: {v}");
        assert!(!job, "{sql}: no certificate is printed");
        assert!(named(&text) || sql.contains("signature"), "{sql}: {text}");
    }
    // Certificates and locks, which another report lists.
    c.a.admin.certify(&other).await.ok();
    assert!(!named(&report("evidence_status").await));
    for (table, sql) in [
        ("items", format!("UPDATE items SET certified_by = created_by WHERE id = '{other}'")),
        ("items", format!("UPDATE items SET certified_at = NULL, certified_by = NULL, status = 'needs_review' WHERE id = '{other}'")),
        ("items", format!("UPDATE items SET certified_at = now(), certified_by = created_by WHERE id = '{other}'")),
        ("statements", format!("UPDATE statements SET sha256 = repeat('0', 64) WHERE id = '{}'", c.locked)),
        ("statements", format!("DELETE FROM statements WHERE id = '{}'", c.locked)),
    ] {
        let text = c.while_changed(&[table], &sql, async || report("evidence_status").await).await;
        assert!(named(&text), "{sql}: {text}");
    }
}

/// The number is of all, however many the list can hold, and the list says that it was cut.
#[tokio::test]
async fn a_long_list_of_contradictions_does_not_shorten_their_number() {
    let c = Case::new().await;
    let (item, admin) = (&c.item, &c.a.admin);
    let forged = format!(
        "INSERT INTO audit_log (chain, seq, department_id, actor, action, object_type, object_id, detail, at_ms, body_hash, prev_hash, entry_hash)
         SELECT chain, seq + n, department_id, actor, 'item.certified', 'item', gen_random_uuid()::text, '{{}}', at_ms, '', '', ''
         FROM (SELECT * FROM audit_log WHERE chain = '{}' ORDER BY seq DESC LIMIT 1) l, generate_series(1, 5001) n",
        c.a.department
    );
    c.site.tamper(&forged).await;
    c.site.tamper(&format!("UPDATE items SET certified_by = created_by WHERE id = '{item}'")).await;
    let run = async |who: &Person, department: &Value| {
        let ask = json!({"department_id": department, "format": "json", "from": "2026-12-01", "to": "2027-12-31"});
        who.post("/reports/evidence_status/run", ask).await.ok();
        let id = who.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
        who.get(&format!("/reports/runs/{id}/file")).await.json()
    };
    let number = |v: &Value| {
        let all = v["summary"].as_array().unwrap();
        all.iter().find(|f| f["label"] == "Contradictions with the audit log").unwrap()["value"].as_i64()
    };
    let v = run(admin, &json!(c.a.department)).await;
    // One certificate by somebody else is one that the log does not name, and one that it names otherwise.
    assert_eq!(number(&v), Some(5003), "{}", v["summary"]);
    let list = v["sections"].as_array().unwrap().iter().find(|s| s["title"] == "CONTRADICTIONS WITH THE AUDIT LOG").unwrap();
    assert_eq!(list["rows"].as_array().unwrap().len(), 5001);
    assert!(list["note"].as_str().unwrap().starts_with("NOT ALL ARE LISTED: at most 5000"), "{}", list["note"]);
}

/// The marks say nothing about the content to those who read the log.
#[tokio::test]
async fn a_mark_is_not_a_hash_that_can_be_guessed() {
    let c = Case::new().await;
    let (pack, _) = c.pack().await;
    let files = members(&pack);
    let item: Value = serde_json::from_slice(&files.iter().find(|f| f.0 == "item.json").unwrap().1).unwrap();
    let key = item["record_key"].as_str().unwrap();
    assert_eq!(key.len(), 64);
    let (log, other) = (c.a.admin.get(&format!("/audit?department_id={}", c.a.department)).await.ok().to_string(), "echoes-record-v1");
    assert!(log.contains(other) && !log.contains(key));
}
