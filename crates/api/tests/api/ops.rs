//! Operation: backups, readiness, checks that did not happen, clocks that were wrong, and the public page of the checkers.
//! See CONTRACT, "Operation that does not deceive".

use crate::common::*;
use echoes_api::{background, blob, measures, webhooks};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, ConnectOptions};
use std::str::FromStr;

async fn evaluate(site: &Site) {
    measures::alerts::evaluate(&site.state).await.unwrap();
}
async fn open(who: &Person, kind: &str) -> Vec<Value> {
    let v = who.get("/alerts").await.ok();
    v["items"].as_array().unwrap().iter().filter(|a| a["kind"] == kind && a["resolved_at"].is_null()).cloned().collect()
}
async fn health(root: &Person, part: &str) -> Value {
    root.get("/system/health").await.ok()[part].clone()
}
async fn metrics(site: &Site) -> String {
    let r = reqwest::Client::new().get(format!("{}/metrics", site.internal)).bearer_auth("metrics-token-for-tests").send().await.unwrap();
    r.text().await.unwrap()
}
fn in_hours(hours: i64) -> String {
    echoes_api::util::text(echoes_api::util::now() + time::Duration::hours(hours))
}
const HOLD: &str = "INSERT INTO backup_holds (id, until) VALUES (gen_random_uuid(), now() + interval '1 hour')";

#[tokio::test]
async fn a_backup_keeps_the_files_but_not_the_keys() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let dispose = async |item: &str| {
        let step = site.step_up(&a.admin).await;
        site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
        let body = json!({"reason": "keeping time is over", "step_up": step});
        assert_eq!(a.admin.post(&format!("/items/{item}/dispose"), body).await.ok()["status"], "disposed");
    };
    let original = async |item: &str| site.text(&format!("SELECT original_blob_id::text FROM items WHERE id = '{item}'")).await;
    let one = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let file = site.blob_path(&original(&one).await);
    site.sql(HOLD).await;
    dispose(&one).await;
    assert!(file.exists(), "the backup that runs may still have to copy it");
    assert_eq!(
        site.count("SELECT count(*) FROM blobs WHERE deleted_at IS NOT NULL AND wrapped_key IS NOT NULL").await,
        0,
        "its key is gone at once"
    );
    // Neither of the two that tidy up may take it, however old the file is.
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(200_000))
        .unwrap();
    blob::purge(&site.state).await.unwrap();
    blob::sweep(&site.state).await.unwrap();
    assert!(file.exists());
    // A hold ends by itself, and then the file goes.
    site.sql("UPDATE backup_holds SET created_at = now() - interval '2 hours', until = now() - interval '1 second'").await;
    blob::purge(&site.state).await.unwrap();
    assert!(!file.exists());
    assert_eq!(site.count("SELECT count(*) FROM blob_purges").await, 0);
    // One from a clock that ran ahead does not keep files for years.
    site.sql("UPDATE backup_holds SET created_at = now() + interval '900 days', until = now() + interval '901 days'").await;
    let two = site.recording(&a.operator, &a.workspace, "Two", "internal").await;
    let file = site.blob_path(&original(&two).await);
    dispose(&two).await;
    assert!(!file.exists());
    // Nobody can hold them longer than a day, and the API cannot do it at all.
    assert!(
        sqlx::raw_sql("INSERT INTO backup_holds (id, until) VALUES (gen_random_uuid(), now() + interval '25 hours')")
            .execute(&site.db)
            .await
            .is_err()
    );
    let app = sqlx::PgPool::connect(&site.app_url).await.unwrap();
    assert!(sqlx::raw_sql(HOLD).execute(&app).await.is_err());
}

