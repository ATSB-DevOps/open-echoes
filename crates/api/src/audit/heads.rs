//! The heads of the chains in a signed file. Kept somewhere else, it shows later that nothing was cut off or rewritten,
//! even by someone who controls the whole database.

use super::{all_chains, chain_id, last_checkpoint};
use crate::crypto::{SigningKey, canonical};
use crate::error::Result;
use crate::util::{ms_to_text, now_ms};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;

const FORMAT: &str = "echoes-audit-heads-v1";

fn signed_text(file: &Value) -> String {
    let mut unsigned = file.clone();
    if let Some(map) = unsigned.as_object_mut() {
        map.remove("signature");
    }
    canonical(&unsigned)
}

/// One department's chain, or with None the platform's and every department's. A file that leaves the organisation's
/// hands goes without the names of the departments.
pub async fn heads(conn: &mut PgConnection, key: &SigningKey, department: Option<Uuid>, named: bool) -> Result<Value> {
    let mut chains = vec![];
    for (id, name) in all_chains(conn).await? {
        if department.is_some() && id != department {
            continue;
        }
        let chain = chain_id(id);
        let head: Option<(i64, String)> =
            sqlx::query_as("SELECT seq, entry_hash FROM audit_log WHERE chain = $1 ORDER BY seq DESC LIMIT 1")
                .bind(chain)
                .fetch_optional(&mut *conn)
                .await?;
        let Some((entries, head)) = head else { continue };
        let mut value = json!({"chain": chain, "department_id": id, "entries": entries, "head": head, "checkpoint": last_checkpoint(conn, chain).await?});
        if named {
            value["name"] = name.into();
        }
        chains.push(value);
    }
    let mut file = json!({"format": FORMAT, "made_at": ms_to_text(now_ms()), "key_fingerprint": key.fingerprint(), "public_key": key.public_key(), "chains": chains});
    file["signature"] = key.sign(signed_text(&file).as_bytes()).into();
    Ok(file)
}

/// True for a file of this installation that names no log, as one made before the setup. It proves nothing.
pub fn covers_nothing(key: &SigningKey, file: &Value) -> bool {
    file["format"] == FORMAT
        && file["chains"].as_array().is_some_and(Vec::is_empty)
        && key.verify(signed_text(file).as_bytes(), file["signature"].as_str().unwrap_or(""))
}

/// Compares the chains with a saved file. Returns what does not match, in words, or why the file cannot be used.
pub async fn compare(conn: &mut PgConnection, key: &SigningKey, file: &Value) -> Result<Vec<String>> {
    if file["format"] != FORMAT || !key.verify(signed_text(file).as_bytes(), file["signature"].as_str().unwrap_or("")) {
        return Ok(vec!["the file was not signed by this installation, or it was changed".into()]);
    }
    let names: HashMap<Uuid, String> = all_chains(conn).await?.into_iter().map(|(id, name)| (chain_id(id), name)).collect();
    let mut problems = vec![];
    for saved in file["chains"].as_array().into_iter().flatten() {
        let Some(chain) = saved["chain"].as_str().and_then(|c| c.parse::<Uuid>().ok()) else {
            problems.push("the file names no chain".into());
            continue;
        };
        let name = names.get(&chain).cloned().or(saved["name"].as_str().map(str::to_owned)).unwrap_or_else(|| chain.to_string());
        let entries = saved["entries"].as_i64().unwrap_or(i64::MAX);
        let now: Option<String> = sqlx::query_scalar("SELECT entry_hash FROM audit_log WHERE chain = $1 AND seq = $2")
            .bind(chain)
            .bind(entries)
            .fetch_optional(&mut *conn)
            .await?;
        match now {
            None => problems.push(format!("{name}: entry {entries} is gone")),
            Some(hash) if saved["head"] != hash => problems.push(format!("{name}: entry {entries} is not the one in the file")),
            Some(_) => {}
        }
        if let Some(number) = saved["checkpoint"]["number"].as_i64() {
            let there: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM audit_checkpoints WHERE chain = $1 AND number = $2 AND signature = $3)")
                    .bind(chain)
                    .bind(number)
                    .bind(saved["checkpoint"]["signature"].as_str())
                    .fetch_one(&mut *conn)
                    .await?;
            if !there {
                problems.push(format!("{name}: checkpoint {number} is gone"));
            }
        }
    }
    Ok(problems)
}
