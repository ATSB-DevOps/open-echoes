//! The database keeps departments apart by itself, and nobody learns who has an account here.

use crate::common::*;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection};

/// Tables without row-level security, and why. CONTRACT names the same ones. A new table has to have a policy or stand here.
const OPEN: &[(&str, &str)] = &[
    ("users", "accounts belong to the installation"),
    ("sessions", "found by the hash of a token before anything is known about the person"),
    ("user_links", "the same"),
    ("auth_tickets", "the same"),
    ("known_devices", "the same"),
    ("service_keys", "the same"),
    ("oidc_flows", "the same"),
    ("oidc_logouts", "the same"),
    ("departments", "names, rules and wrapped keys: read to know which departments there are"),
    ("settings", "rules of the installation, secrets sealed"),
    ("mail_changes", "who changed the mail settings"),
    ("mail_outbox", "sealed messages to people"),
    ("blob_purges", "ids of files that are to be removed"),
    ("backup_holds", "when a backup runs"),
    ("idempotency_keys", "found by person and key"),
    ("worker_heartbeats", "no data of departments"),
];

async fn scope(conn: &mut PgConnection, departments: &str, person: &str) {
    sqlx::query("SELECT set_config('app.departments', $1, true), set_config('app.person', $2, true)")
        .bind(departments)
        .bind(person)
        .execute(conn)
        .await
        .unwrap();
}
/// Rows that a statement touched. Refused by a privilege counts as none.
async fn touched(conn: &mut PgConnection, sql: String) -> u64 {
    let mut inner = conn.begin().await.unwrap();
    let done = sqlx::raw_sql(AssertSqlSafe(sql.clone())).execute(&mut *inner).await;
    inner.rollback().await.unwrap();
    match done {
        Ok(r) => r.rows_affected(),
        Err(e) => {
            let code = e.as_database_error().and_then(|e| e.code()).unwrap_or_default().into_owned();
            assert_eq!(code, "42501", "{sql}: {e}");
            0
        }
    }
}

/// A migration that forgets a part of the protection is noticed at the start, not when somebody misses something.
#[tokio::test]
async fn echoes_does_not_start_with_a_table_that_lacks_a_policy() {
    let site = Site::new().await;
    let start = async || echoes_api::db::connect(&site.state.cfg.database_url).await.map(drop).map_err(|e| e.to_string());
    start().await.unwrap();
    let steps = [
        ("CREATE TABLE forgotten (id uuid, department_id uuid)", Some("forgotten (not enabled and forced)")),
        ("ALTER TABLE forgotten ENABLE ROW LEVEL SECURITY", Some("forgotten (not enabled and forced)")),
        ("ALTER TABLE forgotten FORCE ROW LEVEL SECURITY", Some("forgotten (no policy)")),
        ("CREATE POLICY other ON forgotten TO postgres USING (true)", Some("forgotten (no policy)")),
        ("CREATE POLICY own ON forgotten USING (department_id IS NULL)", None),
        // Nor one of the tables that hold rows of departments under another name.
        ("ALTER TABLE forgotten DROP COLUMN department_id CASCADE", Some("forgotten (no policy)")),
    ];
    for (sql, wanted) in steps {
        site.sql(sql).await;
        match wanted {
            Some(said) => assert!(start().await.unwrap_err().ends_with(said), "{sql}"),
            None => start().await.unwrap(),
        }
    }
}

