//! What an update does to a database with data in it, as the role and under the policies of a real installation (B-30). A
//! statement that finds no rows because row-level security hides them ends without an error, so the rows are counted.

use crate::common::empty_database;
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Connection};

static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");
/// The last change that every installation has.
const BASE: i64 = 14;
/// Rows that a change has to rewrite in the data below: change, table, how many. Each table that a migration after BASE writes
/// to needs a line here, and data in seed() that it finds.
const EXPECTED: [(i64, &str, i64); 5] = [
    // The six built-in templates, and in each of the two departments the one that still has the old closing.
    (15, "templates", 8),
    // In each department the draft and the one in review, not those that were read back, signed or locked.
    (15, "statements", 4),
    // In each department the two files with a mark, not the one without.
    (19, "jobs", 4),
    // In each department all four, one of them without an answer.
    (21, "renditions", 8),
    (26, "settings", 1),
];
/// Tables that a change makes anew, with all their rows whatever the policies say, because it adds a column that is worked out.
const MADE_ANEW: [(i64, &str); 1] = [(22, "jobs")];
const OLD: &str = "This record has been read back and agreed by those present.";
const NEW: &str = "Those who sign below confirm that this is a true record of the interview. When and how it was read back is stated with the signatures.";

async fn run(conn: &mut PgConnection, sql: String) {
    sqlx::raw_sql(AssertSqlSafe(sql)).execute(conn).await.unwrap();
}
async fn count(conn: &mut PgConnection, sql: &str) -> i64 {
    sqlx::query_scalar(AssertSqlSafe(sql.to_owned())).fetch_one(conn).await.unwrap()
}
/// Two departments with one of everything that the changes rewrite, and what they must leave alone.
async fn seed(conn: &mut PgConnection) {
    run(
        conn,
        format!(
            "INSERT INTO users (id, email, display_name) VALUES (gen_random_uuid(), 'a@example.test', 'A');
             INSERT INTO departments (id, name, wrapped_dek, settings) SELECT gen_random_uuid(), n, '', '{{}}' FROM unnest(ARRAY['larch', 'pine']) n;
             INSERT INTO workspaces (id, department_id, name_sealed, kind) SELECT gen_random_uuid(), id, '', 'case' FROM departments;
             INSERT INTO items (id, department_id, workspace_id, kind, mime, size, sha256, source, classification, status, options, original_blob_id, created_by)
               SELECT gen_random_uuid(), department_id, id, 'audio', 'audio/wav', 1, '', 'upload', 'internal', 'needs_review', '{{}}', gen_random_uuid(), (SELECT id FROM users)
               FROM workspaces;
             INSERT INTO templates (id, department_id, name, language, style, header_fields, opening, closing)
               SELECT gen_random_uuid(), id, 'Ours', 'en', 'qa', '[]', 'I say', c FROM departments CROSS JOIN unnest(ARRAY['{OLD}', 'Our own words.']) c;
             INSERT INTO statements (id, department_id, item_id, template_id, template, language, status, created_by)
               SELECT gen_random_uuid(), i.department_id, i.id, t.id, jsonb_build_object('closing', t.closing), 'en', s, i.created_by
               FROM items i JOIN templates t ON t.department_id = i.department_id
               CROSS JOIN unnest(ARRAY['draft', 'in_review', 'read_back', 'signed', 'locked']) s;
             INSERT INTO jobs (id, department_id, item_id, kind, status)
               SELECT gen_random_uuid(), department_id, id, k, 'done' FROM items CROSS JOIN unnest(ARRAY['export', 'translate_file', 'ingest_media']) k;
             UPDATE items SET generation = 2, transcript_version = 9, text_version = 9;
             INSERT INTO segments (id, department_id, item_id, generation, idx) SELECT gen_random_uuid(), department_id, id, 1, 0 FROM items;
             INSERT INTO renditions (id, department_id, item_id, kind, language, status, source_version)
               SELECT gen_random_uuid(), department_id, id, k, l, 'done', v FROM items
               CROSS JOIN (VALUES ('summary', 'en', 9), ('summary', 'ms', 3), ('translation', 'en', 3)) x (k, l, v);
             INSERT INTO rendition_segments (rendition_id, segment_id, department_id, item_id, source_revision)
               SELECT r.id, s.id, r.department_id, r.item_id, 1 FROM renditions r JOIN segments s ON s.item_id = r.item_id WHERE r.kind = 'translation';
             INSERT INTO items (id, department_id, workspace_id, kind, mime, size, sha256, source, classification, status, options, original_blob_id, created_by, generation, text_version)
               SELECT gen_random_uuid(), department_id, id, 'audio', 'audio/wav', 1, '', 'upload', 'internal', 'needs_review', '{{}}', gen_random_uuid(), (SELECT id FROM users), 1, 5
               FROM workspaces;
             INSERT INTO renditions (id, department_id, item_id, kind, language, status, source_version)
               SELECT gen_random_uuid(), department_id, id, 'extraction', 'en', 'done', 2 FROM items WHERE generation = 1"
        ),
    )
    .await;
}