#[tokio::test]
async fn it_is_not_ready_when_nothing_can_be_stored() {
    let site = Site::new().await;
    let root = site.setup().await;
    let public = site.browser();
    let ready = async || {
        site.state.blobs.forget_trial().await;
        public.get("//readyz").await.status
    };
    let tmp = site.state.blobs.root().join("tmp");
    assert_eq!((ready().await, std::fs::read_dir(&tmp).unwrap().count()), (200, 0), "nothing is left behind");
    // The folder is there, but takes no file.
    std::fs::rename(&tmp, tmp.with_extension("away")).unwrap();
    std::fs::write(&tmp, "").unwrap();
    assert_eq!(ready().await, 503);
    assert_eq!(health(&root, "storage").await["ok"], false);
    evaluate(&site).await;
    assert_eq!(open(&root, "storage_unwritable").await[0]["severity"], "critical");
    std::fs::remove_file(&tmp).unwrap();
    std::fs::rename(tmp.with_extension("away"), &tmp).unwrap();
    assert_eq!(ready().await, 200);
    evaluate(&site).await;
    assert!(open(&root, "storage_unwritable").await.is_empty());
    // Too little room, and no going back and forth around the limit.
    const MB: u64 = 1 << 20;
    for (free, status) in [(600, 200), (500, 503), (600, 503), (1000, 503), (1100, 200), (600, 200)] {
        *site.state.cfg.test_disk_space.lock().unwrap() = Some((free * MB, 100_000 * MB));
        assert_eq!(ready().await, status, "{free} MB");
    }
}

#[tokio::test]
async fn a_check_that_never_happened_is_not_a_good_one() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    background::check_chains(&site.state).await.unwrap();
    let v = health(&root, "chain").await;
    assert_eq!((&v["ok"], v["last_verified_at"].is_string()), (&json!(true), true), "{v}");
    let line = |name: &str, chain: &str, value: u8| format!("{name}{{chain=\"{chain}\"}} {value}\n");
    let text = metrics(&site).await;
    assert!(
        text.contains(&line("echoes_audit_chain_valid", &a.department, 1))
            && text.contains(&line("echoes_audit_chain_overdue", &a.department, 0))
    );
    // A department made just now is not late, but nobody can say when all were checked.
    site.sql(&format!("DELETE FROM settings WHERE key = 'chain:{}'", a.department)).await;
    let v = health(&root, "chain").await;
    assert_eq!((&v["ok"], &v["last_verified_at"]), (&json!(true), &Value::Null), "{v}");
    assert!(v["message"].as_str().unwrap().contains("1 of 2"), "{v}");
    // Three hours later it is. Health page, metrics, dashboard and alert say the same.
    site.sql("UPDATE departments SET created_at = now() - interval '3 hours'").await;
    evaluate(&site).await;
    assert_eq!(open(&root, "chain_unchecked").await.len(), 1);
    let v = health(&root, "chain").await;
    assert_eq!(v["ok"], false, "{v}");
    let text = metrics(&site).await;
    assert!(text.contains(&line("echoes_audit_chain_overdue", &a.department, 1)), "{text}");
    assert!(!text.contains(&format!("echoes_audit_chain_valid{{chain=\"{}\"}}", a.department)));
    // A good result that is too old is none.
    site.sql(
        "UPDATE settings SET value = jsonb_set(value, '{checked_at}', to_jsonb('2026-01-01T00:00:00Z'::text)) WHERE key LIKE 'chain:%'",
    )
    .await;
    let v = health(&root, "chain").await;
    assert!(v["ok"] == false && v["message"].as_str().unwrap().contains("2 of 2"), "{v}");
}

