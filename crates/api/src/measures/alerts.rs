//! Conditions that somebody should act on. Looked at every minute; an alert closes by itself when its cause is gone,
//! except where somebody has to say first what came of it. See CONTRACT section 17.

use super::health::{self, backup_problem, last_backup, queue};
use super::raise::{self, Condition};
use crate::api::{Api, doc};
use crate::audit::outside;
use crate::authz::Role;
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Scope, Tx};
use crate::error::{AppError, Result};
use crate::mail_trust;
use crate::metrics::disk_space;
use crate::routes::reason;
use crate::state::AppState;
use crate::util::{Body, Id, Page, People, Q, now_ms, start_of_today, text, text_opt};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "System";
    api.get(
        "/alerts",
        alerts,
        doc(T, "Open alerts, and those of the last 30 days")
            .query::<AlertQuery>()
            .ok("{items: [Alert], next: string?, open: int, unacknowledged: int}")
            .note("Platform staff see all of them. Operators and administrators of a department see that department's. Open critical ones come first, then open warnings, then what is over. open and unacknowledged count every open alert that you may see, also those on other pages."),
    );
    api.post("/alerts/{id}/acknowledge", acknowledge, doc(T, "Say that I am dealing with it").body::<Note>().ok("Alert")
        .note("Alerts of a department are for its administrators, the others for platform administrators. Alerts of the kinds chain_broken, record_differs, break_glass_opened, restored and settings_changed close only after this, and mail_unconfirmed when the change was taken back unconfirmed. emergency says how the emergency access was used."));
}

/// When the alerts were last looked at with success.
const LOOKED: &str = "alerts:looked";

/// Whether no worker is there, which is critical, or one of several is missed. One that was stopped in order has taken its row
/// with it, and after a day nobody expects one back.
pub async fn missing_workers(conn: &mut PgConnection) -> Result<Option<(bool, String)>> {
    let (here, silent): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE last_seen > now() - interval '3 minutes'), count(*) FILTER (WHERE last_seen <= now() - interval '3 minutes')
         FROM worker_heartbeats WHERE last_seen > now() - interval '1 day' AND last_seen <= now() + interval '5 minutes'",
    )
    .fetch_one(conn)
    .await?;
    Ok(match (here, silent) {
        (0, _) => Some((true, "No worker is connected. Nothing can be processed.".into())),
        (_, 0) => None,
        _ => Some((false, format!("{silent} of {} workers went silent without having been stopped. The others go on.", here + silent))),
    })
}