#[tokio::test]
async fn every_table_with_data_of_departments_is_closed_to_the_others() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let tables: Vec<(String, bool)> = sqlx::query_as(
        "SELECT c.relname::text, c.relrowsecurity AND c.relforcerowsecurity AND EXISTS (SELECT 1 FROM pg_policy p WHERE p.polrelid = c.oid) FROM pg_class c
         WHERE c.relkind IN ('r', 'p') AND c.relnamespace = 'public'::regnamespace AND c.relname NOT LIKE '\\_sqlx%' ORDER BY 1",
    )
    .fetch_all(&site.db)
    .await
    .unwrap();
    let has = async |table: &str, column: &str| {
        let sql = format!("SELECT count(*) FROM information_schema.columns WHERE table_name = '{table}' AND column_name = '{column}'");
        site.count(&sql).await > 0
    };
    for (name, closed) in &tables {
        let open = OPEN.iter().any(|(t, _)| t == name);
        assert_ne!(*closed, open, "{name}: a table has a forced policy, or stands in the list with its reason");
        if open {
            assert!(!has(name, "department_id").await && !has(name, "item_id").await, "{name} holds data of departments");
        }
    }
    for (name, _) in OPEN {
        assert!(tables.iter().any(|(t, _)| t == name), "{name} is gone");
    }

    // One row of Alpha in each of them, whatever the rules between tables say.
    let mut all = site.db.acquire().await.unwrap();
    sqlx::raw_sql("SET session_replication_role = replica").execute(&mut *all).await.unwrap();
    let mut mine = vec![];
    for (name, _) in tables.iter().filter(|t| t.1) {
        if !has(name, "department_id").await {
            assert_eq!(name, "system_events", "{name} has a policy without a department");
            continue;
        }
        let checks: Vec<String> = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT conname::text FROM pg_constraint WHERE conrelid = '{name}'::regclass AND contype = 'c'"
        )))
        .fetch_all(&mut *all)
        .await
        .unwrap();
        for c in checks {
            sqlx::raw_sql(AssertSqlSafe(format!("ALTER TABLE {name} DROP CONSTRAINT \"{c}\""))).execute(&mut *all).await.unwrap();
        }
        let columns: Vec<(String, String)> = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT attname::text, format_type(atttypid, NULL) FROM pg_attribute WHERE attrelid = '{name}'::regclass AND attnum > 0
               AND NOT attisdropped AND attnotnull AND NOT atthasdef AND attidentity = '' AND attname <> 'department_id'"
        )))
        .fetch_all(&mut *all)
        .await
        .unwrap();
        let value = |kind: &str| match kind {
            "uuid" => "gen_random_uuid()",
            "bytea" => "'x'::bytea",
            "jsonb" | "json" => "'{}'",
            "boolean" => "false",
            k if k.starts_with("timestamp") || k == "date" => "now()",
            k if k.ends_with("[]") => "'{}'",
            k if k == "text" || k.starts_with("character") => "'x'",
            _ => "1",
        };
        let names: Vec<String> = columns.iter().map(|c| format!("\"{}\"", c.0)).collect();
        let values: Vec<&str> = columns.iter().map(|c| value(&c.1)).collect();
        let comma = if names.is_empty() { "" } else { ", " };
        let sql = format!(
            "INSERT INTO {name} (department_id{comma}{}) VALUES ('{}'{comma}{})",
            names.join(", "),
            a.department,
            values.join(", ")
        );
        sqlx::raw_sql(AssertSqlSafe(sql.clone())).execute(&mut *all).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
        mine.push(name.clone());
    }
    assert!(mine.len() >= 38, "{mine:?}");

    let mut conn = PgConnection::connect(&site.app_url).await.unwrap();
    let nobody = uuid::Uuid::new_v4().to_string();
    for table in &mine {
        let of_alpha = format!("department_id = '{}'", a.department);
        let mut tx = conn.begin().await.unwrap();
        // Forgotten altogether, for another department, and in a transaction that reads the access of somebody else.
        for (departments, person) in
            [("", ""), (b.department.as_str(), ""), (b.department.as_str(), nobody.as_str()), ("", b.admin.id.as_str())]
        {
            scope(&mut tx, departments, person).await;
            let seen: i64 = sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*) FROM {table} WHERE {of_alpha}")))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
            assert_eq!(seen, 0, "{table} shows rows of another department");
            // Without a condition of its own, as a mistake would have it.
            assert_eq!(
                touched(&mut tx, format!("UPDATE {table} SET department_id = '{}' WHERE {of_alpha}", b.department)).await,
                0,
                "{table}"
            );
            assert_eq!(touched(&mut tx, format!("DELETE FROM {table} WHERE {of_alpha}")).await, 0, "{table}");
        }
        // Its own rows are there, and cannot be handed to another department.
        scope(&mut tx, &a.department, "").await;
        let own: i64 = sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*) FROM {table}"))).fetch_one(&mut *tx).await.unwrap();
        assert!(own > 0, "{table}");
        assert_eq!(touched(&mut tx, format!("UPDATE {table} SET department_id = '{}'", b.department)).await, 0, "{table}");
        tx.rollback().await.unwrap();
    }
    // Who reads the access of a person sees that person's and may change nothing.
    let mut tx = conn.begin().await.unwrap();
    scope(&mut tx, "", &a.operator.id).await;
    let seen: Vec<String> = sqlx::query_scalar("SELECT user_id::text FROM grants").fetch_all(&mut *tx).await.unwrap();
    assert!(!seen.is_empty() && seen.iter().all(|u| *u == a.operator.id), "{seen:?}");
    assert_eq!(touched(&mut tx, "UPDATE grants SET role = 'admin'".into()).await, 0);
    let give = format!(
        "INSERT INTO grants (id, user_id, scope, department_id, role) VALUES (gen_random_uuid(), '{}', 'department', '{}', 'admin')",
        a.operator.id, b.department
    );
    assert_eq!(touched(&mut tx, give).await, 0);
}