#[tokio::test]
async fn an_update_changes_every_row_that_it_is_about() {
    let (owner, all) = empty_database().await;
    let mut owner_conn = PgConnection::connect(&owner).await.unwrap();
    let mut all = PgConnection::connect(&all).await.unwrap();
    let who: (String, bool, bool) =
        sqlx::query_as("SELECT rolname::text, rolsuper, rolbypassrls FROM pg_roles WHERE rolname = current_user")
            .fetch_one(&mut owner_conn)
            .await
            .unwrap();
    assert_eq!(who, ("echoes_owner".into(), false, false));
    MIGRATIONS.run_to(BASE, &mut owner_conn).await.unwrap();
    seed(&mut all).await;
    let mut wrong = vec![];
    for version in MIGRATIONS.iter().map(|m| m.version).filter(|v| *v > BASE) {
        let tables: Vec<String> =
            sqlx::query_scalar("SELECT tablename::text FROM pg_tables WHERE schemaname = 'public' AND tablename NOT LIKE '\\_sqlx%'")
                .fetch_all(&mut all)
                .await
                .unwrap();
        let before = count(&mut all, "SELECT txid_current()::bigint").await;
        // As "echoes-api migrate" does it.
        MIGRATIONS.run_to(version, &mut owner_conn).await.unwrap();
        for table in tables {
            // Each row bears the number of the transaction that wrote it last.
            let written = count(&mut all, &format!("SELECT count(*) FROM {table} WHERE xmin::text::bigint > {before}")).await;
            let wanted = match MADE_ANEW.contains(&(version, table.as_str())) {
                true => count(&mut all, &format!("SELECT count(*) FROM {table}")).await,
                false => EXPECTED.iter().find(|e| e.0 == version && e.1 == table).map_or(0, |e| e.2),
            };
            if written != wanted {
                wrong.push(format!("{version:04}, {table}: {written} rows instead of {wanted}"));
            }
        }
        if version == 18 {
            run(&mut all, "UPDATE jobs SET made_from = '{\"transcript\": \"of 0018\"}' WHERE kind <> 'ingest_media'".into()).await;
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let closings = format!("SELECT count(*) FROM statements WHERE template ->> 'closing' = '{NEW}' AND status IN ('draft', 'in_review')");
    assert_eq!(count(&mut all, &closings).await, 4);
    assert_eq!(count(&mut all, &format!("SELECT count(*) FROM statements WHERE template ->> 'closing' = '{OLD}'")).await, 6);
    assert_eq!(count(&mut all, "SELECT count(*) FROM jobs WHERE made_from IS NOT NULL").await, 0);
    let passes: Vec<(String, String, Option<i32>)> =
        sqlx::query_as("SELECT DISTINCT kind, language, pass FROM renditions ORDER BY kind, language").fetch_all(&mut all).await.unwrap();
    let passes: Vec<_> = passes.iter().map(|p| (p.0.as_str(), p.1.as_str(), p.2)).collect();
    // The last text is the present one, a file that was read once has one pass, a line tells its own; of the other nobody knows.
    assert_eq!(
        passes,
        [("extraction", "en", Some(1)), ("summary", "en", Some(2)), ("summary", "ms", None), ("translation", "en", Some(1))]
    );
    let open = "SELECT count(*) FROM pg_class WHERE relname IN ('templates', 'statements', 'jobs', 'renditions') AND relrowsecurity AND relforcerowsecurity";
    assert_eq!(count(&mut all, open).await, 4, "the policies hold for the owner again");
    // The program itself finds nothing more to do, and accepts the database.
    echoes_api::db::migrate(&owner).await.unwrap();
}

/// A change that writes rows cannot be added without saying how many.
#[test]
fn every_change_that_writes_rows_is_counted() {
    let mut found = vec![];
    for m in MIGRATIONS.iter().filter(|m| m.version > BASE) {
        let sql: String = m.sql.as_str().lines().map(|l| l.split("--").next().unwrap()).collect::<Vec<_>>().join(" ");
        let words: Vec<&str> = sql.split_whitespace().collect();
        for (n, w) in words.iter().enumerate() {
            let next = |k: usize| words.get(n + k).copied().unwrap_or("");
            // Not the right to do it (GRANT ..., UPDATE ON), nor the lock or the trigger of that name.
            let table = match (*w, next(1)) {
                ("UPDATE", t) if next(2) == "SET" || next(3) == "SET" => t,
                ("INSERT", "INTO") | ("DELETE", "FROM") | ("MERGE", "INTO") => next(2),
                _ => continue,
            };
            found.push((m.version, table.to_owned()));
        }
    }
    let listed: Vec<(i64, String)> = EXPECTED.iter().map(|e| (e.0, e.1.to_owned())).collect();
    assert_eq!(found, listed);
    assert!(EXPECTED.iter().all(|e| e.2 > 0));
}

#[tokio::test]
async fn a_department_from_23_defaults_to_masking_and_binary_copies_keep_the_sealed_list() {
    use echoes_api::content::ItemKey;
    use echoes_api::crypto::DataKey;
    use echoes_api::settings::{self, DepartmentSettings};
    use futures_util::TryStreamExt;
    use uuid::Uuid;
    let (owner, all) = empty_database().await;
    let mut owner = PgConnection::connect(&owner).await.unwrap();
    let mut db = PgConnection::connect(&all).await.unwrap();
    MIGRATIONS.run_to(BASE, &mut owner).await.unwrap();
    seed(&mut db).await;
    MIGRATIONS.run_to(23, &mut owner).await.unwrap();
    let mut older = serde_json::to_value(DepartmentSettings::default()).unwrap();
    older.as_object_mut().unwrap().remove("mask_before_ai");
    sqlx::query("UPDATE departments SET settings=$1").bind(older).execute(&mut db).await.unwrap();
    MIGRATIONS.run_to(24, &mut owner).await.unwrap();
    let (item, d): (Uuid, Uuid) = sqlx::query_as("SELECT id,department_id FROM items LIMIT 1").fetch_one(&mut db).await.unwrap();
    assert!(settings::department(&mut db, d).await.unwrap().mask_before_ai);
    let key = ItemKey { item, key: DataKey::random() };
    let id = Uuid::new_v4();
    let data = key.seal("item_masks", "detail", id, "synthetic").unwrap();
    sqlx::query("INSERT INTO item_masks(id,department_id,item_id,lookup,detail_sealed) VALUES ($1,$2,$3,$4,$5)")
        .bind(id)
        .bind(d)
        .bind(item)
        .bind(key.digest("synthetic"))
        .bind(data)
        .execute(&mut db)
        .await
        .unwrap();
    let copy: Vec<_> = db.copy_out_raw("COPY item_masks TO STDOUT (FORMAT BINARY)").await.unwrap().try_collect().await.unwrap();
    run(&mut db, "CREATE TEMP TABLE restored (LIKE item_masks INCLUDING ALL)".into()).await;
    let mut restore = db.copy_in_raw("COPY restored FROM STDIN (FORMAT BINARY)").await.unwrap();
    for bytes in copy {
        restore.send(bytes).await.unwrap();
    }
    assert_eq!(restore.finish().await.unwrap(), 1);
    let bytes: Vec<u8> = sqlx::query_scalar("SELECT detail_sealed FROM restored").fetch_one(&mut db).await.unwrap();
    assert_eq!(key.open("item_masks", "detail", id, &Some(bytes)).unwrap().as_deref(), Some("synthetic"));
}

#[tokio::test]
async fn from_23_waiting_for_search_summaries() {
    let (owner, all) = empty_database().await;
    let mut owner = PgConnection::connect(&owner).await.unwrap();
    let mut all = PgConnection::connect(&all).await.unwrap();
    MIGRATIONS.run_to(23, &mut owner).await.unwrap();
    run(&mut all,"INSERT INTO users(id,email,display_name) VALUES(gen_random_uuid(),'a@example.test','A');
 INSERT INTO departments(id,name,wrapped_dek,settings) VALUES(gen_random_uuid(),'North','','{}');
 INSERT INTO workspaces(id,department_id,name_sealed,kind) SELECT gen_random_uuid(),id,'','case' FROM departments;
 INSERT INTO items(id,department_id,workspace_id,kind,mime,size,sha256,source,classification,status,options,original_blob_id,created_by)
 SELECT gen_random_uuid(),department_id,id,'audio','audio/wav',1,'','upload','internal','needs_review','{}',gen_random_uuid(),(SELECT id FROM users) FROM workspaces".into()).await;
    MIGRATIONS.run_to(25, &mut owner).await.unwrap();
    assert_eq!(echoes_api::content::search::missing(&mut all).await.unwrap(), 1);
}
