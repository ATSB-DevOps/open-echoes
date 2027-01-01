//! A pack says whether the audit logs behind it passed their check, and nobody gets a pack confirmed whose logs did not.
//! See CONTRACT section 33.

use crate::common::*;
use crate::packs::{ask, deliver};
use crate::records::{LOG_FAILED, NOT_ALL, Said, members, page, python, zipped};
use echoes_api::background;
use serde_json::{Value, json};

const CONFIRMED: &str = "Complete, unchanged and signed by this Echoes";
const PLATFORM: &str = "chain = '00000000-0000-0000-0000-000000000000'";

struct Case {
    site: Site,
    a: Office,
    item: String,
}
impl Case {
    /// An item, and both chains signed a few times.
    async fn new() -> Self {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        for name in ["x", "y"] {
            a.admin.post("/workspaces", json!({"department_id": a.department, "name": name, "kind": "case"})).await.ok();
            background::seal_chains(&site.state).await.unwrap();
        }
        let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
        background::seal_chains(&site.state).await.unwrap();
        Self { site, a, item }
    }
    fn own(&self) -> String {
        format!("chain = '{}'", self.a.department)
    }
    async fn alarms(&self) -> i64 {
        self.site.count("SELECT count(*) FROM alerts WHERE kind = 'chain_broken'").await
    }
    /// Makes a pack and returns it with what it, the job and the log say about the check, which must be the same.
    async fn pack(&self) -> (Vec<u8>, Value) {
        let job = ask(&self.a.admin, &self.item).await;
        assert_eq!(deliver(&self.site.claim(&["export"]).await.unwrap()).await.0, 204);
        let v = self.a.admin.get(&format!("/jobs/{job}")).await.ok();
        assert_eq!(v["status"], "done", "a damaged log must not stop the evidence: {v}");
        let pack = self.a.admin.get(&format!("/exports/{job}/file")).await.file();
        let check = manifest(&pack)["audit_check"].clone();
        assert_eq!(v["audit_check"], check);
        let log = "SELECT detail::jsonb->>'audit_check' FROM audit_log WHERE action = 'export.created' ORDER BY seq DESC LIMIT 1";
        assert_eq!(serde_json::from_str::<Value>(&self.site.text(log).await).unwrap(), check);
        (pack, check)
    }
    /// What both checkers say, which must be the same.
    fn said(&self, pack: &[u8]) -> Said {
        let zip = self.site.dir.path().join("checked.zip");
        std::fs::write(&zip, pack).unwrap();
        let (a, b) = (python(&self.site, &zip), page(&self.site, &zip));
        assert_eq!(a, b);
        a
    }
    /// The exit code with what is entered as the fingerprint.
    fn exit(&self, pack: &[u8], entered: Option<&str>) -> Option<i32> {
        let zip = self.site.dir.path().join("checked.zip");
        std::fs::write(&zip, pack).unwrap();
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/verify.py");
        std::process::Command::new("python3").arg("-B").arg(script).arg(&zip).args(entered).output().unwrap().status.code()
    }
    /// The pack with another text in one file, listed and signed as if Echoes had written it.
    fn rewritten(&self, pack: &[u8], file: &str, change: impl Fn(String) -> String) -> Vec<u8> {
        let mut files = members(pack);
        let one = files.iter_mut().find(|f| f.0 == file).unwrap();
        let text = change(String::from_utf8(one.1.clone()).unwrap());
        one.1 = text.clone().into_bytes();
        if file == "manifest.json" {
            files.iter_mut().find(|f| f.0 == "manifest.sig").unwrap().1 = self.site.state.signing.sign(text.as_bytes()).into_bytes();
            return zipped(files);
        }
        self.with(&zipped(files), true, |m| {
            let entry = m["files"].as_array_mut().unwrap().iter_mut().find(|f| f["path"] == file).unwrap();
            (entry["size"], entry["sha256"]) = (text.len().into(), sha256(text.as_bytes()).into());
        })
    }
    /// The pack with another manifest, signed by this Echoes or left with the signature it had.
    fn with(&self, pack: &[u8], sign: bool, change: impl Fn(&mut Value)) -> Vec<u8> {
        let mut files = members(pack);
        let mut v = manifest(pack);
        change(&mut v);
        let text = serde_json::to_vec_pretty(&v).unwrap();
        for (name, data) in &mut files {
            match name.as_str() {
                "manifest.json" => *data = text.clone(),
                "manifest.sig" if sign => *data = self.site.state.signing.sign(&text).into_bytes(),
                _ => {}
            }
        }
        zipped(files)
    }
}
fn manifest(pack: &[u8]) -> Value {
    serde_json::from_slice(&members(pack).into_iter().find(|f| f.0 == "manifest.json").unwrap().1).unwrap()
}
fn sound() -> Value {
    json!({"valid": true, "problem": null, "broken_at": null})
}

