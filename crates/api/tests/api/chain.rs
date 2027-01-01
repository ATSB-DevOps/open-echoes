//! The end of an audit chain: what is missing there leaves no wrong hash behind, and must be found all the same.

use crate::common::*;
use echoes_api::{audit, background, measures};
use serde_json::{Value, json};

struct Chain {
    site: Site,
    root: Person,
    a: Office,
}
impl Chain {
    async fn new() -> Self {
        let site = Site::new().await;
        let root = site.setup().await;
        let a = site.office(&root, "Alpha").await;
        site.recording(&a.operator, &a.workspace, "One", "internal").await;
        Self { site, root, a }
    }
    async fn verify(&self) -> Value {
        self.a.admin.get(&format!("/audit/verify?department_id={}", self.a.department)).await.ok()
    }
    async fn checkpoint(&self) {
        self.a.admin.post("/audit/checkpoint", json!({"department_id": self.a.department})).await.ok();
    }
    fn own(&self) -> String {
        format!("chain = '{}'", self.a.department)
    }
    async fn head(&self) -> i64 {
        self.site.count(&format!("SELECT max(seq) FROM audit_log WHERE {}", self.own())).await
    }
}

#[tokio::test]
async fn entries_after_the_last_checkpoint_cannot_be_cut_off() {
    let c = Chain::new().await;
    c.checkpoint().await;
    let signed = c.head().await;
    c.a.operator.post("/workspaces", json!({"department_id": c.a.department, "name": "Later", "kind": "case"})).await.ok();
    assert!(c.head().await > signed);
    assert_eq!(c.verify().await["valid"], true);
    c.site.tamper(&format!("DELETE FROM audit_log WHERE {} AND seq > {signed}", c.own())).await;
    let v = c.verify().await;
    assert_eq!((v["valid"].clone(), v["problem"].as_str()), (json!(false), Some("shortened")), "{v}");
    // New entries continue the shorter chain without a wrong hash. The gap stays on record.
    c.a.operator.post("/workspaces", json!({"department_id": c.a.department, "name": "Later still", "kind": "case"})).await.ok();
    c.a.operator.post("/workspaces", json!({"department_id": c.a.department, "name": "And later", "kind": "case"})).await.ok();
    c.checkpoint().await;
    assert_eq!(c.verify().await["problem"], "shortened");
}

#[tokio::test]
async fn removing_checkpoints_is_found() {
    let c = Chain::new().await;
    c.checkpoint().await;
    c.checkpoint().await;
    c.checkpoint().await;
    assert_eq!(c.verify().await["checkpoints"], 3);
    c.site.sql("CREATE TABLE saved AS SELECT * FROM audit_checkpoints").await;
    for (gone, left) in [
        ("true", 0),
        ("seq = (SELECT max(seq) FROM audit_checkpoints c WHERE c.chain = p.chain)", 2),
        ("seq = (SELECT min(seq) FROM audit_checkpoints c WHERE c.chain = p.chain)", 2),
    ] {
        c.site.tamper(&format!("DELETE FROM audit_checkpoints p WHERE {} AND {gone}", c.own())).await;
        let v = c.verify().await;
        assert_eq!(
            (v["valid"].clone(), v["checkpoints"].as_i64(), v["problem"].as_str()),
            (json!(false), Some(left), Some("checkpoint_missing")),
            "{gone}"
        );
        c.site
            .tamper(&format!("DELETE FROM audit_checkpoints WHERE {0} OR true; INSERT INTO audit_checkpoints SELECT * FROM saved", c.own()))
            .await;
        assert_eq!(c.verify().await["valid"], true);
    }
    // The next checkpoint does not close the gap.
    c.site.tamper(&format!("DELETE FROM audit_checkpoints WHERE {}", c.own())).await;
    c.checkpoint().await;
    assert_eq!(c.verify().await["problem"], "checkpoint_missing");
}

