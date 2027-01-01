//! Alerts about something that happened, not about something that lasts: they are raised where it happens.

use crate::common::*;
use echoes_api::{background, measures};
use serde_json::{Value, json};

const WHY: &str = "Court order 12/2026 asks for this recording today";

async fn evaluate(site: &Site) {
    measures::alerts::evaluate(&site.state).await.unwrap();
}
async fn open(who: &Person, kind: &str) -> Vec<Value> {
    let v = who.get("/alerts").await.ok();
    v["items"].as_array().unwrap().iter().filter(|a| a["kind"] == kind && a["resolved_at"].is_null()).cloned().collect()
}
fn acknowledge(alert: &Value) -> String {
    format!("/alerts/{}/acknowledge", alert["id"].as_str().unwrap())
}
async fn step(site: &Site, who: &Person) -> Value {
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    site.step_up(who).await
}
async fn emergency(site: &Site, root: &Person, a: &Office) -> Reply {
    root.post("/break-glass", json!({"department_id": a.department, "reason": WHY, "minutes": 60, "step_up": step(site, root).await})).await
}

#[tokio::test]
async fn emergency_access_is_never_missed() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    evaluate(&site).await;
    // Opened, used and ended before anybody looks.
    let glass = emergency(&site, &root, &a).await.ok();
    for path in [format!("/items/{item}"), format!("/items/{item}/segments")] {
        root.get(&path).await.ok();
    }
    root.post(&format!("/break-glass/{}/end", glass["id"].as_str().unwrap()), json!({})).await.ok();
    let seen = open(&a.admin, "break_glass_opened").await;
    assert_eq!(seen.len(), 1);
    assert_eq!(
        (seen[0]["emergency"]["items_opened"].as_i64(), seen[0]["emergency"]["ended_at"].is_string()),
        (Some(1), true),
        "{}",
        seen[0]
    );
    assert!(seen[0]["message"].as_str().unwrap().contains("for less than a minute and opened 1 item."), "{}", seen[0]);
    assert!(open(&b.admin, "break_glass_opened").await.is_empty());
    // The mail goes out although notices about alerts are off.
    assert_eq!(root.get("/settings/mail").await.ok()["alert_notices"], false);
    site.send_mail().await;
    assert!(site.last_mail(&a.admin.email)["Subject"].as_str().unwrap().starts_with("Emergency access"));
    assert_eq!(
        site.count("SELECT count(*) FROM mail_outbox WHERE kind = 'alert'").await,
        1,
        "to the administrators of that department only"
    );
    // It stays until one of them has said that it was seen.
    evaluate(&site).await;
    let alert = open(&a.admin, "break_glass_opened").await.remove(0);
    let note = json!({"note": "discussed with the security team"});
    root.post(&acknowledge(&alert), note.clone()).await.refused(403, "forbidden");
    a.operator.post(&acknowledge(&alert), note.clone()).await.refused(403, "forbidden");
    evaluate(&site).await;
    assert_eq!(open(&a.admin, "break_glass_opened").await.len(), 1);
    a.admin.post(&acknowledge(&alert), note.clone()).await.ok();
    evaluate(&site).await;
    assert!(open(&a.admin, "break_glass_opened").await.is_empty());

    // The next time counts for itself, the same item included. This one runs out.
    let glass = emergency(&site, &root, &a).await.ok();
    root.get(&format!("/items/{item}")).await.ok();
    let alert = open(&a.admin, "break_glass_opened").await.remove(0);
    assert_eq!((alert["emergency"]["items_opened"].as_i64(), &alert["emergency"]["ended_at"]), (Some(1), &Value::Null));
    a.admin.post(&acknowledge(&alert), note).await.ok();
    evaluate(&site).await;
    assert_eq!(open(&a.admin, "break_glass_opened").await.len(), 1, "seen, but still open");
    let id = glass["id"].as_str().unwrap();
    site.sql(&format!(
        "UPDATE break_glass SET started_at = now() - interval '61 minutes', expires_at = now() - interval '1 minute' WHERE id = '{id}'"
    ))
    .await;
    evaluate(&site).await;
    assert!(open(&a.admin, "break_glass_opened").await.is_empty());
    let message = site.text(&format!("SELECT message FROM alerts WHERE dedupe = 'glass:{id}'")).await;
    assert!(message.contains("for 60 minutes and opened"), "{message}");
}

#[tokio::test]
async fn no_emergency_access_without_its_alert() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    site.sql(
        "CREATE FUNCTION broken() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'disk error'; END $$;
         CREATE TRIGGER broken BEFORE INSERT ON alerts FOR EACH ROW EXECUTE FUNCTION broken()",
    )
    .await;
    assert_eq!(emergency(&site, &root, &a).await.status, 500);
    assert_eq!(site.count("SELECT count(*) FROM break_glass").await, 0);
    assert_eq!(site.count("SELECT count(*) FROM audit_log WHERE action = 'break_glass.opened'").await, 0);
}