#[tokio::test]
async fn sound_logs_leave_a_pack_confirmed() {
    let c = Case::new().await;
    let (pack, check) = c.pack().await;
    assert_eq!((&check["department"], &check["platform"]), (&sound(), &sound()));
    assert!(check["checked_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(check.as_object().unwrap().len(), 3, "nothing else about the logs goes out");
    let said = c.said(&pack);
    assert_eq!((said.verdict.as_str(), said.log.len(), said.silent), (CONFIRMED, 0, false), "{said:?}");
    assert_eq!(c.alarms().await, 0);
    // Other files have no such finding.
    let job = c.a.admin.post(&format!("/items/{}/exports", c.item), json!({"format": "txt"})).await.ok();
    assert!(job.get("audit_check").is_none() && job.get("record_check").is_none(), "null would be a check that cannot be read: {job}");
}

/// Somebody writes in the log, or in the records, while the worker draws the papers. Nothing is signed that says two things.
#[tokio::test]
async fn the_papers_in_a_pack_say_what_its_manifest_says() {
    let c = Case::new().await;
    let log = format!("UPDATE audit_log SET detail = '{}' WHERE seq = 2 AND {}", "{}", c.own());
    let again = "UPDATE jobs SET run_after = now() WHERE status = 'queued'";
    let job = ask(&c.a.admin, &c.item).await;
    let status = async || c.a.admin.get(&format!("/jobs/{job}")).await.ok()["status"].clone();
    let work = c.site.claim(&["export"]).await.unwrap();
    assert_eq!((&work.context["audit_check"]["department"], &work.context["audit_check"]["platform"]), (&sound(), &sound()));
    assert_eq!(work.context["record_check"]["problems"], json!([]));
    c.site.tamper(&log).await;
    assert_eq!(deliver(&work).await.0, 204);
    assert_eq!(status().await, "queued", "the sheet in it calls the log sound");
    c.site.sql(again).await;
    let work = c.site.claim(&["export"]).await.unwrap();
    let told = work.context["audit_check"].clone();
    assert_eq!((&told["department"]["problem"], &told["platform"]), (&json!("entry_changed"), &sound()));
    // Not in anything that the papers print, but the manifest names it.
    c.site.tamper("UPDATE segment_revisions SET source = 'human'").await;
    assert_eq!(deliver(&work).await.0, 204);
    assert_eq!(status().await, "queued", "the papers in it name no contradiction");
    c.site.sql(again).await;
    let work = c.site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["record_check"]["problems"].as_array().unwrap().len(), 1);
    assert_eq!(deliver(&work).await.0, 204);
    assert_eq!(status().await, "done");
    let m = manifest(&c.a.admin.get(&format!("/exports/{job}/file")).await.file());
    assert_eq!(
        (&m["audit_check"]["department"], &m["record_check"]["problems"]),
        (&told["department"], &work.context["record_check"]["problems"])
    );
}

#[tokio::test]
async fn a_checkpoint_that_went_missing_shows_in_the_next_pack() {
    let c = Case::new().await;
    let own = c.own();
    let newest = format!("DELETE FROM audit_checkpoints WHERE {own} AND seq = (SELECT max(seq) FROM audit_checkpoints WHERE {own})");
    c.site.tamper(&newest).await;
    c.site.tamper(&format!("UPDATE audit_marks SET checkpoints = checkpoints - 1 WHERE {own}")).await;
    let (pack, check) = c.pack().await;
    assert_eq!(check["department"], json!({"valid": false, "problem": "checkpoint_missing", "broken_at": null}));
    assert_eq!(check["platform"], sound());
    assert_eq!(c.alarms().await, 1);
    let said = c.said(&pack);
    assert_eq!((said.verdict.as_str(), said.problems.len(), said.log.len()), (LOG_FAILED, 0, 2), "{said:?}");
    assert!(said.log[0].starts_with("WARNING: The audit log of the department FAILED ITS CHECK at 20"), "{said:?}");
    assert!(said.log[0].contains("a signed checkpoint is missing."), "{said:?}");
    assert!(said.log[1].starts_with("AMARAN: Log audit jabatan GAGAL DALAM SEMAKAN pada 20"), "{said:?}");
    // Without a fingerprint it is not merely unconfirmed, and another signer stays another signer.
    assert_eq!((c.exit(&pack, None), c.exit(&pack, Some(&"0".repeat(64)))), (Some(1), Some(3)));
    // The next pack covers nothing up either.
    assert_eq!(c.pack().await.1["department"]["problem"], "checkpoint_missing");
}

#[tokio::test]
async fn a_damaged_log_of_the_platform_shows_too() {
    let c = Case::new().await;
    c.site.tamper(&format!("UPDATE audit_log SET actor = 'user:someone' WHERE {PLATFORM} AND seq = 2")).await;
    let (pack, check) = c.pack().await;
    assert_eq!(
        (&check["department"], &check["platform"]),
        (&sound(), &json!({"valid": false, "problem": "entry_changed", "broken_at": 2}))
    );
    let said = c.said(&pack);
    assert_eq!((said.verdict.as_str(), said.problems.len(), said.log.len()), (LOG_FAILED, 0, 2), "{said:?}");
    assert!(said.log[0].starts_with("WARNING: The audit log of the whole system FAILED ITS CHECK"), "{said:?}");
    assert!(said.log[0].contains("changed or removed (entry 2)."), "{said:?}");
    assert!(said.log[1].contains("seluruh sistem GAGAL") && said.log[1].contains("(catatan 2)."), "{said:?}");
    assert_eq!(c.alarms().await, 1);
}

/// A check that cannot be done is not one that was passed.
#[tokio::test]
async fn a_log_that_cannot_be_checked_does_not_pass() {
    let c = Case::new().await;
    c.site
        .sql(&format!(
            "CREATE FUNCTION broken() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.key = 'chain:{}' THEN RAISE EXCEPTION 'disk error'; END IF; RETURN NEW; END $$;
             CREATE TRIGGER broken BEFORE INSERT OR UPDATE ON settings FOR EACH ROW EXECUTE FUNCTION broken()",
            c.a.department
        ))
        .await;
    let (pack, check) = c.pack().await;
    assert_eq!((&check["department"]["problem"], &check["platform"]), (&json!("not_checked"), &sound()));
    let said = c.said(&pack);
    assert_eq!(said.verdict, LOG_FAILED);
    assert!(said.log[0].contains("it could not be checked."), "{said:?}");
}

/// The database goes away for a moment while the logs are checked. Nothing may leave that says a sound log is not.
#[tokio::test]
async fn a_database_that_is_away_for_a_moment_makes_no_bad_pack() {
    let c = Case::new().await;
    let away = "CREATE FUNCTION away() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
           IF NEW.key LIKE 'chain:%' THEN RAISE EXCEPTION 'the database system is shutting down' USING ERRCODE = '57P01'; END IF; RETURN NEW; END $$;
         CREATE TRIGGER away BEFORE INSERT OR UPDATE ON settings FOR EACH ROW EXECUTE FUNCTION away()";
    let back = "DROP TRIGGER away ON settings; DROP FUNCTION away()";
    // A pack, whose logs are checked when the worker delivers.
    let id = ask(&c.a.admin, &c.item).await;
    let work = c.site.claim(&["export"]).await.unwrap();
    c.site.sql(away).await;
    let (status, v) = deliver(&work).await;
    assert_eq!((status, v["error"]["code"].as_str()), (503, Some("unavailable")), "{v}");
    let job = c.a.admin.get(&format!("/jobs/{id}")).await.ok();
    assert_eq!((job["status"].as_str(), &job["audit_check"]), (Some("running"), &Value::Null), "{job}");
    assert_eq!(c.a.admin.get(&format!("/exports/{id}/file")).await.status, 404);
    assert_eq!(c.site.count("SELECT count(*) FROM blobs WHERE mime = 'application/zip'").await, 0);
    c.site.sql(back).await;
    // The same worker tries again.
    assert_eq!(deliver(&work).await.0, 204);
    let job = c.a.admin.get(&format!("/jobs/{id}")).await.ok();
    assert_eq!((&job["audit_check"]["department"], &job["audit_check"]["platform"]), (&sound(), &sound()));
    let said = c.said(&c.a.admin.get(&format!("/exports/{id}/file")).await.file());
    assert_eq!((said.verdict.as_str(), said.problems.len()), (CONFIRMED, 0), "{said:?}");
    // A paper, whose logs are checked when it is handed out: it waits for its next attempt.
    let paper = c.a.admin.post(&format!("/items/{}/exports", c.item), json!({"format": "section90a_pdf"})).await.ok();
    c.site.sql(away).await;
    assert!(c.site.claim(&["export"]).await.is_none());
    c.site.sql(back).await;
    let path = format!("/jobs/{}", paper["id"].as_str().unwrap());
    assert_eq!(c.a.admin.get(&path).await.ok()["status"], "queued");
    c.site.sql("UPDATE jobs SET run_after = now()").await;
    let work = c.site.claim(&["export"]).await.unwrap();
    assert_eq!(work.context["audit_check"]["department"], sound());
}

#[tokio::test]
async fn older_malformed_and_forged_findings() {
    let c = Case::new().await;
    let (pack, _) = c.pack().await;
    // A pack from before this was written down is not called wrong, but not confirmed without a word either.
    let old = c.with(&pack, true, |m| drop(m.as_object_mut().unwrap().remove("audit_check")));
    let said = c.said(&old);
    assert_eq!((said.verdict.as_str(), said.log.len(), said.silent), (NOT_ALL, 0, true), "{said:?}");
    assert!(said.not_checked[0].starts_with("NOT CHECKED: the audit logs themselves. "), "{said:?}");
    assert_eq!(c.exit(&old, None), Some(2));

    let unreadable = "What the pack says about the check of the audit logs cannot be read.";
    type Change = fn(&mut Value);
    let malformed: [(&str, Change); 24] = [
        ("nothing but valid", |v| v["platform"] = json!({"valid": true})),
        ("no problem", |v| drop(v["platform"].as_object_mut().unwrap().remove("problem"))),
        ("no place", |v| drop(v["department"].as_object_mut().unwrap().remove("broken_at"))),
        ("a failure without a place", |v| v["department"] = json!({"valid": false, "problem": "shortened"})),
        ("a word too many", |v| v["note"] = "all is well".into()),
        ("a word too many about a chain", |v| v["platform"]["entries"] = 5.into()),
        ("30 February", |v| v["checked_at"] = "2026-02-30T00:00:00Z".into()),
        ("29 February in the wrong year", |v| v["checked_at"] = "2026-02-29T00:00:00.5Z".into()),
        ("24 hours", |v| v["checked_at"] = "2026-02-28T24:00:00Z".into()),
        ("a second too many", |v| v["checked_at"] = "2026-02-28T23:59:60Z".into()),
        ("null", |v| *v = Value::Null),
        ("a list", |v| *v = json!([])),
        ("a word", |v| *v = json!("valid")),
        ("true", |v| *v = json!(true)),
        ("empty", |v| *v = json!({})),
        ("no time", |v| v["checked_at"] = Value::Null),
        ("no real time", |v| v["checked_at"] = "yesterday".into()),
        ("one chain", |v| drop(v.as_object_mut().unwrap().remove("platform"))),
        ("a chain that is null", |v| v["department"] = Value::Null),
        ("valid as a word", |v| v["department"]["valid"] = "true".into()),
        ("valid as a number", |v| v["platform"]["valid"] = 1.into()),
        ("valid with a problem", |v| v["platform"]["problem"] = "shortened".into()),
        ("a problem without a name", |v| v["department"]["valid"] = false.into()),
        ("a place that is none", |v| v["department"] = json!({"valid": false, "problem": "entry_changed", "broken_at": "3"})),
    ];
    for (what, change) in malformed {
        let said = c.said(&c.with(&pack, true, |m| change(&mut m["audit_check"])));
        assert_eq!((said.verdict.as_str(), said.problems), ("Changed or damaged", vec![unreadable.to_owned()]), "{what}");
    }
    let leap = c.with(&pack, true, |m| m["audit_check"]["checked_at"] = "2028-02-29T23:59:59.123456789Z".into());
    assert_eq!(c.said(&leap).verdict, CONFIRMED);
    // A finding with a name from a later version is a finding.
    let later =
        c.with(&pack, true, |m| m["audit_check"]["department"] = json!({"valid": false, "problem": "of_a_new_kind", "broken_at": null}));
    let said = c.said(&later);
    assert!(said.verdict == LOG_FAILED && said.log[0].contains("of_a_new_kind"), "{said:?}");

    // Whoever takes out what was found, or writes it nicer, cannot sign it.
    c.site.tamper(&format!("UPDATE audit_log SET actor = 'user:someone' WHERE {PLATFORM} AND seq = 2")).await;
    let (bad, _) = c.pack().await;
    let forged: [Change; 2] = [
        |m| drop(m.as_object_mut().unwrap().remove("audit_check")),
        |m| m["audit_check"]["platform"] = json!({"valid": true, "problem": null, "broken_at": null}),
    ];
    for change in forged {
        let said = c.said(&c.with(&bad, false, change));
        assert_eq!(
            (said.verdict.as_str(), said.problems),
            ("Changed or damaged", vec!["The signature of the manifest is wrong.".to_owned()])
        );
    }
}

/// One table for all who judge a pack: both checkers here, and the web app in web/tests/unit/pack.test.ts.
#[tokio::test]
async fn every_finding_has_the_verdict_of_the_table() {
    let c = Case::new().await;
    let (pack, _) = c.pack().await;
    let table: Value = serde_json::from_str(include_str!("../pack_checks.json")).unwrap();
    let print = c.site.state.signing.fingerprint();
    for case in table["cases"].as_array().unwrap() {
        let changed = c.with(&pack, true, |m| {
            for name in ["audit_check", "record_check"] {
                match &case[name] {
                    v if v == "absent" => drop(m.as_object_mut().unwrap().remove(name)),
                    v => m[name] = v.clone(),
                }
            }
        });
        let said = c.said(&changed);
        assert_eq!(said.verdict, table["verdicts"][case["verdict"].as_str().unwrap()], "{}: {said:?}", case["name"]);
        let exits = [c.exit(&changed, Some(&print)), c.exit(&changed, None), c.exit(&changed, Some(&"0".repeat(64)))];
        let other = if case["verdict"] == "changed" { 1 } else { 3 };
        assert_eq!(json!(exits), json!([case["exit"], case["exit_without"], other]), "{}", case["name"]);
        // Whatever was not checked is named under every verdict that does not say worse about the whole pack.
        let named = case["record_check"]["not_checked"].as_array().into_iter().flatten().filter_map(Value::as_str);
        if case["verdict"] != "changed" {
            assert!(named.into_iter().all(|k| said.not_checked[0].contains(k)), "{}: {said:?}", case["name"]);
        }
    }
}

/// JSON lets a name stand twice, and readers differ in which one they take.
#[tokio::test]
async fn a_name_that_stands_twice_is_not_read() {
    let c = Case::new().await;
    let (pack, _) = c.pack().await;
    let failed = r#"{"checked_at": "2026-12-26T00:00:00Z", "department": {"valid": false, "problem": "shortened", "broken_at": null}, "platform": {"valid": true, "problem": null, "broken_at": null}}"#;
    let first = |text: String, more: &str| text.replacen('{', &format!("{{{more},"), 1);
    // The bad one first and the good one last, where most readers look, and one more way to write the name.
    let of_the_manifest: Vec<(&str, Vec<u8>)> = vec![
        ("audit_check", c.rewritten(&pack, "manifest.json", |t| first(t, &format!(r#""audit_check": {failed}"#)))),
        ("audit_check", c.rewritten(&pack, "manifest.json", |t| first(t, &format!(r#""audit\u005fcheck" : {failed}"#)))),
        ("valid", c.rewritten(&pack, "manifest.json", |t| t.replacen(r#""valid": true"#, r#""valid": false, "valid": true"#, 1))),
    ];
    for (name, pack) in of_the_manifest {
        let said = c.said(&pack);
        let problem = format!("The file cannot be read (the name {name} stands twice in one object).");
        assert_eq!((said.verdict.as_str(), said.problems), ("Changed or damaged", vec![problem]));
        assert_eq!(c.exit(&pack, None), Some(1));
    }
    for (file, name) in [("item.json", "id"), ("statements.json", "about"), ("warnings.json", "warnings"), ("audit.json", "chain")] {
        let zip = c.site.dir.path().join("twice.zip");
        std::fs::write(&zip, c.rewritten(&pack, file, |t| first(t, &format!(r#""{name}": []"#)))).unwrap();
        // What follows from a file that cannot be read has other words in each checker.
        for said in [python(&c.site, &zip), page(&c.site, &zip)] {
            assert_eq!(said.verdict, "Changed or damaged", "{file}");
            assert!(said.problems.iter().any(|p| p.contains(&format!("(the name {name} stands twice in one object)"))), "{file}: {said:?}");
        }
    }
    // The same name in two objects, and a text that looks like one, are nothing special.
    let fine = c.rewritten(&pack, "manifest.json", |t| first(t, r#""x": "\"a\": 1, \\", "y": [{"a": "a"}, {"a": "a"}]"#));
    assert_eq!(c.said(&fine).verdict, CONFIRMED);
}
