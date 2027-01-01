//! Webhook deliveries: ids and status only, signed, to hosts a platform admin has allowed.

use crate::config::Config;
use crate::crypto::{hmac_sha256_hex, place};
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::netguard::{self, Reach};
use crate::settings::AiSettings;
use crate::state::AppState;
use crate::util::{now, text};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

pub const EVENTS: [&str; 6] = ["item.needs_review", "item.certified", "item.failed", "statement.locked", "export.ready", "batch.finished"];
const RETRY_SECONDS: [i32; 6] = [30, 120, 600, 3600, 21_600, 86_400];

/// Queues a delivery for every webhook of the department that asked for the event.
pub async fn queue(tx: &mut Tx, department: Uuid, event: &str, mut data: Value) -> Result<()> {
    let hooks: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM webhooks WHERE department_id = $1 AND $2 = ANY(events) AND deleted_at IS NULL")
            .bind(department)
            .bind(event)
            .fetch_all(&mut **tx)
            .await?;
    if hooks.is_empty() {
        return Ok(());
    }
    data["department_id"] = json!(department);
    for hook in hooks {
        deliver(tx, hook, department, event, data.clone()).await?;
    }
    Ok(())
}
pub async fn deliver(tx: &mut Tx, hook: Uuid, department: Uuid, event: &str, data: Value) -> Result<Uuid> {
    let id = Uuid::new_v4();
    let payload = json!({"id": id, "event": event, "at": text(now()), "data": data}).to_string();
    sqlx::query("INSERT INTO webhook_deliveries (id, webhook_id, department_id, event, payload) VALUES ($1,$2,$3,$4,$5)")
        .bind(id)
        .bind(hook)
        .bind(department)
        .bind(event)
        .bind(payload)
        .execute(&mut **tx)
        .await?;
    Ok(id)
}