async fn conditions(tx: &mut Tx, state: &AppState, now_ms: i64) -> Result<Vec<Condition>> {
    let mut out = vec![];
    let found = |kind: &'static str, name: String, department: Option<Uuid>, critical: bool, message: String| Condition {
        kind,
        name,
        department,
        critical,
        message,
    };
    let installed: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT updated_at FROM settings WHERE key = 'setup_done'").fetch_optional(&mut **tx).await?;
    let Some(installed) = installed else {
        return Ok(vec![]);
    };

    let (depth, oldest) = queue(tx, state).await?;
    let minutes = oldest.unwrap_or(0.0) / 60.0;
    if minutes >= 10.0 {
        out.push(found(
            "queue_stalled",
            "queue".into(),
            None,
            minutes >= 30.0,
            format!("{depth} jobs are waiting. Somebody has not been served for {} minutes.", minutes as i64),
        ));
    }
    if state.started.elapsed().as_secs() > 180 && crate::broker::masks::health(state).await.is_none() {
        out.push(found(
            "protection_unavailable",
            "pii".into(),
            None,
            true,
            "Text protection is unavailable. Protected jobs will wait.".into(),
        ));
    }
    if state.started.elapsed().as_secs() > 180
        && let Some((critical, message)) = missing_workers(tx).await?
    {
        out.push(found("worker_missing", "worker".into(), None, critical, message));
    }
    if let Some((free, total)) = disk_space(state)
        && (free as f64) < total as f64 * 0.1
    {
        let share = free as f64 * 100.0 / total.max(1) as f64;
        out.push(found("storage_low", "storage".into(), None, share < 5.0, format!("Only {share:.0} percent of the storage is free.")));
    }
    if !state.blobs.writable().await {
        let message = "The storage folder cannot be written, so nothing can be uploaded or processed. Look at the disk of the server.";
        out.push(found("storage_unwritable", "storage_unwritable".into(), None, true, message.into()));
    }
    let costs: Vec<(Uuid, f64, f64)> = sqlx::query_as(
        "SELECT * FROM (SELECT d.id, (d.settings->>'daily_cost_cap_usd')::float8 AS cap,
                (SELECT coalesce(sum(cost_usd), 0) FROM model_call_log m WHERE m.department_id = d.id AND m.created_at >= $1) AS spent FROM departments d) c
         WHERE cap > 0 AND spent >= cap * 0.8",
    )
    .bind(start_of_today())
    .fetch_all(&mut **tx)
    .await?;
    out.extend(costs.into_iter().filter_map(|(department, cap, spent)| raise::cost(department, spent, cap)));
    let broken: Vec<(String, Value)> =
        sqlx::query_as("SELECT key, value FROM settings WHERE key LIKE 'chain:%' AND value->>'valid' = 'false'")
            .fetch_all(&mut **tx)
            .await?;
    for (key, value) in broken {
        let chain = key.trim_start_matches("chain:").parse::<Uuid>().ok().filter(|c| !c.is_nil());
        out.push(raise::chain_broken(chain, &value));
    }
    let kept = outside::status(tx, state, installed).await?;
    out.extend(kept.problems.as_deref().map(raise::heads_differ));
    if let Some(message) = kept.unsaved {
        out.push(found("heads_not_saved", "heads_saved".into(), None, false, message));
    }
    let chains = health::chains(tx).await?;
    for chain in chains.iter().filter(|c| c.overdue) {
        let name = format!("unchecked:{}", crate::audit::chain_id(chain.department));
        out.push(found(
            "chain_unchecked",
            name,
            chain.department,
            true,
            "The audit log has not been checked for over two hours. Look at the system log.".into(),
        ));
    }
    let future = health::from_the_future(tx, state, &chains, kept.ahead).await?;
    if !future.is_empty() {
        let message = format!(
            "The clock of this server is wrong, or it was: {} has a time that has not come yet. Set the clock. Times that Echoes wrote meanwhile are wrong too.",
            future.join(", ")
        );
        out.push(found("clock_wrong", "clock".into(), None, true, message));
    }
    // The last 15 minutes, or any 15 minutes that ended since the last look, however long ago that was. An entry can be
    // written a moment after its time, so the last minute before that look counts again.
    let looked: Option<i64> = sqlx::query_scalar("SELECT (value->>'at_ms')::bigint FROM settings WHERE key = $1")
        .bind(LOOKED)
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
    let since = match looked {
        Some(at) if at <= now_ms => (at - 60_000).min(now_ms - 120_000),
        // The clock went back. How far, nobody knows.
        Some(_) => now_ms - 86_400_000,
        None => now_ms - 120_000,
    };
    let failures: i64 = sqlx::query_scalar(
        "SELECT coalesce(greatest(sum(n) FILTER (WHERE at_ms > $1 - 900000), max(before) FILTER (WHERE at_ms > $2)), 0)::bigint FROM (
           SELECT at_ms, n, sum(n) OVER (ORDER BY at_ms RANGE BETWEEN 900000 PRECEDING AND CURRENT ROW) AS before FROM (
             SELECT at_ms, CASE WHEN action = 'sign_in.failures_counted' THEN (detail::jsonb->>'count')::bigint ELSE 1 END AS n
             FROM audit_log WHERE chain = '00000000-0000-0000-0000-000000000000' AND at_ms > $2 - 900000 AND at_ms <= $1 + 300000
               AND action IN ('sign_in.failed', 'sign_in.code_failed', 'sign_in.failures_counted')) f) w",
    )
    .bind(now_ms)
    .bind(since)
    .fetch_one(&mut **tx)
    .await?;
    if failures >= 20 {
        out.push(found(
            "sign_in_failures",
            "sign_in".into(),
            None,
            failures >= 100,
            "Many sign-ins failed within 15 minutes. Look at the audit log.".into(),
        ));
    }
    if let Some((critical, message)) = backup_problem(last_backup(state).await.as_ref(), Some(installed)) {
        out.push(found("backup_old", "backup".into(), None, critical, message));
    }
    if mail_trust::unconfirmed(tx).await? {
        out.extend(raise::mail_unconfirmed(tx).await?);
    }
    Ok(out)
}