#[tokio::test]
async fn times_that_have_not_come_yet_do_not_count_as_recent() {
    let site = Site::new().await;
    let root = site.setup().await;
    site.office(&root, "Alpha").await;
    background::check_chains(&site.state).await.unwrap();
    let backup = site.dir.path().join("data/last_backup.json");
    let wrote = |at: String, more: Value| {
        let mut v = json!({"at": at, "ok": true, "bytes": 5});
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        std::fs::write(&backup, v.to_string()).unwrap();
    };
    wrote(in_hours(0), json!({}));
    site.sql("INSERT INTO worker_heartbeats (worker_id, last_seen) VALUES ('w1', now())").await;
    evaluate(&site).await;
    for kind in ["clock_wrong", "backup_old", "chain_unchecked"] {
        assert!(open(&root, kind).await.is_empty(), "{kind}");
    }
    // The clock had been three days ahead. Everything written then looks fresh for three days.
    wrote(in_hours(72), json!({}));
    site.sql("UPDATE worker_heartbeats SET last_seen = now() + interval '3 days'").await;
    let later = in_hours(72);
    site.sql(&format!(
        "UPDATE settings SET value = jsonb_set(value, '{{checked_at}}', to_jsonb('{later}'::text)) WHERE key LIKE 'chain:%'"
    ))
    .await;
    evaluate(&site).await;
    let clock = open(&root, "clock_wrong").await;
    let message = clock[0]["message"].as_str().unwrap();
    assert!(message.contains("a worker") && message.contains("the last backup") && message.contains("audit log"), "{message}");
    assert_eq!((open(&root, "backup_old").await.len(), open(&root, "chain_unchecked").await.len()), (1, 2));
    assert_eq!((health(&root, "backup").await["ok"].clone(), health(&root, "chain").await["ok"].clone()), (json!(false), json!(false)));
    assert!(root.get("/system/health").await.ok()["workers"].as_array().unwrap().iter().all(|w| w["ok"] == false));
    assert!(!metrics(&site).await.contains("echoes_worker_last_seen_seconds{worker=\"w1\"}"));
    // The next time they are written they are right again.
    background::clean(&site.state).await.unwrap();
    assert_eq!(site.count("SELECT count(*) FROM worker_heartbeats").await, 0);
    background::check_chains(&site.state).await.unwrap();
    wrote(in_hours(0), json!({"copied": true}));
    evaluate(&site).await;
    assert!(open(&root, "clock_wrong").await.is_empty() && open(&root, "backup_old").await.is_empty());
    // A backup that never left the server is no protection against losing it.
    wrote(in_hours(0), json!({"copied": false}));
    evaluate(&site).await;
    assert!(open(&root, "backup_old").await[0]["message"].as_str().unwrap().contains("the copy at the other place could not be confirmed"));
    assert_eq!(health(&root, "backup").await["ok"], false);
    // A copy takes its time. One of which nothing was heard for hours was cut off, and nothing else could say so.
    wrote(in_hours(-5), json!({"copied": "pending"}));
    evaluate(&site).await;
    assert!(open(&root, "backup_old").await.is_empty());
    assert_eq!(health(&root, "backup").await["ok"], true);
    wrote(in_hours(-7), json!({"copied": "pending"}));
    evaluate(&site).await;
    assert!(open(&root, "backup_old").await[0]["message"].as_str().unwrap().contains("nothing has been heard of its copy"));
    assert_eq!(health(&root, "backup").await["ok"], false);
    // A damaged one among the older ones is nothing that only the log of the backup may know.
    wrote(in_hours(0), json!({"copied": true, "old_ok": false}));
    evaluate(&site).await;
    assert!(open(&root, "backup_old").await[0]["message"].as_str().unwrap().contains("the older ones are not in order"));
    assert_eq!(health(&root, "backup").await["ok"], false);
    wrote(in_hours(0), json!({"copied": true, "old_ok": true}));
    evaluate(&site).await;
    assert!(open(&root, "backup_old").await.is_empty());
}

#[tokio::test]
async fn mailed_heads_from_the_future_say_that_the_clock_was_wrong() {
    let site = Site::with(&[("AUDIT_HEADS_TO", "auditor@echoes.test")]).await;
    let root = site.setup().await;
    assert!(site.program(&["export-heads"], &[]).await.0);
    site.send_mail().await;
    evaluate(&site).await;
    assert!(open(&root, "clock_wrong").await.is_empty());
    // One mail from a time when the clock was right, and one from when it was three days ahead. Nothing is kept in a folder.
    assert!(site.program(&["export-heads"], &[]).await.0);
    site.send_mail().await;
    let ahead = "id = (SELECT id FROM mail_outbox WHERE kind = 'audit_heads' ORDER BY created_at DESC LIMIT 1)";
    assert_eq!(
        site.sql(&format!(
            "UPDATE mail_outbox SET created_at = now() + interval '3 days', finished_at = now() + interval '3 days' WHERE {ahead}"
        ))
        .await,
        1
    );
    evaluate(&site).await;
    assert!(open(&root, "clock_wrong").await[0]["message"].as_str().unwrap().contains("saved heads"));
    // The next mail that a right clock dates takes its place.
    assert!(site.program(&["export-heads"], &[]).await.0);
    evaluate(&site).await;
    assert!(open(&root, "clock_wrong").await.is_empty());
    assert_eq!(site.count("SELECT count(*) FROM mail_outbox WHERE kind = 'audit_heads'").await, 2);
}