fn addresses(v: &Value) -> Vec<&str> {
    let mut all: Vec<&str> = v["items"].as_array().unwrap().iter().filter_map(|u| u["email"].as_str()).collect();
    all.sort();
    all
}

#[tokio::test]
async fn a_department_sees_its_own_people_only() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let guest = site.person(&root, "guest").await;
    let all = root.get("/users").await.ok();
    assert!(all["items"].as_array().unwrap().len() >= 8);
    let mut own = vec![a.admin.email.as_str(), &a.operator.email, &a.viewer.email];
    let seen = a.admin.get("/users").await.ok();
    for email in &own {
        assert!(addresses(&seen).contains(email), "{email}");
    }
    for other in [&b.admin.email, &b.operator.email, &b.viewer.email, &guest.email, &root.email] {
        assert!(!addresses(&seen).contains(&other.as_str()), "{other}");
    }
    // Somebody with access to one workspace belongs to it, and an administrator of that workspace sees no more than that:
    // the names of the department, and the addresses of those who have access to the workspace.
    a.admin.post("/grants", json!({"user_id": guest.id, "scope": "workspace", "scope_id": a.workspace, "role": "admin"})).await.ok();
    own.push(&guest.email);
    let seen = guest.get("/users").await.ok();
    // Whoever made the workspace has access to it.
    assert_eq!(addresses(&seen), [a.admin.email.as_str(), &guest.email]);
    let names: Vec<&str> = seen["items"].as_array().unwrap().iter().map(|u| u["display_name"].as_str().unwrap()).collect();
    for person in own {
        assert!(names.contains(&person.split_once('@').unwrap().0), "{person}: {names:?}");
    }
    assert!(!names.contains(&"admin-beta"), "{names:?}");
}

/// Whoever works with the people of a department needs their names. Their addresses are for those who give access.
#[tokio::test]
async fn addresses_are_for_those_who_give_access() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let (runner, helper) = (site.person(&root, "runner").await, site.person(&root, "helper").await);
    let (watcher, chief) = (site.person(&root, "watcher").await, site.person(&root, "chief").await);
    for (who, role) in [(&runner, "admin"), (&helper, "operator")] {
        a.admin.post("/grants", json!({"user_id": who.id, "scope": "workspace", "scope_id": a.workspace, "role": role})).await.ok();
    }
    for (who, role) in [(&watcher, "viewer"), (&chief, "admin")] {
        root.post("/grants", json!({"user_id": who.id, "scope": "platform", "role": role})).await.ok();
    }
    a.admin
        .post("/grants", json!({"email": "x@echoes.test", "scope": "department", "scope_id": a.department, "role": "viewer"}))
        .await
        .ok();
    a.admin.post("/grants", json!({"email": "x@echoes.test", "scope": "workspace", "scope_id": a.workspace, "role": "viewer"})).await.ok();
    let (of_department, of_workspace) =
        (format!("/grants?scope=department&id={}", a.department), format!("/grants?scope=workspace&id={}", a.workspace));
    // Who asks, about what, and whether they give access there.
    for (who, path, gives) in [
        (&a.operator, &of_department, false),
        (&runner, &of_department, false),
        (&watcher, &of_department, false),
        (&a.admin, &of_department, true),
        (&chief, &of_department, true),
        (&a.operator, &of_workspace, false),
        (&helper, &of_workspace, false),
        (&runner, &of_workspace, true),
        (&a.admin, &of_workspace, true),
        (&watcher, &"/grants?scope=platform".to_owned(), false),
        (&chief, &"/grants?scope=platform".to_owned(), true),
    ] {
        let v = who.get(path).await.ok();
        let mut others = 0;
        for g in v["items"].as_array().unwrap() {
            if g["pending"] == true {
                assert!(gives && g["user"]["email"] == "x@echoes.test", "{} {path}: {g}", who.email);
                continue;
            }
            assert!(g["user"]["display_name"].is_string() && g["user"]["service"] == false, "{g}");
            let own = g["user"]["id"] == who.id.as_str();
            others += i32::from(!own);
            assert_eq!(g["user"]["email"].is_string(), gives || own, "{} {path}: {g}", who.email);
            assert_eq!(g["user"]["email_unverified"], if gives || own { json!(false) } else { Value::Null }, "{} {path}: {g}", who.email);
        }
        assert!(others > 0, "{} {path}: {v}", who.email);
        assert_eq!(v.to_string().contains("x@echoes.test"), gives && !path.contains("platform"), "{} {path}", who.email);
    }
    let seen = watcher.get("/users").await.ok();
    assert_eq!(addresses(&seen), [watcher.email.as_str()], "a viewer of the platform gives no access");
    assert!(addresses(&chief.get("/users").await.ok()).len() >= 8);
    // The review of access.
    let review = async |who: &Person| {
        who.post("/reports/access_review/run", json!({"department_id": a.department, "format": "csv"})).await.ok();
        let run = who.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
        String::from_utf8(who.get(&format!("/reports/runs/{run}/file")).await.body.to_vec()).unwrap()
    };
    let (mine, theirs) = (review(&a.operator).await, review(&a.admin).await);
    assert!(mine.contains("viewer-alpha") && !mine.contains("@echoes.test") && !mine.contains("E-mail"), "{mine}");
    assert!(theirs.contains("viewer-alpha@echoes.test"), "{theirs}");
}