pub async fn evaluate(state: &AppState) -> Result<()> {
    let mut tx = Tx::system(state).await?;
    let mut found = raise::refresh_emergencies(&mut tx).await?;
    let now_ms = now_ms();
    found.extend(conditions(&mut tx, state, now_ms).await?);
    let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
    // Mail settings that nobody confirmed were in use since the alert was raised.
    const IN_DOUBT: &str = "EXISTS (SELECT 1 FROM mail_changes m WHERE m.confirmed_at IS NULL AND m.changed_at >= raised_at)";
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE alerts SET message = $2 WHERE kind = 'mail_unconfirmed' AND resolved_at IS NULL AND dedupe <> ALL($1) AND {IN_DOUBT}"
    )))
    .bind(&names)
    .bind(raise::WITHDRAWN)
    .execute(&mut *tx)
    .await?;
    let ended: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE alerts SET resolved_at = now() WHERE resolved_at IS NULL AND dedupe <> ALL($1)
           AND (acknowledged_at IS NOT NULL OR NOT (kind IN ('chain_broken', 'record_differs', 'break_glass_opened', 'restored', 'settings_changed') OR (kind = 'mail_unconfirmed' AND {IN_DOUBT})))
         RETURNING id, department_id"
    )))
    .bind(&names)
    .fetch_all(&mut *tx)
    .await?;
    for (id, department_id) in ended {
        tx.emit(LiveEvent::Alert { id, department_id });
    }
    for c in &found {
        if raise::raise(&mut tx, state, c).await? {
            continue;
        }
        sqlx::query("UPDATE alerts SET severity = $2, message = $3, kind = $4 WHERE dedupe = $1 AND resolved_at IS NULL")
            .bind(&c.name)
            .bind(c.severity())
            .bind(&c.message)
            .bind(c.kind)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = $2, updated_at = now()")
        .bind(LOOKED)
        .bind(json!({"at_ms": now_ms}))
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    kind: String,
    dedupe: String,
    severity: String,
    message: String,
    department_id: Option<Uuid>,
    raised_at: OffsetDateTime,
    resolved_at: Option<OffsetDateTime>,
    acknowledged_at: Option<OffsetDateTime>,
    acknowledged_by: Option<Uuid>,
    note: Option<String>,
    rank: i32,
}
/// What a person may see here: platform staff everything, others the departments in which they are at least operators.
fn seen_by(ctx: &Ctx) -> Option<Vec<Uuid>> {
    ctx.access.platform_role().is_none().then(|| ctx.access.departments_with(Role::Operator))
}
const LISTED: &str =
    "($1::uuid[] IS NULL OR department_id = ANY($1)) AND (resolved_at IS NULL OR resolved_at > now() - interval '30 days')";
/// Critical ones first, then warnings, then what is over; in each the newest first.
const RANK: &str = "CASE WHEN resolved_at IS NOT NULL THEN 2 WHEN severity = 'critical' THEN 0 ELSE 1 END";

