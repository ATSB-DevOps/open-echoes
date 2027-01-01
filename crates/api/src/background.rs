//! Work that nobody asks for: queue upkeep, uploads, mail, webhooks, checkpoints, alerts, schedules, cleaning up.

use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::state::AppState;
use crate::{audit, auth, blob, custody, handover, jobs, mail, measures, reports, routes, webhooks};
use serde_json::json;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use uuid::Uuid;

/// Starts every task. They end with the process; each piece of work is one transaction or can be repeated.
pub fn start(state: &AppState) {
    let idle = state.clone();
    tokio::spawn(async move {
        let mut after = Uuid::nil();
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            report(&idle, "search", crate::content::search::backfill(&idle, &mut after).await);
        }
    });
    tokio::spawn(mail::run(state.clone()));
    let s = state.clone();
    tokio::spawn(async move {
        loop {
            report(&s, "uploads", routes::uploads::join_pending(&s).await.map(drop));
            let _ = tokio::time::timeout(Duration::from_secs(15), s.join_wake.notified()).await;
        }
    });
    every(state, 5, "webhooks", |s| async move { webhooks::send_due(&s).await.map(drop) });
    every(state, 15, "queue", |s| async move { jobs::sweep(&s).await });
    every(state, 15, "batches", |s| async move { routes::batches::finish_due(&s).await });
    every(state, 60, "sign-in", |s| async move {
        s.limits.expire();
        auth::write_counts(&s).await
    });
    every(state, 60, "handover", |s| async move { handover::expire(&s).await });
    every(state, 60, "custody", |s| async move { custody::run_due(&s).await });
    every(state, 60, "reports", |s| async move { reports::run_due(&s).await });
    every(state, 600, "uploads", |s| async move { routes::uploads::purge_expired(&s).await.map(drop) });
    every(state, 600, "files", |s| async move { blob::purge(&s).await });
    // One after the other: after a restore a chain may have entries that nobody has signed yet.
    let round = Arc::new(AtomicU32::new(0));
    every(state, 900, "audit", move |s| {
        let check = round.fetch_add(1, Ordering::Relaxed).is_multiple_of(4);
        async move { if check { seal_chains(&s).await } else { seal(&s).await } }
    });
    every(state, 3600, "audit", |s| async move { audit::outside::run(&s).await });
    // After the first look at the audit chains, or an old result would raise an alert at every start.
    every_after(state, 60, 60, "alerts", |s| async move { measures::alerts::evaluate(&s).await });
    every(state, 3600, "cleaning", |s| async move { clean(&s).await });
}

fn every<F, W>(state: &AppState, seconds: u64, name: &'static str, work: F)
where
    F: Fn(AppState) -> W + Send + 'static,
    W: Future<Output = Result<()>> + Send,
{
    every_after(state, 0, seconds, name, work);
}
fn every_after<F, W>(state: &AppState, wait: u64, seconds: u64, name: &'static str, work: F)
where
    F: Fn(AppState) -> W + Send + 'static,
    W: Future<Output = Result<()>> + Send,
{
    let state = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(wait), Duration::from_secs(seconds));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            report(&state, name, work(state.clone()).await);
        }
    });
}
fn report(state: &AppState, name: &'static str, result: std::result::Result<(), AppError>) {
    if let Err(e) = result {
        tracing::error!(task = name, code = e.code, cause = ?e.source, "background task failed");
        state.system_event(
            "error",
            "background",
            "task_failed",
            json!({"task": name}),
            format!("Background work failed ({}). It will be tried again.", e.code),
        );
    }
}

/// Every chain, the platform's last: it takes in what the others leave there.
async fn chains(state: &AppState) -> Result<Vec<Option<Uuid>>> {
    let mut tx = Tx::system(state).await?;
    let mut list: Vec<_> = audit::all_chains(&mut tx).await?.into_iter().map(|(department, _)| department).collect();
    list.rotate_left(1);
    Ok(list)
}
/// A chain that fails must not keep the others from being looked after.
fn chain_failed(state: &AppState, department: Option<Uuid>, what: &str, e: &AppError) {
    tracing::error!(?department, code = e.code, cause = ?e.source, "an audit chain could not be {what}");
    state.system_event(
        "error",
        "audit",
        "chain_failed",
        json!({"department_id": department}),
        format!("An audit log could not be {what}. It will be tried again."),
    );
}

/// Checks one chain and says so when it is broken, or could not be checked.
pub async fn check_chain(state: &AppState, department: Option<Uuid>) -> Result<audit::Verification> {
    let result = audit::verify_and_store(state, department).await.inspect_err(|e| chain_failed(state, department, "checked", e))?;
    if !result.valid {
        state.system_event(
            "error",
            "audit",
            "chain_broken",
            json!({"department_id": department, "broken_at": result.broken_at, "problem": result.problem}),
            "An audit log failed its check.",
        );
    }
    Ok(result)
}

/// Signs the head of every chain. A chain that has lost its newest checkpoint is checked first, because the next one would
/// take its place.
pub async fn seal(state: &AppState) -> Result<()> {
    for department in chains(state).await? {
        let sealed = async {
            let mut tx = Tx::system(state).await?;
            if audit::newest_is_gone(&mut tx, department).await? {
                drop(tx);
                let _ = check_chain(state, department).await;
                tx = Tx::system(state).await?;
            }
            tx.checkpoint(department).await?;
            tx.commit().await
        };
        if let Err(e) = sealed.await {
            chain_failed(state, department, "signed", &e);
        }
    }
    Ok(())
}
/// Walks every chain once.
pub async fn check_chains(state: &AppState) -> Result<()> {
    for department in chains(state).await? {
        // One that cannot be checked has been reported, and does not keep the others from it.
        let _ = check_chain(state, department).await;
    }
    Ok(())
}
pub async fn seal_chains(state: &AppState) -> Result<()> {
    seal(state).await?;
    check_chains(state).await
}

/// Removes what has served its purpose. Nothing here is evidence.
pub async fn clean(state: &AppState) -> Result<()> {
    let mut tx = Tx::system(state).await?;
    for sql in [
        "DELETE FROM auth_tickets WHERE expires_at < now()",
        "DELETE FROM oidc_flows WHERE expires_at < now()",
        "DELETE FROM oidc_logouts WHERE keep_until < now()",
        "DELETE FROM user_links WHERE expires_at < now() - interval '30 days'",
        "DELETE FROM sessions WHERE expires_at < now() - interval '30 days'",
        "DELETE FROM known_devices WHERE last_used_at < now() - interval '90 days'",
        "DELETE FROM idempotency_keys WHERE created_at < now() - interval '24 hours'",
        "DELETE FROM mail_outbox WHERE status <> 'pending' AND created_at < now() - interval '90 days'",
        // One from the future was written by a clock that was wrong. A worker that lives writes again within seconds.
        "DELETE FROM worker_heartbeats WHERE last_seen < now() - interval '7 days' OR last_seen > now() + interval '5 minutes'",
        // Queued at the moment in which the webhook was removed.
        "UPDATE webhook_deliveries d SET status = 'failed', error = 'The webhook was removed.', finished_at = now()
           FROM webhooks w WHERE w.id = d.webhook_id AND w.deleted_at IS NOT NULL AND d.status = 'pending'",
        "DELETE FROM webhook_deliveries WHERE status <> 'pending' AND created_at < now() - interval '90 days'",
        "DELETE FROM system_events WHERE created_at < now() - interval '180 days'",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    blob::purge(state).await?;
    blob::sweep(state).await
}