#[tokio::test]
async fn a_change_of_the_mail_server_that_was_taken_back_waits_for_a_person() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let smtp = Smtp::start().await;
    let ask = json!({"provider": "smtp", "from": "Echoes <echoes@echoes.test>", "smtp_host": "127.0.0.1", "smtp_port": smtp.port,
        "smtp_security": "none", "step_up": step(&site, &root).await});
    root.patch("/settings/mail", ask).await.ok();
    for who in [&root, &a.admin] {
        assert_eq!(open(who, "mail_unconfirmed").await.len(), if who.email == root.email { 2 } else { 1 });
    }
    site.sql("UPDATE auth_tickets SET last_sent_at = last_sent_at - interval '61 seconds'").await;
    let ticket = root.post("/auth/step-up", json!({})).await.ok()["ticket"].clone();
    site.send_mail().await;
    let back = json!({"provider": "environment", "step_up": {"ticket": ticket, "code": smtp.code(&root.email)}});
    root.patch("/settings/mail", back).await.ok();
    evaluate(&site).await;
    let alert = open(&a.admin, "mail_unconfirmed").await.remove(0);
    assert!(alert["message"].as_str().unwrap().contains("taken back before anybody confirmed"), "{alert}");
    a.admin.post(&acknowledge(&alert), json!({"note": "nobody was reset"})).await.ok();
    evaluate(&site).await;
    assert!(open(&a.admin, "mail_unconfirmed").await.is_empty());
}

#[tokio::test]
async fn a_department_is_told_when_the_platform_changes_its_settings() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let path = format!("/departments/{}", a.department);
    let own = format!("/audit?department_id={}&action=department.changed", a.department);
    let entries = async |who: &Person, path: &str| who.get(path).await.ok()["items"].as_array().unwrap().clone();
    let platform = "/audit?platform=true&action=department.changed";

    // Its own administrator: a matter of the department alone.
    a.admin.patch(&path, json!({"settings": {"retention_days": 400}})).await.ok();
    assert_eq!((entries(&a.admin, &own).await.len(), entries(&root, platform).await.len()), (1, 0));
    assert!(open(&a.admin, "settings_changed").await.is_empty());

    root.patch(&path, json!({"settings": {"ai_enabled": false, "retention_days": 30}})).await.ok();
    // Nothing is different, so there is nothing to tell.
    root.patch(&path, json!({"settings": {"ai_enabled": false}})).await.ok();
    let (theirs, ours) = (entries(&a.admin, &own).await, entries(&root, platform).await);
    assert_eq!((theirs.len(), ours.len()), (2, 1));
    let changed =
        json!({"renamed": false, "settings": {"ai_enabled": {"from": true, "to": false}, "retention_days": {"from": 400, "to": 30}}});
    for entry in [&theirs[0], &ours[0]] {
        assert_eq!((&entry["detail"], entry["object_id"].as_str()), (&changed, Some(a.department.as_str())), "{entry}");
    }
    let notice = open(&a.admin, "settings_changed").await;
    assert_eq!(notice.len(), 1);
    let words = notice[0]["message"].as_str().unwrap();
    assert!(words.contains("use of AI") && words.contains("retention period") && !words.contains("400"), "{words}");
    assert!(open(&b.admin, "settings_changed").await.is_empty());

    // Another change is another notice, and each stays until somebody of the department has seen it.
    root.patch(&path, json!({"name": "Alpha One"})).await.ok();
    evaluate(&site).await;
    let notices = open(&a.admin, "settings_changed").await;
    assert_eq!(notices.len(), 2);
    root.post(&acknowledge(&notices[0]), json!({"note": "it was me"})).await.refused(403, "forbidden");
    for n in &notices {
        a.admin.post(&acknowledge(n), json!({"note": "agreed by telephone"})).await.ok();
    }
    evaluate(&site).await;
    assert!(open(&a.admin, "settings_changed").await.is_empty());

    // Who runs both needs no notice about themselves. The platform's log has it all the same.
    let both = json!({"user_id": root.id, "scope": "department", "scope_id": a.department, "role": "admin"});
    a.admin.post("/grants", both).await.ok();
    root.patch(&path, json!({"settings": {"ai_enabled": true}})).await.ok();
    assert_eq!(entries(&root, platform).await.len(), 3);
    assert!(open(&a.admin, "settings_changed").await.is_empty());
}

#[tokio::test]
async fn a_used_up_limit_and_a_failed_check_are_raised_at_once() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let limit = json!({"settings": {"daily_cost_cap_usd": 0.0001}});
    a.admin.patch(&format!("/departments/{}", a.department), limit).await.ok();
    site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let full = open(&a.admin, "cost_100").await;
    assert_eq!((full.len(), full[0]["severity"].as_str()), (1, Some("critical")));
    // Found once and put right before the next look.
    site.sql("CREATE TABLE saved AS SELECT chain, seq, detail FROM audit_log").await;
    site.tamper(&format!("UPDATE audit_log SET detail = '{{\"x\":1}}' WHERE chain = '{}' AND seq = 1", a.department)).await;
    background::check_chains(&site.state).await.unwrap();
    site.tamper("UPDATE audit_log l SET detail = s.detail FROM saved s WHERE s.chain = l.chain AND s.seq = l.seq").await;
    background::check_chains(&site.state).await.unwrap();
    evaluate(&site).await;
    assert_eq!(open(&a.admin, "chain_broken").await.len(), 1);
}