/// Where a page begins: after this rank, and in it before this time and id.
struct Start {
    rank: i32,
    page: Page,
}
impl Start {
    fn new(cursor: Option<&str>, limit: Option<i64>) -> Result<Self> {
        let limit = limit.or(Some(200));
        let Some(cursor) = cursor.filter(|c| !c.is_empty()) else {
            return Ok(Self { rank: -1, page: Page::new(None, limit)? });
        };
        let parts = cursor.split_once('.').and_then(|(rank, rest)| Some((rank.parse().ok()?, rest)));
        let (rank, rest) = parts.filter(|p| !p.1.is_empty()).ok_or_else(|| AppError::invalid("The cursor is not valid."))?;
        Ok(Self { rank, page: Page::new(Some(rest), limit)? })
    }
}
async fn one(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<Value> {
    let (mut found, _) = values(tx, ctx, Some(id), &Start::new(None, None)?).await?;
    found.pop().ok_or_else(AppError::not_found)
}
/// A page of them, and where the next one begins.
async fn values(tx: &mut Tx, ctx: &Ctx, only: Option<Uuid>, from: &Start) -> Result<(Vec<Value>, Option<String>)> {
    let platform = ctx.access.platform_role();
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT * FROM (SELECT id, kind, dedupe, severity, message, department_id, raised_at, resolved_at, acknowledged_at, acknowledged_by, note,
                {RANK} AS rank FROM alerts WHERE {LISTED} AND ($2::uuid IS NULL OR id = $2)) a
         WHERE rank > $3 OR (rank = $3 AND (raised_at, id) < ($4, $5)) ORDER BY rank, raised_at DESC, id DESC LIMIT $6"
    )))
    .bind(seen_by(ctx))
    .bind(only)
    .bind(from.rank)
    .bind(from.page.before)
    .bind(from.page.before_id)
    .bind(from.page.limit)
    .fetch_all(&mut **tx)
    .await?;
    let next =
        rows.last().filter(|_| rows.len() as i64 == from.page.limit).map(|r| format!("{}.{}", r.rank, Page::cursor(r.raised_at, r.id)));
    let people = People::load(tx, rows.iter().map(|r| r.acknowledged_by)).await?;
    let used: Vec<Uuid> = rows.iter().filter_map(|r| r.dedupe.strip_prefix("glass:")?.parse().ok()).collect();
    let used = if used.is_empty() { vec![] } else { raise::emergencies(tx, &used).await? };
    let items = rows
        .into_iter()
        .map(|r| {
            // Nobody outside a department takes on what its administrators have to see.
            let can = match r.department_id {
                Some(d) => ctx.access.department_role(d) == Some(Role::Admin),
                None => platform == Some(Role::Admin),
            };
            let emergency = used.iter().find(|e| r.dedupe == format!("glass:{}", e.id)).map(raise::Emergency::value);
            json!({"id": r.id, "kind": r.kind, "severity": r.severity, "message": r.message, "department_id": r.department_id,
                "raised_at": text(r.raised_at), "resolved_at": text_opt(r.resolved_at), "acknowledged_at": text_opt(r.acknowledged_at),
                "acknowledged_by": people.get(r.acknowledged_by), "note": r.note, "can_acknowledge": can, "emergency": emergency})
        })
        .collect();
    Ok((items, next))
}
/// Platform staff see the alerts of every department; they hold no content.
async fn alert_tx(ctx: &Ctx) -> Result<Tx> {
    if ctx.access.platform_role().is_some() { ctx.tx_scope(Scope::System).await } else { ctx.tx().await }
}
#[derive(Deserialize, JsonSchema)]
struct AlertQuery {
    cursor: Option<String>,
    /// 200 at most, which is also what you get without it.
    limit: Option<i64>,
}
async fn alerts(ctx: Ctx, Q(q): Q<AlertQuery>) -> Result<Json<Value>> {
    let from = Start::new(q.cursor.as_deref(), q.limit)?;
    let mut tx = alert_tx(&ctx).await?;
    let (items, next) = values(&mut tx, &ctx, None, &from).await?;
    let (open, unseen): (i64, i64) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT count(*), count(*) FILTER (WHERE acknowledged_at IS NULL) FROM alerts WHERE {LISTED} AND resolved_at IS NULL"
    )))
    .bind(seen_by(&ctx))
    .fetch_one(&mut *tx)
    .await?;
    Ok(Json(json!({"items": items, "next": next, "open": open, "unacknowledged": unseen})))
}

#[derive(Deserialize, JsonSchema)]
struct Note {
    note: String,
}
async fn acknowledge(ctx: Ctx, Id(id): Id, Body(b): Body<Note>) -> Result<Json<Value>> {
    let note = reason(&b.note, 3)?;
    let mut tx = alert_tx(&ctx).await?;
    let now = one(&mut tx, &ctx, id).await?;
    if now["can_acknowledge"] != true {
        return Err(AppError::forbidden("Only an administrator can take this on."));
    }
    let department: Option<Uuid> = now["department_id"].as_str().and_then(|d| d.parse().ok());
    sqlx::query("UPDATE alerts SET acknowledged_at = now(), acknowledged_by = $2, note = $3 WHERE id = $1")
        .bind(id)
        .bind(ctx.user_id())
        .bind(&note)
        .execute(&mut *tx)
        .await?;
    tx.audit(department, "alert.acknowledged", ("alert", id), json!({"kind": now["kind"], "note": note}));
    tx.emit(LiveEvent::Alert { id, department_id: department });
    let v = one(&mut tx, &ctx, id).await?;
    tx.commit().await?;
    Ok(Json(v))
}