#[tokio::test]
async fn an_old_critical_alert_is_never_crowded_out() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let add = async |n: i64, prefix: &str, severity: &str, department: &str, ago: &str, resolved: &str| {
        site.sql(&format!(
            "INSERT INTO alerts (id, kind, dedupe, severity, message, department_id, raised_at, resolved_at)
             SELECT gen_random_uuid(), 'made', '{prefix}' || n, '{severity}', '{prefix}', {department}, now() - interval '{ago}', {resolved} FROM generate_series(1, {n}) n"
        ))
        .await
    };
    let own = format!("'{}'", a.department);
    add(1, "old and critical", "critical", &own, "9 days", "NULL").await;
    add(205, "of the platform", "warning", "NULL", "1 hour", "NULL").await;
    add(210, "small", "warning", &own, "2 hours", "NULL").await;
    add(5, "over", "critical", &own, "3 hours", "now()").await;
    let first = a.operator.get("/alerts").await.ok();
    assert_eq!((first["items"][0]["message"].as_str(), first["items"].as_array().unwrap().len()), (Some("old and critical"), 200));
    assert_eq!((&first["open"], &first["unacknowledged"]), (&json!(211), &json!(211)));
    // Every one is on some page, exactly once, and in order.
    for (who, wanted) in [(&a.operator, 216), (&root, 421)] {
        let (mut seen, mut cursor) = (vec![], String::new());
        loop {
            let v = who.get(&format!("/alerts?limit=50&cursor={cursor}")).await.ok();
            seen.extend(v["items"].as_array().unwrap().iter().map(|x| (x["message"].to_string(), x["id"].to_string())));
            match v["next"].as_str() {
                Some(next) => cursor = next.to_owned(),
                None => break,
            }
        }
        assert!(seen[0].0.contains("old and critical") && seen[seen.len() - 5..].iter().all(|s| s.0.contains("over")));
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), wanted);
    }
    for bad in ["x", "0.", "9", "0.x"] {
        a.operator.get(&format!("/alerts?cursor={bad}")).await.refused(400, "invalid_request");
    }
    let id = first["items"][0]["id"].as_str().unwrap();
    a.admin.post(&format!("/alerts/{id}/acknowledge"), json!({"note": "I am looking"})).await.ok();
    let v = a.operator.get("/alerts?limit=1").await.ok();
    assert_eq!((&v["open"], &v["unacknowledged"], v["next"].is_string()), (&json!(211), &json!(210), true));
}

#[tokio::test]
async fn a_removed_webhook_leaves_nothing_waiting() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    root.patch("/settings/ai", json!({"webhooks_enabled": true, "webhook_hosts": [site.mail.url.trim_start_matches("http://")]}))
        .await
        .ok();
    let ask = json!({"department_id": a.department, "url": format!("{}/hook", site.mail.url), "events": ["export.ready"]});
    let hook = a.admin.post("/webhooks", ask).await.ok()["id"].as_str().unwrap().to_owned();
    a.admin.post(&format!("/webhooks/{hook}/test"), json!({})).await.ok();
    assert_eq!(site.count("SELECT count(*) FROM webhook_deliveries WHERE status = 'pending'").await, 1);
    assert!(a.admin.delete(&format!("/webhooks/{hook}")).await.status < 300);
    let cancelled = "SELECT count(*) FROM webhook_deliveries WHERE status = 'failed' AND finished_at IS NOT NULL AND error = 'The webhook was removed.'";
    assert_eq!(site.count(cancelled).await, 1);
    // One that was queued in the same moment is caught by the daily tidying, and goes with the others after 90 days.
    site.sql("UPDATE webhook_deliveries SET status = 'pending', finished_at = NULL, error = NULL, created_at = now() - interval '91 days'")
        .await;
    webhooks::send_due(&site.state).await.unwrap();
    background::clean(&site.state).await.unwrap();
    background::clean(&site.state).await.unwrap();
    assert_eq!(site.count("SELECT count(*) FROM webhook_deliveries").await, 0);
}

