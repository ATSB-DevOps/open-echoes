//! What somebody without access to the database can check, and what the running API cannot change. See CONTRACT section 23.

use crate::common::*;
use crate::packs::{ask, deliver, locked_statement};
use echoes_api::{background, measures, reports};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::Path;

const CHANGED: &str = "VERDICT: Changed or damaged";
const OTHER_KEY: &str =
    "VERDICT: Not signed by this Echoes. The contents match the signature, but the signature was made with another key.";
const UNCONFIRMED: &str = "VERDICT: Complete and unchanged since it was signed, but the signer is NOT confirmed";
const CONFIRMED: &str = "VERDICT: Complete, unchanged and signed by this Echoes";

/// Runs verify.py as a stranger would. What a person reads, and the exit code.
fn verify(site: &Site, pack: &[u8], print: Option<&str>) -> (String, i32) {
    let (zip, script) = (site.dir.path().join("case.zip"), concat!(env!("CARGO_MANIFEST_DIR"), "/assets/verify.py"));
    std::fs::write(&zip, pack).unwrap();
    script_on(script, &zip, print)
}
fn script_on(script: &str, zip: &Path, print: Option<&str>) -> (String, i32) {
    let out = std::process::Command::new("python3").arg(script).arg(zip).args(print).output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!said.contains("Traceback"), "{said}");
    (said, out.status.code().unwrap())
}
async fn pack_of(site: &Site, a: &Office, item: &str) -> Vec<u8> {
    let job = ask(&a.admin, item).await;
    assert_eq!(deliver(&site.claim(&["export"]).await.unwrap()).await.0, 204);
    a.admin.get(&format!("/exports/{job}/file")).await.file()
}
/// The same pack with some members changed. None leaves one out.
fn rebuilt(pack: &[u8], change: impl Fn(&str, Vec<u8>) -> Option<Vec<u8>>) -> Vec<u8> {
    let mut old = zip::ZipArchive::new(std::io::Cursor::new(pack)).unwrap();
    let mut new = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let how = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..old.len() {
        let mut member = old.by_index(i).unwrap();
        let (name, mut data) = (member.name().unwrap().into_owned(), vec![]);
        member.read_to_end(&mut data).unwrap();
        if let Some(data) = change(&name, data) {
            new.start_file(name, how).unwrap();
            new.write_all(&data).unwrap();
        }
    }
    new.finish().unwrap().into_inner()
}

#[tokio::test]
async fn the_verifier_says_who_signed_and_whether_the_text_was_certified() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let draft = pack_of(&site, &a, &item).await;
    let print = site.browser().get("/signing-key").await.ok()["fingerprint"].as_str().unwrap().to_owned();
    let (said, code) = verify(&site, &draft, None);
    assert!(
        said.starts_with(UNCONFIRMED) && said.contains("Governance page") && said.contains("with a key of their own") && code == 2,
        "{said}"
    );
    assert!(said.contains("NOT CERTIFIED") && said.contains("Statements: none"), "{said}");
    let (said, code) = verify(&site, &draft, Some(&print));
    assert!(said.starts_with(CONFIRMED) && code == 0, "{said}");
    // As people copy it.
    let spaced: String = print.to_uppercase().as_bytes().chunks(4).map(|c| format!("{} ", String::from_utf8_lossy(c))).collect();
    assert_eq!(verify(&site, &draft, Some(&spaced)).1, 0);
    let (said, code) = verify(&site, &draft, Some(&sha256(b"another key")));
    assert!(
        said.starts_with(OTHER_KEY) && said.contains("does not come from its Echoes") && said.contains("Do not rely on it") && code == 3,
        "{said}"
    );
    // Changed as well: that is the worse of the two.
    let changed = rebuilt(&draft, |n, d| Some(if n == "item.json" { b"{}".to_vec() } else { d }));
    let (said, code) = verify(&site, &changed, Some(&sha256(b"another key")));
    assert!(said.starts_with(CHANGED) && said.contains("also signed with another key") && code == 1, "{said}");
    let (said, code) = verify(&site, &draft, Some("abc"));
    assert!(said.starts_with(UNCONFIRMED) && said.contains("not a key fingerprint") && code == 2, "{said}");

    // Certified, with a word in dispute, a warning and a locked statement.
    a.admin.post(&format!("/items/{item}/reprocess"), json!({"options": {"diarize": true}})).await.ok();
    site.transcribed_with(&item, json!([{"code": "media_damaged"}])).await;
    let w = a.admin.get(&format!("/items/{item}")).await.ok()["warnings"][0]["id"].as_str().unwrap().to_owned();
    a.admin.post(&format!("/items/{item}/warnings/{w}/acknowledge"), json!({"note": "listened to it"})).await.ok();
    a.admin.certify(&item).await.ok();
    locked_statement(&site, &root, &a, &item).await;
    let v = a.admin.get(&format!("/items/{item}")).await.ok();
    assert_eq!(v["certification"]["open_marks"], 1, "{v}");
    assert!(v["certification"]["note"].as_str().unwrap().starts_with("The words in dispute"));
    let (said, code) = verify(&site, &pack_of(&site, &a, &item).await, Some(&print));
    assert!(code == 0 && said.contains("CERTIFIED by admin-alpha at 20") && !said.contains("NOT CERTIFIED"), "{said}");
    for part in ["left open: 1", "source: 1, acknowledged: 1", ": LOCKED, version 2"] {
        assert!(said.contains(part), "{part} is missing in\n{said}");
    }
    a.admin.post(&format!("/items/{item}/reopen"), json!({"reason": "a name is wrong"})).await.ok();
    let (said, _) = verify(&site, &pack_of(&site, &a, &item).await, Some(&print));
    assert!(said.contains("NOT CERTIFIED") && said.contains("was taken back by admin-alpha"), "{said}");
}

