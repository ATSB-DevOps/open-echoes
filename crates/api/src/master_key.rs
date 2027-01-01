//! A new master key. Only what the master key itself seals is written again: the keys of the departments, and what belongs to the
//! installation. Everything below a department keeps its keys and is not touched.
//!
//! It happens in one transaction, with the server stopped, so after a crash at any point exactly one of the two keys fits.

use crate::config::Config;
use crate::crypto::{MasterKey, Place, SigningKey, place, sha256};
use crate::db::{Scope, Tx};
use crate::error::AppError;
use crate::keys;
use crate::operator;
use crate::state::AppState;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use sqlx::postgres::PgConnectOptions;
use sqlx::{ConnectOptions, PgConnection};
use std::collections::BTreeMap;
use std::str::FromStr;
use uuid::Uuid;

/// Held together by every running server, and alone by the change of the key.
const LOCK: i64 = 0x4543_484f_4b45_5931;

async fn connect(url: &str) -> Result<PgConnection> {
    let options = PgConnectOptions::from_str(url).context("DATABASE_URL is not valid")?.application_name("echoes-key");
    options.connect().await.context("cannot connect to the database")
}
/// For a server, before it reads any key. The lock lasts as long as the connection.
pub async fn running(url: &str) -> Result<PgConnection> {
    let mut conn = connect(url).await?;
    let free: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock_shared($1)").bind(LOCK).fetch_one(&mut conn).await?;
    ensure!(free, "the master key is being changed. Start Echoes when that has ended");
    Ok(conn)
}
/// Returns when the server must not go on: its connection was lost, and the key was changed or is being changed.
pub async fn watch(state: AppState, mut conn: PgConnection) -> anyhow::Error {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        if sqlx::query("SELECT 1").execute(&mut conn).await.is_ok() {
            continue;
        }
        match running(&state.cfg.database_url).await {
            Ok(new) => conn = new,
            // The database is away. Nothing can be written then either.
            Err(e) if e.downcast_ref::<sqlx::Error>().is_some() => continue,
            Err(e) => return e,
        }
        match fits(&mut conn, &state.master).await {
            Ok(true) | Err(_) => {}
            Ok(false) => return anyhow!("the master key of this installation was changed while Echoes was running with the old one"),
        }
    }
}

fn plain(e: AppError) -> anyhow::Error {
    e.source.unwrap_or_else(|| anyhow!(e.message))
}

async fn sealed_signing_key(conn: &mut PgConnection) -> Result<Option<Vec<u8>>> {
    let sql = "SELECT sealed FROM settings WHERE key = 'signing_key'";
    Ok(sqlx::query_scalar::<_, Option<Vec<u8>>>(sql).fetch_optional(conn).await?.flatten())
}
async fn fits(conn: &mut PgConnection, master: &MasterKey) -> Result<bool> {
    let sealed = sealed_signing_key(conn).await?;
    Ok(sealed.is_some_and(|s| master.platform.open(place("settings", "sealed", "signing_key", None), &s).is_ok()))
}
/// What to say when a server is started with a key that does not fit.
pub async fn hint(conn: &mut PgConnection, tried: &MasterKey) -> String {
    let row: Option<Value> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'master_key'").fetch_optional(conn).await.ok().flatten();
    match row {
        Some(v) => format!(
            ". It was changed at {}: this database needs the key with the id {}, and the one given has the id {}",
            v["changed_at"].as_str().unwrap_or("-"),
            v["id"].as_str().unwrap_or("-"),
            tried.id
        ),
        None => String::new(),
    }
}

/// Every value that the platform's own key seals: table, its key as text, column, and the name of the column in its seal.
const SEALED: &[(&str, &str, &str, &str)] = &[
    ("settings", "key", "sealed", "sealed"),
    ("users", "id::text", "totp_sealed", "totp"),
    ("users", "id::text", "totp_pending_sealed", "totp_pending"),
    ("mail_outbox", "id::text", "sealed", "sealed"),
    ("blobs", "id::text", "wrapped_key", "wrapped_key"),
    ("blobs", "id::text", "name_sealed", "name"),
];
fn only(table: &str) -> &'static str {
    if table == "blobs" { " AND department_id IS NULL" } else { "" }
}
async fn rows(conn: &mut PgConnection, table: &str, key: &str, column: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let sql = format!("SELECT {key}, {column} FROM {table} WHERE {column} IS NOT NULL{} ORDER BY 1", only(table));
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(conn).await?)
}
async fn departments(conn: &mut PgConnection) -> Result<Vec<(Uuid, Vec<u8>)>> {
    Ok(sqlx::query_as("SELECT id, wrapped_dek FROM departments ORDER BY id").fetch_all(conn).await?)
}