#[tokio::test]
async fn a_burst_of_sign_ins_while_nobody_looked_is_found() {
    let site = Site::new().await;
    let root = site.setup().await;
    // Twenty within a few minutes, the last of them so many minutes ago.
    let burst = async |minutes: i64| {
        site.tamper(&format!(
            "DELETE FROM audit_log WHERE action = 'sign_in.failed';
             INSERT INTO audit_log (chain, seq, actor, action, detail, at_ms, prev_hash, body_hash, entry_hash)
             SELECT '00000000-0000-0000-0000-000000000000', 100000 + n, 'system', 'sign_in.failed', '{{}}',
                    extract(epoch FROM now())::bigint * 1000 - {minutes} * 60000 - (20 - n) * 10000, '', '', '' FROM generate_series(1, 20) n"
        ))
        .await;
    };
    let looked = async |minutes: i64| {
        site.sql(&format!(
            "UPDATE settings SET value = jsonb_build_object('at_ms', extract(epoch FROM now())::bigint * 1000 - {minutes} * 60000) WHERE key = 'alerts:looked'"
        ))
        .await
    };
    evaluate(&site).await;
    // The API stood still for 50 minutes, and it happened in between.
    burst(30).await;
    looked(50).await;
    evaluate(&site).await;
    assert_eq!(open(&root, "sign_in_failures").await.len(), 1);
    // Already looked at.
    evaluate(&site).await;
    assert!(open(&root, "sign_in_failures").await.is_empty());
    // The clock went back: the last look seems to lie ahead.
    looked(-600).await;
    evaluate(&site).await;
    assert_eq!(open(&root, "sign_in_failures").await.len(), 1);
}