/// deploy/restore.sh leaves a row in the database that it puts in place.
#[tokio::test]
async fn a_restore_leaves_its_trace_in_every_log() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let note = async || echoes_api::operator::note_restore(&site.state).await.unwrap();
    assert!(!note().await, "nothing was restored");
    let sha = "ab".repeat(32);
    let row = async |value: Value| {
        sqlx::query("INSERT INTO settings (key, value) VALUES ('restored', $1)").bind(value).execute(&site.db).await.unwrap();
    };
    row(json!({"at": "2026-12-26T03:41:00Z", "backup_sha256": sha})).await;
    // Two that start at once.
    let (one, two) = tokio::join!(note(), note());
    assert!(one != two && !note().await, "it happens once");
    assert_eq!(site.count("SELECT count(*) FROM settings WHERE key = 'restored'").await, 0);
    let chains = [uuid::Uuid::nil().to_string(), a.department.clone(), b.department.clone()];
    let entries = async |chain: &str| -> Vec<Value> {
        let sql =
            "SELECT coalesce(jsonb_agg(detail::jsonb ORDER BY seq), '[]')::text FROM audit_log WHERE action = 'system.restored' AND chain";
        serde_json::from_str(&site.text(&format!("{sql} = '{chain}'")).await).unwrap()
    };
    for chain in &chains {
        assert_eq!(entries(chain).await, [json!({"at": "2026-12-26T03:41:00Z", "backup_sha256": sha})]);
    }
    for who in [&root, &a.admin, &b.admin] {
        let alert = open(who, "restored").await.remove(0);
        assert!(alert["message"].as_str().unwrap().starts_with("Echoes was restored from a backup at 2026-12-26T03:41:00Z."), "{alert}");
    }
    // It waits for somebody who has seen it.
    evaluate(&site).await;
    let alert = open(&a.admin, "restored").await.remove(0);
    a.admin.post(&acknowledge(&alert), json!({"note": "that was us"})).await.ok();
    evaluate(&site).await;
    assert!(open(&a.admin, "restored").await.is_empty());
    assert_eq!(open(&b.admin, "restored").await.len(), 1);
    // Whatever the row says, the restore is on record, and nothing of a text that is neither.
    let bad = [
        json!({"at": "call 0123 now", "backup_sha256": sha}),
        json!({"at": "2026-12-26T03:41:00+08:00", "backup_sha256": "0123"}),
        json!("call 0123 now"),
        Value::Null,
        json!([1]),
    ];
    let n = bad.len();
    for value in bad {
        row(value).await;
        assert!(note().await);
    }
    for chain in &chains {
        let all = entries(chain).await;
        assert_eq!(all.len(), n + 1);
        assert_eq!(all[1], json!({"at": null, "backup_sha256": sha, "malformed": true}));
        assert_eq!(all[2], json!({"at": "2026-12-25T19:41:00Z", "backup_sha256": null, "malformed": true}));
        for e in &all[3..] {
            assert_eq!(e, &json!({"at": null, "backup_sha256": null, "malformed": true}));
        }
    }
    assert_eq!(site.count("SELECT count(*) FROM alerts WHERE message LIKE '%0123%'").await, 0);
    let checked = site.program(&["verify-audit"], &[]).await;
    assert!(checked.0, "{}", checked.1);
}

#[tokio::test]
async fn many_failed_sign_ins_count_over_any_quarter_of_an_hour() {
    let site = Site::new().await;
    let root = site.setup().await;
    // Twenty within 15 minutes, the last a minute ago: the first ones no longer lie in the last 15 minutes.
    let burst = |last: i64| {
        format!(
            "DELETE FROM audit_log WHERE action = 'sign_in.failed';
             INSERT INTO audit_log (chain, seq, actor, action, detail, at_ms, prev_hash, body_hash, entry_hash)
             SELECT '00000000-0000-0000-0000-000000000000', 100000 + n, 'system', 'sign_in.failed', '{{}}',
                    extract(epoch FROM now())::bigint * 1000 - {last} - (20 - n) * 47000, '', '', '' FROM generate_series(1, 20) n"
        )
    };
    site.tamper(&burst(60_000)).await;
    evaluate(&site).await;
    assert_eq!(open(&root, "sign_in_failures").await.len(), 1);
    site.tamper(&burst(240_000)).await;
    evaluate(&site).await;
    assert!(open(&root, "sign_in_failures").await.is_empty());
}