/// Opens everything with this key. The result is the same for two keys when they open the same things.
async fn contents(conn: &mut PgConnection, master: &MasterKey) -> Result<BTreeMap<String, [u8; 32]>> {
    let mut all = BTreeMap::new();
    for (id, wrapped) in departments(conn).await? {
        let key = master.unwrap_department(id, &wrapped).map_err(plain).with_context(|| format!("the key of department {id}"))?;
        all.insert(format!("departments {id}"), key.digest());
    }
    for (table, key, column, name) in SEALED {
        for (row, sealed) in rows(conn, table, key, column).await? {
            let at: Place = place(table, name, &row, None);
            let value = master.platform.open(at, &sealed).map_err(plain).with_context(|| format!("{table}.{column} of {row}"))?;
            all.insert(format!("{table}.{column} {row}"), sha256(&value));
        }
    }
    Ok(all)
}
/// The keys of all items, through the keys of their departments. Returns how many.
async fn items(conn: &mut PgConnection, master: &MasterKey) -> Result<usize> {
    let mut count = 0;
    for (department, wrapped) in departments(conn).await? {
        let parent = master.unwrap_department(department, &wrapped).map_err(plain)?;
        let mut after = Uuid::nil();
        loop {
            let page: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
                "SELECT id, wrapped_key FROM items WHERE department_id = $1 AND id > $2 AND wrapped_key IS NOT NULL ORDER BY id LIMIT 1000",
            )
            .bind(department)
            .bind(after)
            .fetch_all(&mut *conn)
            .await?;
            let Some(last) = page.last() else { break };
            after = last.0;
            count += page.len();
            for (id, key) in &page {
                keys::unwrap_item(&parent, *id, key).map_err(plain).with_context(|| format!("the key of item {id}"))?;
            }
        }
    }
    Ok(count)
}

pub struct Done {
    /// False when the new key was already the one that fits.
    pub changed: bool,
    pub key: String,
    pub values: usize,
    pub items: usize,
    pub fingerprint: String,
}

/// `cfg` is the configuration of the server; its own master key does not matter here.
pub async fn change(mut cfg: Config, old: [u8; 32], new: [u8; 32]) -> Result<Done> {
    ensure!(old != new, "the old and the new key are the same");
    let mut alone = connect(&cfg.database_url).await?;
    let free: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)").bind(LOCK).fetch_one(&mut alone).await?;
    // Servers of an earlier version do not hold the lock.
    let others: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND application_name = 'echoes-api' AND pid <> pg_backend_pid()",
    )
    .fetch_one(&mut alone)
    .await?;
    ensure!(free && others == 0, "Echoes is running. Stop the API first; nothing was changed");

    let (old_master, new_master) = (MasterKey::new(old), MasterKey::new(new));
    ensure!(
        sealed_signing_key(&mut alone).await?.is_some(),
        "this database holds no signing key. Start Echoes with it once, then change the key"
    );
    let begin = fits(&mut alone, &old_master).await?;
    if !begin && !fits(&mut alone, &new_master).await? {
        bail!("neither of the two keys is the master key of this database. Nothing was changed");
    }
    cfg.master_key = if begin { old } else { new };
    let state = AppState::new(cfg).await?;
    let fingerprint = state.signing.fingerprint();
    let mut tx = Tx::begin(&state, Scope::System, operator::actor()).await.map_err(plain)?;
    if !begin {
        let (values, items) = (contents(&mut tx, &new_master).await?.len(), items(&mut tx, &new_master).await?);
        return Ok(Done { changed: false, key: new_master.id, values, items, fingerprint });
    }
    sqlx::query("LOCK TABLE departments, settings, users, mail_outbox, auth_tickets, blobs IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let before = contents(&mut tx, &old_master).await.context("the old key does not open everything. Nothing was changed")?;
    for (id, wrapped) in departments(&mut tx).await? {
        let key = old_master.unwrap_department(id, &wrapped).map_err(plain)?;
        let sealed = new_master.wrap_department(id, &key).map_err(plain)?;
        sqlx::query("UPDATE departments SET wrapped_dek = $2 WHERE id = $1").bind(id).bind(sealed).execute(&mut *tx).await?;
    }
    for (table, key, column, name) in SEALED {
        let sql = format!("UPDATE {table} SET {column} = $2 WHERE {key} = $1");
        for (row, sealed) in rows(&mut tx, table, key, column).await? {
            let at: Place = place(table, name, &row, None);
            let value = old_master.platform.open(at, &sealed).map_err(plain)?;
            let sealed = new_master.platform.seal(at, &value).map_err(plain)?;
            sqlx::query(sqlx::AssertSqlSafe(sql.clone())).bind(&row).bind(sealed).execute(&mut *tx).await?;
        }
    }
    // Codes are checked with the master key. Whoever is between password and code begins again.
    sqlx::query("DELETE FROM auth_tickets").execute(&mut *tx).await?;

    // Read back from the database, not from what was meant to be written.
    let after = contents(&mut tx, &new_master).await.context("the new key does not open everything. Nothing was changed")?;
    ensure!(before == after, "what the new key opens is not what the old one opened. Nothing was changed");
    let items = items(&mut tx, &new_master).await.context("Nothing was changed")?;
    let sealed = sealed_signing_key(&mut tx).await?.context("the signing key is gone. Nothing was changed")?;
    let bytes = new_master.platform.open(place("settings", "sealed", "signing_key", None), &sealed).map_err(plain)?;
    ensure!(
        SigningKey::from_pkcs8(&bytes).map_err(plain)?.fingerprint() == fingerprint,
        "the signing key would be another one. Nothing was changed"
    );

    let row = json!({"id": new_master.id, "changed_at": crate::util::text(crate::util::now())});
    sqlx::query("INSERT INTO settings (key, value) VALUES ('master_key', $1) ON CONFLICT (key) DO UPDATE SET value = $1")
        .bind(&row)
        .execute(&mut *tx)
        .await?;
    let detail = json!({"old_key": old_master.id, "new_key": new_master.id, "values": after.len(), "items_checked": items, "signing_key": fingerprint});
    tx.audit(None, "master_key.changed", ("installation", "master_key"), detail);
    tx.commit()
        .await
        .map_err(plain)
        .context("it is not certain whether the change was stored. Run the same command again: it says which key fits")?;
    Ok(Done { changed: true, key: new_master.id, values: after.len(), items, fingerprint })
}