#[tokio::test]
async fn heads_from_before_the_setup_do_not_stand_for_the_first_day() {
    let folder = tempfile::tempdir().unwrap();
    let names = || {
        let mut n: Vec<String> = std::fs::read_dir(folder.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        n.sort();
        n
    };
    let site = Site::with(&[("ECHOES_HEADS_DIR", folder.path().to_str().unwrap()), ("AUDIT_HEADS_TO", "auditor@echoes.test")]).await;
    echoes_api::audit::outside::run(&site.state).await.unwrap();
    assert!(names().is_empty(), "there is nothing to save yet");
    let (fine, said) = site.program(&["export-heads"], &[]).await;
    assert!(!fine && said.contains("nothing to save"), "{said}");
    assert_eq!(site.count("SELECT count(*) FROM mail_outbox WHERE kind = 'audit_heads'").await, 0);
    let mut conn = site.db.acquire().await.unwrap();
    let empty = echoes_api::audit::heads(&mut conn, &site.state.signing, None, false).await.unwrap();
    assert_eq!(empty["chains"], json!([]));
    site.setup().await;
    echoes_api::audit::outside::run(&site.state).await.unwrap();
    echoes_api::audit::outside::run(&site.state).await.unwrap();
    let daily = names();
    assert!(daily.len() == 1 && daily[0].len() == "heads-2026-01-01.json".len(), "{daily:?}");
    let chains = |name: &str| {
        let v: Value = serde_json::from_slice(&std::fs::read(folder.path().join(name)).unwrap()).unwrap();
        v["chains"].as_array().unwrap().len()
    };
    assert_eq!(chains(&daily[0]), 1);
    // On demand there is a fresh one each time.
    for n in [2, 3] {
        let (fine, said) = site.program(&["export-heads"], &[]).await;
        assert!(fine && said.contains("new file"), "{said}");
        assert_eq!(names().len(), n);
    }
    assert!(names().contains(&daily[0]));

    // An earlier version did save an empty one on the first day. It is kept, today's real one goes beside it, and it proves nothing.
    for name in names() {
        std::fs::remove_file(folder.path().join(name)).unwrap();
    }
    std::fs::write(folder.path().join(&daily[0]), empty.to_string()).unwrap();
    echoes_api::audit::outside::run(&site.state).await.unwrap();
    echoes_api::audit::outside::run(&site.state).await.unwrap();
    let both = names();
    assert_eq!((both.len(), both.contains(&daily[0])), (2, true), "{both:?}");
    let path = folder.path().join(&daily[0]);
    let (fine, said) = site.program(&["verify-audit", "--against", path.to_str().unwrap()], &[]).await;
    assert!(!fine && said.contains("proves nothing"), "{said}");
    let newer = folder.path().join(both.iter().find(|n| **n != daily[0]).unwrap());
    assert!(site.program(&["verify-audit", "--against", newer.to_str().unwrap()], &[]).await.0);
}

#[tokio::test]
async fn anybody_gets_the_checkers_from_the_installation_itself() {
    let site = Site::new().await;
    let root = site.setup().await;
    let public = site.browser();
    let r = public.get("//verify").await;
    assert_eq!((r.status, r.header("location")), (308, "/verify/"));
    let page = public.get("//verify/").await;
    let text = String::from_utf8(page.body.to_vec()).unwrap();
    assert_eq!((page.status, page.header("content-type")), (200, "text/html; charset=utf-8"));
    assert!(text.contains(&site.state.signing.fingerprint()) && !text.contains("SHA256}") && !text.contains("{FINGER"), "{text}");
    for (name, kind) in [("VERIFY.html", "text/html; charset=utf-8"), ("verify.py", "text/plain; charset=utf-8")] {
        let r = public.get(&format!("//verify/{name}")).await;
        let own = std::fs::read(format!("{}/assets/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!((r.status, r.header("content-type"), r.body.as_ref()), (200, kind, own.as_slice()), "{name}");
        assert!(text.contains(&sha256(&own)), "{name}");
        assert!(r.header("cache-control").contains("no-transform"));
    }
    // What runs is named by its hash. Nothing else does, and nothing reaches the rest of Echoes.
    let policy = |r: &Reply| r.header("content-security-policy").to_owned();
    let checker = policy(&public.get("//verify/VERIFY.html").await);
    let page_policy = policy(&page);
    for p in [&checker, &page_policy] {
        assert!(p.contains("default-src 'none'") && p.contains("frame-ancestors 'none'") && !p.contains("unsafe"), "{p}");
    }
    assert!(
        checker.contains("script-src 'sha256-") && checker.contains("sandbox allow-scripts") && !checker.contains("same-origin"),
        "{checker}"
    );
    assert!(page_policy.contains("script-src 'none'") && page_policy.contains("style-src 'sha256-"), "{page_policy}");
    assert_eq!((page.header("x-content-type-options"), page.header("x-frame-options")), ("nosniff", "DENY"));
    // It says nothing about the installation.
    site.office(&root, "Alpha").await;
    assert_eq!(public.get("//verify/").await.body, page.body);
    assert!(!text.contains("Test Office") && !text.contains("Alpha"));
    assert!(policy(&public.get("//").await).contains("script-src 'self'"));
}

#[tokio::test]
async fn these_tests_drop_no_database_that_is_not_theirs() {
    let server = std::env::var("ECHOES_TEST_PG").unwrap();
    // A run of its own has begun, so its cleaning is over.
    let site = Site::new().await;
    let mut conn = sqlx::postgres::PgConnectOptions::from_str(&server).unwrap().connect().await.unwrap();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let (foreign, ended) = (format!("echoes_suite_foreign_{}", &id[..12]), format!("echoes_suite_ended_{}", &id[..12]));
    for name in [&foreign, &ended] {
        sqlx::raw_sql(AssertSqlSafe(format!("CREATE DATABASE {name}"))).execute(&mut conn).await.unwrap();
    }
    let number = (uuid::Uuid::new_v4().as_u128() >> 65) as i64;
    sqlx::raw_sql(AssertSqlSafe(format!("COMMENT ON DATABASE {ended} IS '{OURS}{number}'"))).execute(&mut conn).await.unwrap();
    clean_up(&mut conn).await;
    let left: Vec<String> = sqlx::query_scalar("SELECT datname::text FROM pg_database WHERE datname = ANY($1)")
        .bind(vec![foreign.clone(), ended])
        .fetch_all(&mut conn)
        .await
        .unwrap();
    sqlx::raw_sql(AssertSqlSafe(format!("DROP DATABASE {foreign}"))).execute(&mut conn).await.unwrap();
    assert_eq!(left, [foreign]);
    // This run still has its own.
    assert_eq!(site.count("SELECT 1::bigint").await, 1);
}

/// deploy/restore.sh replaces only a database that holds exactly these objects. After a new migration write the list again:
/// ECHOES_WRITE_OBJECTS=1 cargo test -p echoes-api --test api ops::the_list_of_objects
#[tokio::test]
async fn the_list_of_objects_is_what_the_migrations_make() {
    let site = Site::new().await;
    let made: Vec<String> = sqlx::query_scalar(include_str!("../../../../deploy/postgres/objects.sql")).fetch_all(&site.db).await.unwrap();
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../deploy/postgres/objects.txt");
    if std::env::var_os("ECHOES_WRITE_OBJECTS").is_some() {
        std::fs::write(file, made.join("\n") + "\n").unwrap();
    }
    let listed = std::fs::read_to_string(file).unwrap();
    assert!(
        listed.lines().eq(made.iter()),
        "deploy/postgres/objects.txt is out of date. Made, and not in it: {:?}. In it, and not made: {:?}",
        made.iter().filter(|o| !listed.lines().any(|l| l == *o)).collect::<Vec<_>>(),
        listed.lines().filter(|l| !made.iter().any(|o| o == l)).collect::<Vec<_>>()
    );
}