/// Whoever saw the invitation of somebody else could have opened the account. What is offered to its address waits.
#[tokio::test]
async fn an_offer_waits_when_somebody_else_has_seen_the_invitation() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let second = site.admin_of(&root, &a, "second").await;
    let lee = site.person(&root, "lee").await;
    site.sql(&format!("UPDATE users SET invite_seen_by = '{}' WHERE id = '{}'", root.id, lee.id)).await;
    let offer = |scope: &str, id: &str| json!({"email": lee.email, "scope": scope, "scope_id": id, "role": "operator"});
    let first = a.admin.post("/grants", offer("department", &a.department)).await.ok();
    let other = a.admin.post("/grants", offer("workspace", &a.workspace)).await.ok();
    assert_eq!((&first["waits"], &first["user"]["invite_seen_by"]), (&Value::Null, &Value::Null), "nothing is said about the account");
    let path = format!("/grants/{}/confirm", first["id"].as_str().unwrap());
    a.admin.post(&path, json!({})).await.refused(409, "offer_not_waiting");
    // However often the person signs in, and with whatever password.
    for _ in 0..2 {
        let again = site.sign_in(&lee.email, PASSWORD).await;
        assert_eq!(again.get("/me").await.ok()["grants"], json!([]));
    }
    let v = a.admin.get(&format!("/grants?scope=department&id={}", a.department)).await.ok();
    let g = v["items"].as_array().unwrap().iter().find(|g| g["pending"] == true).unwrap().clone();
    assert_eq!(
        (&g["waits"], &g["user"]["invite_seen_by"]["name"], &g["user"]["id"]),
        (&json!("invitation_seen"), &json!("Root"), &Value::Null)
    );
    // Those who may not give this access may not confirm it either.
    b.admin.post(&path, json!({})).await.refused(404, "not_found");
    a.operator.post(&path, json!({})).await.refused(403, "forbidden");
    root.post(&path, json!({})).await.refused(404, "not_found");
    // Another administrator of the department may.
    let grant = second.post(&path, json!({})).await.ok();
    assert_eq!(
        (&grant["user"]["id"], &grant["role"], &grant["scope"]),
        (&json!(lee.id), &json!("operator"), &json!("department")),
        "{grant}"
    );
    second.post(&path, json!({})).await.refused(404, "not_found");
    let mine = lee.get("/me").await.ok()["grants"].clone();
    assert_eq!(mine.as_array().unwrap().len(), 1, "at once, and only what was confirmed: {mine}");
    // A new password through a link that went to the address settles it for the other one.
    site.sql(&format!("UPDATE users SET invite_seen_by = NULL WHERE id = '{}'", lee.id)).await;
    let again = site.sign_in(&lee.email, PASSWORD).await;
    assert_eq!(again.get("/me").await.ok()["grants"].as_array().unwrap().len(), 2);
    a.admin.post(&format!("/grants/{}/confirm", other["id"].as_str().unwrap()), json!({})).await.refused(404, "not_found");
    let log = |action: &str| format!("SELECT count(*) FROM audit_log WHERE chain = '{}' AND action = '{action}'", a.department);
    assert_eq!(site.count(&log("grant.offer_waits")).await, 2, "once for each offer");
    assert_eq!(site.count(&log("grant.offer_confirmed")).await, 1);
    let by = site.text("SELECT actor || ' ' || detail FROM audit_log WHERE action = 'grant.offer_confirmed'").await;
    for id in [&second.id, &a.admin.id, &root.id, &lee.id] {
        assert!(by.contains(id.as_str()), "who confirmed, who offered, who had seen it, whose account: {by}");
    }
    let given = site.text(&format!("SELECT created_by::text FROM grants WHERE user_id = '{}' AND scope = 'department'", lee.id)).await;
    assert_eq!(given, second.id);
    // Whoever offered it has to be able to give it, also while it waits.
    let pat = site.person(&root, "pat").await;
    site.sql(&format!("UPDATE users SET invite_seen_by = '{}' WHERE id = '{}'", root.id, pat.id)).await;
    a.admin.post("/grants", json!({"email": pat.email, "scope": "department", "scope_id": a.department, "role": "viewer"})).await.ok();
    site.sign_in(&pat.email, PASSWORD).await;
    site.sql(&format!("DELETE FROM grants WHERE user_id = '{}'", a.admin.id)).await;
    site.sign_in(&pat.email, PASSWORD).await;
    assert_eq!(site.count(&log("grant.offer_lapsed")).await, 1);
}