/// Hosts that webhooks may go to, as "host" or "host:port". Without a port it is 443.
pub fn clean_hosts(cfg: &Config, hosts: &[String]) -> Result<Vec<String>> {
    let bad = |m: &str| Err(AppError::invalid(m));
    let mut out: Vec<String> = hosts.iter().map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty()).collect();
    if out.len() > 200 {
        return bad("List at most 200 hosts.");
    }
    for entry in &out {
        let (host, port) = entry.split_once(':').map_or((entry.as_str(), None), |(h, p)| (h, Some(p)));
        let label = |l: &str| {
            !l.is_empty()
                && l.len() <= 63
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        };
        let named = host.len() <= 253 && host.contains('.') && host.split('.').all(label);
        // The last part of a name is never a number; "127.1" and "0x7f.1" are ways to write an address.
        let number = host.rsplit('.').next().is_some_and(|l| l.starts_with(|c: char| c.is_ascii_digit()));
        if !(named && (!number || cfg.test_allow_local_import)) {
            return bad(
                "List full host names, such as hooks.example.gov.my or hooks.example.gov.my:8443. Addresses in numbers and names without a dot are not accepted.",
            );
        }
        if port.is_some_and(|p| p.starts_with('+') || p.parse::<u16>().unwrap_or(0) == 0) {
            return bad("The port must be a number from 1 to 65535.");
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Checks an address against the installation's list.
pub fn check_url(cfg: &Config, settings: &AiSettings, url: &str) -> Result<reqwest::Url> {
    let bad = |m: &str| AppError::bad("webhook_not_allowed", m);
    if !settings.webhooks_enabled {
        return Err(bad("Webhooks are switched off for this installation."));
    }
    let url = reqwest::Url::parse(url).map_err(|_| bad("That is not an address."))?;
    let host = url.host_str().unwrap_or("").to_lowercase();
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(bad("The address must not hold a user name, password or #."));
    }
    if url.scheme() != "https" && !cfg.test_allow_local_import {
        return Err(bad("The address must start with https://."));
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let listed = settings.webhook_hosts.iter().any(|h| *h == format!("{host}:{port}") || (port == 443 && *h == host));
    if listed { Ok(url) } else { Err(bad("A platform administrator has not allowed this host and port.")) }
}

pub fn signature(secret: &str, timestamp: i64, body: &str) -> String {
    format!("t={timestamp},v1={}", hmac_sha256_hex(secret.as_bytes(), format!("{timestamp}.{body}").as_bytes()))
}

#[derive(sqlx::FromRow)]
struct Due {
    id: Uuid,
    webhook_id: Uuid,
    department_id: Uuid,
    event: String,
    payload: String,
    attempt: i32,
    url: String,
    secret_sealed: Vec<u8>,
}

async fn attempt(cfg: &Config, settings: &AiSettings, due: &Due, secret: &str) -> (Option<i32>, Option<String>) {
    let run = async {
        let url = check_url(cfg, settings, &due.url)?;
        let reach = if cfg.test_allow_local_import { Reach::Test } else { Reach::Listed };
        let client = netguard::client_for(cfg, &url, reach).await?;
        let timestamp = now().unix_timestamp();
        let response = client
            .post(url)
            .timeout(Duration::from_secs(10))
            .header("content-type", "application/json")
            .header("x-echoes-event", &due.event)
            .header("x-echoes-delivery", due.id.to_string())
            .header("x-echoes-signature", signature(secret, timestamp, &due.payload))
            .body(due.payload.clone())
            .send()
            .await
            .map_err(|_| AppError::bad("unreachable", "The address could not be reached."))?;
        Ok::<_, AppError>(response.status())
    };
    match run.await {
        Ok(status) if status.is_success() => (Some(status.as_u16() as i32), None),
        Ok(status) => (Some(status.as_u16() as i32), Some(format!("The address answered {}.", status.as_u16()))),
        Err(e) => (None, Some(e.message)),
    }
}

/// Sends what is due.
pub async fn send_due(state: &AppState) -> Result<usize> {
    let mut sent = 0;
    loop {
        let mut tx = Tx::system(state).await?;
        let due: Option<Due> = sqlx::query_as(
            "SELECT d.id, d.webhook_id, d.department_id, d.event, d.payload, d.attempt, w.url, w.secret_sealed
             FROM webhook_deliveries d JOIN webhooks w ON w.id = d.webhook_id
             WHERE d.status = 'pending' AND d.next_attempt_at <= now() AND w.deleted_at IS NULL ORDER BY d.next_attempt_at LIMIT 1 FOR UPDATE OF d SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(due) = due else { return Ok(sent) };
        sent += 1;
        let settings = AiSettings::load(&mut tx, state).await?;
        let key = crate::keys::department(&mut tx, state, due.department_id).await?;
        let secret = key.open_str(place("webhooks", "secret", &due.webhook_id.to_string(), None), &due.secret_sealed)?;
        let (code, error) = attempt(&state.cfg, &settings, &due, &secret).await;
        let status = match (&error, due.attempt as usize >= RETRY_SECONDS.len() || due.event == "test") {
            (None, _) => "ok",
            (Some(_), true) => "failed",
            (Some(_), false) => "pending",
        };
        let wait = RETRY_SECONDS.get(due.attempt as usize).copied().unwrap_or(0);
        sqlx::query(
            "UPDATE webhook_deliveries SET attempt = attempt + 1, status = $2, status_code = $3, error = $4,
               next_attempt_at = now() + make_interval(secs => $5), finished_at = CASE WHEN $2 <> 'pending' THEN now() END WHERE id = $1",
        )
        .bind(due.id)
        .bind(status)
        .bind(code)
        .bind(&error)
        .bind(wait as f64)
        .execute(&mut *tx)
        .await?;
        let detail = json!({"delivery_id": due.id, "event": due.event, "attempt": due.attempt + 1, "status": status, "status_code": code});
        tx.audit(Some(due.department_id), "webhook.delivery", ("webhook", due.webhook_id), detail);
        tx.commit().await?;
    }
}