#[tokio::test]
async fn one_failing_chain_does_not_stop_the_others() {
    let c = Chain::new().await;
    let b = c.site.office(&c.root, "Beta").await;
    let old = "UPDATE settings SET value = jsonb_set(value, '{checked_at}', '\"2020-01-01T00:00:00Z\"') WHERE key LIKE 'chain:%'";
    background::seal_chains(&c.site.state).await.unwrap();
    c.site.sql(old).await;
    c.site
        .sql(&format!(
            "CREATE FUNCTION broken() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF to_jsonb(NEW)::text LIKE '%{}%' THEN RAISE EXCEPTION 'disk error'; END IF; RETURN NEW; END $$;
             CREATE TRIGGER broken BEFORE INSERT OR UPDATE ON settings FOR EACH ROW EXECUTE FUNCTION broken();
             CREATE TRIGGER broken BEFORE INSERT ON audit_checkpoints FOR EACH ROW EXECUTE FUNCTION broken()",
            c.a.department
        ))
        .await;
    c.a.admin.post("/workspaces", json!({"department_id": c.a.department, "name": "x", "kind": "case"})).await.ok();
    b.admin.post("/workspaces", json!({"department_id": b.department, "name": "x", "kind": "case"})).await.ok();
    let points = format!("SELECT count(*) FROM audit_checkpoints WHERE chain = '{}'", b.department);
    let before = c.site.count(&points).await;
    let _ = background::seal_chains(&c.site.state).await;
    assert_eq!(c.site.count(&points).await, before + 1, "Beta was still signed");
    let fresh =
        "SELECT count(*) FROM settings WHERE key LIKE 'chain:%' AND (value->>'checked_at')::timestamptz > now() - interval '1 minute'";
    assert_eq!(c.site.count(fresh).await, 2, "Beta and the platform were still checked");
    // The old result of the chain that could not be checked does not pass for a current one.
    measures::alerts::evaluate(&c.site.state).await.unwrap();
    let kinds = |v: Value| v["items"].as_array().unwrap().iter().map(|x| x["kind"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert!(kinds(c.a.admin.get("/alerts").await.ok()).contains(&"chain_unchecked".to_owned()));
    assert!(!kinds(b.admin.get("/alerts").await.ok()).contains(&"chain_unchecked".to_owned()));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(c.site.count("SELECT count(*) FROM system_events WHERE event = 'chain_failed'").await >= 1);
}

/// Makes a chain two hours older, whole in itself. Whoever can write this cannot sign it.
async fn age(c: &Chain, own: &str) {
    write_again(&c.site, own, |r| r.at_ms -= 2 * 3_600_000).await;
}
/// All hashes of a chain anew, after a change of its entries.
pub async fn write_again(site: &Site, own: &str, change: impl Fn(&mut audit::Row)) {
    let mut rows: Vec<audit::Row> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT * FROM audit_log WHERE {own} ORDER BY seq"))).fetch_all(&site.db).await.unwrap();
    let mut prev = audit::GENESIS.to_owned();
    for r in &mut rows {
        change(r);
        r.body_hash = r.compute_body_hash();
        r.prev_hash = prev;
        r.entry_hash = audit::entry_hash(r.seq, &r.prev_hash, &r.body_hash);
        prev = r.entry_hash.clone();
        let set =
            format!("at_ms = {}, body_hash = '{}', prev_hash = '{}', entry_hash = '{}'", r.at_ms, r.body_hash, r.prev_hash, r.entry_hash);
        site.tamper(&format!("UPDATE audit_log SET {set} WHERE {own} AND seq = {}", r.seq)).await;
    }
    site.tamper(&format!("UPDATE audit_marks SET head_hash = '{prev}' WHERE {own}")).await;
}
const PLATFORM: &str = "chain = '00000000-0000-0000-0000-000000000000'";
async fn platform(c: &Chain) -> Value {
    c.root.get("/audit/verify?platform=true").await.ok()
}
async fn alarms(c: &Chain) -> i64 {
    c.site.count("SELECT count(*) FROM alerts WHERE kind = 'chain_broken'").await
}

/// After a restore: a department was made between the last checkpoint and the backup.
#[tokio::test]
async fn a_chain_that_nobody_has_signed_yet_is_not_broken() {
    let c = Chain::new().await;
    age(&c, &c.own()).await;
    let v = c.verify().await;
    assert_eq!((&v["valid"], &v["checkpoints"], &v["problem"]), (&json!(true), &json!(0), &Value::Null), "{v}");
    background::check_chains(&c.site.state).await.unwrap();
    assert_eq!(alarms(&c).await, 0);
    // Nothing would remember that the platform's own chain had been signed.
    age(&c, PLATFORM).await;
    let v = platform(&c).await;
    assert_eq!((&v["valid"], v["problem"].as_str()), (&json!(false), Some("no_checkpoint")), "{v}");
    // At the start everything is signed before it is looked at.
    c.site.sql("DELETE FROM alerts").await;
    background::start(&c.site.state);
    let checked = "SELECT count(*) FROM settings WHERE key LIKE 'chain:%' AND value->>'valid' = 'true'";
    for _ in 0..50 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if c.site.count(checked).await == 2 {
            break;
        }
    }
    assert_eq!((c.site.count(checked).await, alarms(&c).await), (2, 0));
    assert_eq!((&c.verify().await["checkpoints"], &platform(&c).await["valid"]), (&json!(1), &json!(true)));
}

/// Somebody who also lowers the mark makes a chain look as if nobody had ever signed it.
#[tokio::test]
async fn checkpoints_that_went_with_their_mark_are_missed() {
    let c = Chain::new().await;
    for _ in 0..3 {
        c.a.admin.post("/workspaces", json!({"department_id": c.a.department, "name": "x", "kind": "case"})).await.ok();
        background::seal_chains(&c.site.state).await.unwrap();
    }
    let hide = async |own: &str| {
        c.site.tamper(&format!("DELETE FROM audit_checkpoints WHERE {own}")).await;
        c.site.tamper(&format!("UPDATE audit_marks SET checkpoints = 0 WHERE {own}")).await;
    };
    hide(&c.own()).await;
    assert_eq!(c.verify().await["problem"], "checkpoint_missing", "the platform chain has them");
    // Signing goes on by itself and starts from one. That does not cover it up.
    c.a.admin.post("/workspaces", json!({"department_id": c.a.department, "name": "y", "kind": "case"})).await.ok();
    background::seal_chains(&c.site.state).await.unwrap();
    let v = c.verify().await;
    assert_eq!((v["checkpoints"].as_i64(), v["problem"].as_str()), (Some(1), Some("checkpoint_missing")));
    assert_eq!(alarms(&c).await, 1);
    // The platform chain says how many it had itself.
    assert_eq!(platform(&c).await["valid"], true);
    hide(PLATFORM).await;
    background::seal(&c.site.state).await.unwrap();
    assert_eq!(platform(&c).await["problem"], "checkpoint_missing");
}

/// Only the newest one, with the mark lowered by one: the next would get its number and nobody would miss it.
#[tokio::test]
async fn a_newest_checkpoint_that_was_replaced_is_missed() {
    let c = Chain::new().await;
    let work = async || {
        c.a.admin.post("/workspaces", json!({"department_id": c.a.department, "name": "x", "kind": "case"})).await.ok();
    };
    let drop_newest = async |own: &str| {
        c.site
            .tamper(&format!("DELETE FROM audit_checkpoints WHERE {own} AND seq = (SELECT max(seq) FROM audit_checkpoints WHERE {own})"))
            .await;
        c.site.tamper(&format!("UPDATE audit_marks SET checkpoints = checkpoints - 1 WHERE {own}")).await;
    };
    for _ in 0..3 {
        work().await;
        background::seal_chains(&c.site.state).await.unwrap();
    }
    assert_eq!((c.verify().await["valid"].as_bool(), platform(&c).await["valid"].as_bool(), alarms(&c).await), (Some(true), Some(true), 0));
    drop_newest(&c.own()).await;
    // Signing alone, which comes more often than the check, already tells.
    work().await;
    background::seal(&c.site.state).await.unwrap();
    assert_eq!(alarms(&c).await, 1);
    // It is not covered up by the new one, nor by those after it.
    for _ in 0..2 {
        let v = c.verify().await;
        assert_eq!((&v["valid"], &v["problem"]), (&json!(false), &json!("checkpoint_missing")), "{v}");
        work().await;
        background::seal_chains(&c.site.state).await.unwrap();
    }
    // The platform's own, once an entry about a department has named it.
    assert_eq!(platform(&c).await["valid"], true);
    work().await;
    c.checkpoint().await;
    let named = "SELECT coalesce(max((detail::json->>'platform_checkpoints')::bigint), 0) FROM audit_log WHERE action = 'audit.sealed'";
    let there = format!("SELECT count(*) FROM audit_checkpoints WHERE {PLATFORM}");
    work().await;
    let mut tx = echoes_api::db::Tx::system(&c.site.state).await.unwrap();
    tx.checkpoint(Some(c.a.department.parse().unwrap())).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(c.site.count(named).await, c.site.count(&there).await);
    drop_newest(PLATFORM).await;
    background::seal(&c.site.state).await.unwrap();
    let v = platform(&c).await;
    assert_eq!((&v["valid"], &v["problem"]), (&json!(false), &json!("checkpoint_missing")), "{v}");
}

/// An administrator who signs by hand does not cover it up either.
#[tokio::test]
async fn signing_by_hand_covers_nothing_up() {
    let c = Chain::new().await;
    background::seal_chains(&c.site.state).await.unwrap();
    c.site.tamper(&format!("DELETE FROM audit_checkpoints WHERE {}", c.own())).await;
    c.site.tamper(&format!("UPDATE audit_marks SET checkpoints = 0 WHERE {}", c.own())).await;
    c.checkpoint().await;
    let v = c.verify().await;
    assert_eq!((v["checkpoints"].as_i64(), v["problem"].as_str()), (Some(1), Some("checkpoint_missing")), "{v}");
}
// The tests below use functions that came with the fixes.

/// Someone who also lowers the mark and removes the checkpoints still has to answer to the platform chain, and
/// someone who rewrites that one to a copy kept elsewhere.
#[tokio::test]
async fn the_platform_chain_and_a_saved_copy_remember_the_end() {
    let c = Chain::new().await;
    c.checkpoint().await;
    let first = c.head().await;
    c.site.recording(&c.a.operator, &c.a.workspace, "Two", "internal").await;
    c.checkpoint().await;
    background::seal_chains(&c.site.state).await.unwrap();
    let own = format!("/audit/heads?department_id={}", c.a.department);
    let mine = c.a.admin.get(&own).await;
    assert_eq!(mine.header("content-disposition"), "attachment; filename=\"audit-heads.json\"");
    assert_eq!(mine.ok()["chains"].as_array().unwrap().len(), 1);
    c.a.admin.get("/audit/heads?platform=true").await.refused(403, "forbidden");
    let saved = c.root.get("/audit/heads?platform=true").await.ok();
    assert_eq!(saved["chains"].as_array().unwrap().len(), 2, "the platform's own head and Alpha's");
    c.root.get(&own).await.refused(404, "not_found");
    let file = c.site.dir.path().join("heads.json");
    let path = file.to_str().unwrap();
    std::fs::write(&file, saved.to_string()).unwrap();
    let (fine, said) = c.site.program(&["verify-audit", "--against", path], &[]).await;
    assert!(fine, "{said}");
    let mut forged = saved.clone();
    forged["chains"][0]["entries"] = 1.into();
    std::fs::write(&file, forged.to_string()).unwrap();
    assert!(!c.site.program(&["verify-audit", "--against", path], &[]).await.0, "a changed file is refused");
    std::fs::write(&file, saved.to_string()).unwrap();

    let own = c.own();
    c.site.tamper(&format!("DELETE FROM audit_log WHERE {own} AND seq > {first}")).await;
    c.site.tamper(&format!("DELETE FROM audit_checkpoints WHERE {own} AND seq > {first}")).await;
    let lower = "UPDATE audit_marks m SET entries = (SELECT max(seq) FROM audit_log a WHERE a.chain = m.chain), problem = NULL,
        head_hash = (SELECT entry_hash FROM audit_log a WHERE a.chain = m.chain ORDER BY seq DESC LIMIT 1), checkpoints = (SELECT count(*) FROM audit_checkpoints c WHERE c.chain = m.chain)";
    c.site.tamper(lower).await;
    assert_eq!(c.verify().await["problem"], "shortened");
    // The platform chain is cut to before Alpha's second checkpoint as well. Only the copy is left to tell.
    let cut = "(SELECT min(seq) FROM audit_log a WHERE a.chain = '00000000-0000-0000-0000-000000000000' AND action = 'audit.sealed')";
    c.site.tamper(&format!("DELETE FROM audit_checkpoints WHERE chain = '00000000-0000-0000-0000-000000000000' AND seq > {cut}")).await;
    c.site.tamper(&format!("DELETE FROM audit_log WHERE chain = '00000000-0000-0000-0000-000000000000' AND seq > {cut}")).await;
    c.site.tamper(lower).await;
    assert_eq!(c.verify().await["valid"], true, "nothing inside the database is left to tell");
    let (fine, said) = c.site.program(&["verify-audit", "--against", path], &[]).await;
    assert!(!fine && said.contains("is gone"), "{said}");
}

#[tokio::test]
async fn long_chains_are_checked_in_batches() {
    let c = Chain::new().await;
    let department: uuid::Uuid = c.a.department.parse().unwrap();
    let mut tx = echoes_api::db::Tx::system(&c.site.state).await.unwrap();
    for n in 0..2050 {
        tx.audit(Some(department), "test.entry", ("test", n), json!({"n": n}));
    }
    tx.commit().await.unwrap();
    c.checkpoint().await;
    let v = c.verify().await;
    assert!(v["valid"] == true && v["entries"].as_i64().unwrap() > 2050, "{v}");
    c.site.tamper(&format!("UPDATE audit_log SET detail = '{{}}' WHERE {} AND seq = 2040", c.own())).await;
    let v = c.verify().await;
    assert_eq!((v["broken_at"].as_i64(), v["problem"].as_str()), (Some(2040), Some("entry_changed")));
}

/// A checkpoint holds the department's chain before anything is written to the platform's.
#[tokio::test]
async fn chains_are_locked_in_one_order() {
    let c = Chain::new().await;
    let department: uuid::Uuid = c.a.department.parse().unwrap();
    let mut work = vec![];
    for n in 0..60 {
        let state = c.site.state.clone();
        work.push(tokio::spawn(async move {
            let mut tx = echoes_api::db::Tx::system(&state).await?;
            tx.audit(None, "test.entry", ("test", n), json!({}));
            if n % 2 == 0 {
                tx.checkpoint(Some(department)).await?;
            }
            tx.audit(Some(department), "test.entry", ("test", n), json!({}));
            tx.commit().await
        }));
    }
    for w in work {
        assert!(w.await.unwrap().is_ok(), "two transactions waited for each other");
    }
    assert_eq!(c.verify().await["valid"], true);
}