#[tokio::test]
async fn a_department_is_not_told_who_has_an_account() {
    let site = Site::new().await;
    let root = site.setup().await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let grant = |email: &str, role: &str| json!({"email": email, "scope": "department", "scope_id": a.department, "role": role});
    let offer = async |email: &str| {
        let mut v = a.admin.post("/grants", grant(email, "operator")).await.ok();
        assert_eq!((v["user"]["email"].take(), v["pending"].clone()), (json!(email), json!(true)));
        for own in ["id", "created_at", "expires_at"] {
            assert!(v[own].take().is_string(), "{own}");
        }
        v
    };
    site.sql(&format!("UPDATE users SET disabled = true WHERE id = '{}'", b.viewer.id)).await;
    // Nobody, somebody of another department, somebody whose account is blocked, the platform administrator.
    let first = offer("nobody@echoes.test").await;
    for email in [&b.operator.email, &b.viewer.email, &root.email] {
        assert_eq!(offer(email).await, first, "{email}");
    }
    let list = async || {
        let v = a.admin.get(&format!("/grants?scope=department&id={}", a.department)).await.ok();
        v["items"].as_array().unwrap().iter().filter(|g| g["pending"] == true).cloned().collect::<Vec<_>>()
    };
    assert_eq!(list().await.len(), 4);
    assert_eq!(b.operator.get("/me").await.ok()["grants"].as_array().unwrap().len(), 1, "not before the next sign-in");
    // Another department sees nothing of it and cannot take it back.
    let id = list().await.iter().find(|g| g["user"]["email"] == "nobody@echoes.test").unwrap()["id"].as_str().unwrap().to_owned();
    b.admin.delete(&format!("/grants/{id}")).await.refused(404, "not_found");
    a.viewer.delete(&format!("/grants/{id}")).await.refused(403, "forbidden");
    // The person signs in, and has it. An offer that was replaced or taken back gives nothing.
    a.admin.post("/grants", grant(&b.operator.email, "viewer")).await.ok();
    let again = site.sign_in(&b.operator.email, PASSWORD).await;
    let mine = again.get("/me").await.ok();
    let there: Vec<&Value> = mine["grants"].as_array().unwrap().iter().filter(|g| g["department_id"] == a.department.as_str()).collect();
    assert!(there.len() == 1 && there[0]["role"] == "viewer", "{mine}");
    assert_eq!(a.admin.delete(&format!("/grants/{id}")).await.status, 204);
    let late = site.person(&root, "nobody").await;
    assert_eq!(late.get("/me").await.ok()["grants"], json!([]));
    // Both logs of the matter are the department's, and neither names the address.
    let log = site
        .text(&format!(
            "SELECT string_agg(action || detail, ' ' ORDER BY seq) FROM audit_log WHERE chain = '{}' AND action LIKE 'grant.%'",
            a.department
        ))
        .await;
    assert!(
        log.contains("grant.offered") && log.contains("grant.offer_withdrawn") && log.contains("offer_id") && !log.contains("@echoes.test"),
        "{log}"
    );
    // Whoever offered it has to be able to give it when it is taken.
    let pat = site.person(&root, "pat").await;
    a.admin.post("/grants", grant(&pat.email, "admin")).await.ok();
    site.sql(&format!("DELETE FROM grants WHERE user_id = '{}'", a.admin.id)).await;
    assert_eq!(site.sign_in(&pat.email, PASSWORD).await.get("/me").await.ok()["grants"], json!([]));
    // Asking for many addresses is slowed down, as other lookups are.
    let (c, _) = (site.office(&root, "Gamma").await, ());
    let mut last = 200;
    for n in 0..25 {
        let body = json!({"email": format!("p{n}@echoes.test"), "scope": "department", "scope_id": c.department, "role": "viewer"});
        last = c.admin.post("/grants", body).await.status;
    }
    assert_eq!(last, 429);
}