#[tokio::test]
async fn a_damaged_pack_gets_a_verdict_and_never_a_program_error() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let pack = pack_of(&site, &a, &item).await;
    let damaged = |bytes: &[u8], what: &str| {
        let (said, code) = verify(&site, bytes, None);
        assert!(said.starts_with(CHANGED) && code == 1, "{what}: {said}");
        said
    };
    for (what, bytes) in
        [("nothing", &b""[..]), ("text", b"not a pack"), ("half", &pack[..pack.len() / 2]), ("the end is gone", &pack[..pack.len() - 30])]
    {
        damaged(bytes, what);
    }
    let names = {
        let zip = zip::ZipArchive::new(std::io::Cursor::new(&pack)).unwrap();
        zip.file_names().map(|n| n.unwrap().into_owned()).collect::<Vec<_>>()
    };
    for name in &names {
        damaged(&rebuilt(&pack, |n, d| (n != name).then_some(d)), &format!("without {name}"));
        for other in [&b""[..], b"{}", b"[]", b"null", b"\xff\xfe\x00", b"{\"files\": 7}"] {
            damaged(&rebuilt(&pack, |n, d| Some(if n == name { other.to_vec() } else { d })), &format!("other {name}"));
        }
    }
    // Bytes that were changed inside the ZIP, where its own checksum already fails.
    let mut flipped = pack.clone();
    let at = pack.windows(4).position(|w| w == b"RIFF").unwrap();
    flipped[at] ^= 1;
    assert!(damaged(&flipped, "one byte").contains("amaged: original/"));
    let (said, code) = script_on(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/verify.py"), &site.dir.path().join("no such file.zip"), None);
    assert!(said.starts_with(CHANGED) && code == 1, "{said}");
}

#[tokio::test]
async fn the_key_is_public_and_never_replaced_in_silence() {
    let site = Site::new().await;
    let root = site.setup().await;
    let v = site.browser().get("/signing-key").await.ok();
    assert_eq!(v["fingerprint"], site.state.signing.fingerprint());
    assert_eq!((&v["public_key"], v["since"].is_string()), (&json!(site.state.signing.public_key()), true));
    let shown = root.get("/governance/overview").await.ok();
    assert_eq!(shown["signing_key"], v);
    background::seal(&site.state).await.unwrap();
    site.sql("DELETE FROM settings WHERE key = 'signing_key'").await;
    let (fine, said) = site.program(&["verify-audit"], &[]).await;
    assert!(!fine && said.contains("the signing key is missing"), "{said}");
    assert_eq!(site.count("SELECT count(*) FROM settings WHERE key = 'signing_key'").await, 0);
}

fn files(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}
async fn alert(site: &Site, who: &Person, kind: &str) -> Option<Value> {
    measures::alerts::evaluate(&site.state).await.unwrap();
    let list = who.get("/alerts").await.ok();
    list["items"].as_array().unwrap().iter().find(|x| x["kind"] == kind && x["resolved_at"].is_null()).cloned()
}

#[tokio::test]
async fn the_heads_are_saved_once_a_day_and_compared() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().to_str().unwrap();
    let site = Site::with(&[("ECHOES_HEADS_DIR", dir), ("AUDIT_HEADS_TO", "auditor@echoes.test")]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (fine, said) = site.program(&["export-heads"], &[]).await;
    assert!(fine && said.contains(&site.state.signing.fingerprint()), "{said}");
    let first = files(folder.path());
    assert!(first.len() == 1 && first[0].starts_with("heads-20") && first[0].ends_with(".json"), "{first:?}");
    let path = folder.path().join(&first[0]);
    let kept = std::fs::read_to_string(&path).unwrap();
    let saved: Value = serde_json::from_str(&kept).unwrap();
    assert_eq!((saved["chains"].as_array().unwrap().len(), &saved["key_fingerprint"]), (2, &json!(site.state.signing.fingerprint())));
    assert!(!kept.contains("Alpha"), "hashes and counts only");
    site.send_mail().await;
    let mail = site.last_mail("auditor@echoes.test");
    let sent = &mail["Attachments"][0];
    assert_eq!(sent["Name"], first[0].as_str());
    use base64::Engine;
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(sent["Content"].as_str().unwrap()).unwrap(), kept.as_bytes());
    let v = root.get("/system/health").await.ok()["heads"].clone();
    assert_eq!(
        (&v["ok"], &v["folder"], &v["mail"], v["last_saved_at"].is_string()),
        (&json!(true), &json!(true), &json!(true), true),
        "{v}"
    );
    // A second time on the same day there is one more, and the first stays as it is.
    assert!(site.program(&["export-heads"], &[]).await.0);
    assert_eq!((std::fs::read_to_string(&path).unwrap(), files(folder.path()).len()), (kept, 2));
    assert_eq!(site.count("SELECT count(*) FROM mail_outbox WHERE kind = 'audit_heads'").await, 2);
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'audit.heads_exported' AND actor LIKE 'server:%'").await, 2);
    // That it was set up says nothing once it has not worked for two days.
    assert!(alert(&site, &root, "heads_not_saved").await.is_none());
    site.sql("UPDATE settings SET updated_at = now() - interval '9 days' WHERE key = 'setup_done'; UPDATE mail_outbox SET finished_at = now() - interval '3 days';
              UPDATE settings SET value = jsonb_set(value, '{at}', to_jsonb(to_char(now() - interval '3 days', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'))) WHERE key = 'heads:folder'").await;
    assert!(alert(&site, &root, "heads_not_saved").await.is_some());
    assert_eq!(root.get("/system/health").await.ok()["heads"]["ok"], false);

    // Someone who controls the database cuts a chain and makes everything inside it fit.
    let own = format!("chain = '{}'", a.department);
    let entries = site.count(&format!("SELECT max(seq) FROM audit_log WHERE {own}")).await;
    site.tamper(&format!("DELETE FROM audit_log WHERE {own} AND seq = {entries}")).await;
    site.tamper(&format!("DELETE FROM audit_checkpoints WHERE {own}")).await;
    site.tamper(&format!("UPDATE audit_marks m SET entries = entries - 1, checkpoints = 0, head_hash = (SELECT entry_hash FROM audit_log a WHERE a.chain = m.chain ORDER BY seq DESC LIMIT 1) WHERE {own}")).await;
    assert!(site.program(&["export-heads"], &[]).await.0);
    // The comparison with the first copy finds it, whatever the check of the log itself says.
    let broken = async || {
        measures::alerts::evaluate(&site.state).await.unwrap();
        let list = root.get("/alerts").await.ok();
        let open = list["items"].as_array().unwrap().iter().filter(|x| x["kind"] == "chain_broken" && x["resolved_at"].is_null());
        open.map(|x| x["message"].to_string()).collect::<String>()
    };
    let said = broken().await;
    assert!(said.contains(&format!("Alpha: entry {entries} is gone")), "{said}");
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'audit.heads_differ'").await, 1);
    assert_eq!(root.get("/system/health").await.ok()["heads"]["ok"], false);
    // A copy that can no longer be read is a finding too, and the oldest one counts as well as the newest.
    std::fs::write(folder.path().join("heads-2020-01-01.json"), "{").unwrap();
    assert!(site.program(&["export-heads"], &[]).await.0);
    let said = broken().await;
    assert!(said.contains("heads-2020-01-01.json: the file is damaged"), "{said}");
}

#[tokio::test]
async fn an_installation_that_saves_no_heads_says_so() {
    let site = Site::new().await;
    let root = site.setup().await;
    assert!(alert(&site, &root, "heads_not_saved").await.is_none(), "not on the first day");
    site.sql("UPDATE settings SET updated_at = now() - interval '3 days' WHERE key = 'setup_done'").await;
    let message = alert(&site, &root, "heads_not_saved").await.expect("an alert")["message"].as_str().unwrap().to_owned();
    assert!(message.contains("ECHOES_HEADS_DIR") && message.contains("AUDIT_HEADS_TO"), "{message}");
    let v = root.get("/system/health").await.ok()["heads"].clone();
    assert_eq!((&v["ok"], &v["message"]), (&json!(false), &json!(message)));
}

#[tokio::test]
async fn an_alert_about_a_broken_chain_waits_for_a_person() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let body = format!("(SELECT max(seq) - 1 FROM audit_log WHERE chain = '{}')", a.department);
    site.sql(&format!("CREATE TABLE saved AS SELECT chain, seq, detail FROM audit_log WHERE chain = '{}'", a.department)).await;
    site.tamper(&format!("UPDATE audit_log SET detail = '{{\"x\":1}}' WHERE chain = '{}' AND seq = {body}", a.department)).await;
    background::check_chains(&site.state).await.unwrap();
    background::check_chains(&site.state).await.unwrap();
    let failed = "SELECT count(*) FROM audit_log WHERE chain = '00000000-0000-0000-0000-000000000000' AND action = 'audit.check_failed'";
    assert_eq!(site.count(failed).await, 1, "on record in the other chain, once");
    assert!(alert(&site, &a.admin, "chain_broken").await.is_some());
    // Whoever changed it puts it back.
    site.tamper("UPDATE audit_log l SET detail = s.detail FROM saved s WHERE s.chain = l.chain AND s.seq = l.seq").await;
    background::check_chains(&site.state).await.unwrap();
    let open = alert(&site, &a.admin, "chain_broken").await.expect("it stays open");
    let path = format!("/alerts/{}/acknowledge", open["id"].as_str().unwrap());
    root.post(&path, json!({"note": "looked into it"})).await.refused(403, "forbidden");
    a.admin.post(&path, json!({"note": ""})).await.refused(400, "invalid_request");
    a.admin.post(&path, json!({"note": "restored from the backup, see report 12"})).await.ok();
    assert!(alert(&site, &a.admin, "chain_broken").await.is_none());
}

#[tokio::test]
async fn an_old_check_is_not_a_good_one() {
    let site = Site::new().await;
    let root = site.setup().await;
    background::seal_chains(&site.state).await.unwrap();
    assert_eq!(root.get("/system/health").await.ok()["chain"]["ok"], true);
    site.sql("UPDATE settings SET value = jsonb_set(value, '{checked_at}', to_jsonb(to_char(now() - interval '3 hours', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'))) WHERE key LIKE 'chain:%'").await;
    let v = root.get("/system/health").await.ok()["chain"].clone();
    assert!(v["ok"] == false && v["message"].as_str().unwrap().contains("two hours"), "{v}");
}

/// Whoever takes over the running API has its database role, and no more.
#[tokio::test]
async fn the_role_of_the_api_cannot_rewrite_the_record() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let other = site.recording(&a.operator, &a.workspace, "Two", "internal").await;
    a.admin.certify(&item).await.ok();
    let app = sqlx::PgPool::connect(&site.app_url).await.unwrap();
    let attempt = async |sql: String| {
        let mut tx = app.begin().await.unwrap();
        sqlx::raw_sql("SELECT set_config('app.platform', 'on', true), set_config('app.departments', (SELECT string_agg(id::text, ',') FROM departments), true)")
            .execute(&mut *tx)
            .await
            .unwrap();
        // Rolled back each time.
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.map(|r| r.rows_affected())
    };
    let d = &a.department;
    for sql in [
        format!("UPDATE audit_marks SET entries = entries + 1 WHERE chain = '{d}'"),
        format!("UPDATE audit_marks SET head_hash = 'x' WHERE chain = '{d}'"),
        format!("UPDATE audit_marks SET entries = entries - 1 WHERE chain = '{d}'"),
        format!("UPDATE audit_marks SET checkpoints = checkpoints + 9 WHERE chain = '{d}'"),
        "INSERT INTO audit_marks (chain, department_id, entries, head_hash) VALUES ((SELECT id FROM departments LIMIT 1), (SELECT id FROM departments LIMIT 1), 0, 'genesis')".into(),
        format!("UPDATE items SET status = 'certified' WHERE id = '{other}'"),
        format!("UPDATE items SET status = 'ready' WHERE id = '{item}'; UPDATE certifications SET reopened_at = now(), reopened_by = '{}' WHERE item_id = '{item}'", a.admin.id),
        format!("UPDATE items SET status = 'ready' WHERE id = '{item}'; UPDATE certifications SET reopened_at = now(), reopened_by = '{}', reopen_reason = ' ' WHERE item_id = '{item}'", a.admin.id),
        format!("UPDATE items SET status = 'ready' WHERE id = '{item}'; UPDATE certifications SET reopened_at = now(), reopen_reason = 'because' WHERE item_id = '{item}'"),
        format!("UPDATE certifications SET reopened_at = now(), reopened_by = '{}', reopen_reason = 'because' WHERE item_id = '{item}'", a.admin.id),
        format!("UPDATE items SET transcript_version = transcript_version + 1 WHERE id = '{item}'"),
    ] {
        assert!(attempt(sql.clone()).await.is_err(), "{sql}");
    }
    // What the API itself does still works.
    a.admin.post(&format!("/items/{item}/reopen"), json!({"reason": "a name is wrong"})).await.ok();
    a.admin.certify(&item).await.ok();
}

#[tokio::test]
async fn schedules_make_every_missed_period() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let body = json!({"kind": "evidence_status", "params": {"department_id": a.department}, "cadence": "monthly", "format": "csv"});
    let s = a.admin.post("/reports/schedules", body).await.ok();
    assert_eq!((&s["last_run_at"], &s["last_error"]), (&Value::Null, &Value::Null));
    // The server was off for three months.
    let first = "date_trunc('month', now() AT TIME ZONE 'Asia/Kuala_Lumpur')";
    site.sql(&format!(
        "UPDATE report_schedules SET next_run_at = ({first} - interval '3 months' + interval '6 hours') AT TIME ZONE 'Asia/Kuala_Lumpur'"
    ))
    .await;
    let day = site.count("SELECT extract(day FROM now() AT TIME ZONE 'Asia/Kuala_Lumpur')::bigint * 24 + extract(hour FROM now() AT TIME ZONE 'Asia/Kuala_Lumpur')::bigint").await;
    let expected = if day < 30 { 3 } else { 4 };
    reports::run_due(&site.state).await.unwrap();
    let runs = a.admin.get("/reports/runs").await.ok()["items"].as_array().unwrap().clone();
    let from = |r: &Value| r["from"].as_str().unwrap().to_owned();
    let mut starts: Vec<String> = runs.iter().rev().map(&from).collect();
    assert_eq!(starts.len(), expected, "{starts:?}");
    assert!(starts.is_sorted(), "oldest first: {starts:?}");
    starts.dedup();
    assert_eq!(starts.len(), expected);
    let list = async || a.admin.get("/reports/schedules").await.ok()["items"][0].clone();
    assert!(list().await["last_run_at"].is_string());
    // More than a year: twelve are made and the rest is noted.
    site.sql(&format!("DELETE FROM report_runs; UPDATE report_schedules SET next_run_at = ({first} - interval '20 months' + interval '6 hours') AT TIME ZONE 'Asia/Kuala_Lumpur'")).await;
    reports::run_due(&site.state).await.unwrap();
    assert_eq!(site.count("SELECT count(*) FROM report_runs").await, 12);
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'report_schedule.skipped'").await, 1);
    // One that cannot be made says why, and its period is not lost.
    site.sql(&format!("UPDATE report_schedules SET next_run_at = now() - interval '1 minute'; DELETE FROM report_runs; UPDATE users SET disabled = true WHERE id = '{}'", a.admin.id)).await;
    reports::run_due(&site.state).await.unwrap();
    assert_eq!(site.count("SELECT count(*) FROM report_runs").await, 0);
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'report_schedule.failed'").await, 1);
    site.sql(&format!("UPDATE users SET disabled = false WHERE id = '{}'", a.admin.id)).await;
    let v = list().await;
    assert!(v["last_error"].as_str().is_some_and(|e| e.len() > 5), "{v}");
    site.sql("UPDATE report_schedules SET retry_at = now()").await;
    reports::run_due(&site.state).await.unwrap();
    assert_eq!((site.count("SELECT count(*) FROM report_runs").await, &list().await["last_error"]), (1, &Value::Null));
}
