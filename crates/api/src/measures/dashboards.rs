//! The three dashboards. Every figure has a definition that is sent with it.

use super::{Area, area_tx};
use crate::api::{Api, doc};
use crate::broker::spent_today;
use crate::ctx::Ctx;
use crate::error::Result;
use crate::util::{People, Q, period, text};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Dashboards";
    api.get("/dashboards/platform", platform, doc(T, "Figures for the whole system").query::<Period>().ok("PlatformDashboard"));
    api.get(
        "/dashboards/department",
        department,
        doc(T, "Figures for a department, over the items I may open").query::<DepartmentPeriod>().ok("WorkDashboard"),
    );
    api.get("/dashboards/workspace", workspace, doc(T, "Figures for a workspace").query::<WorkspacePeriod>().ok("WorkDashboard"));
}

#[derive(Deserialize, JsonSchema)]
struct Period {
    from: Option<String>,
    to: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
struct DepartmentPeriod {
    department_id: Uuid,
    from: Option<String>,
    to: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
struct WorkspacePeriod {
    workspace_id: Uuid,
    from: Option<String>,
    to: Option<String>,
}

async fn department(ctx: Ctx, Q(q): Q<DepartmentPeriod>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let area = Area::new(&mut tx, &ctx.access, Some(q.department_id), None, period(q.from.as_deref(), q.to.as_deref())?).await?;
    Ok(Json(work(&mut tx, &area).await?))
}
async fn workspace(ctx: Ctx, Q(q): Q<WorkspacePeriod>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let area = Area::new(&mut tx, &ctx.access, None, Some(q.workspace_id), period(q.from.as_deref(), q.to.as_deref())?).await?;
    Ok(Json(work(&mut tx, &area).await?))
}

pub type Spread = (Option<f64>, Option<f64>);
pub fn spread(s: Spread) -> Value {
    json!({"median_s": s.0, "p90_s": s.1})
}
/// Times from upload to first text, and from there to certification.
pub async fn turnaround(conn: &mut PgConnection, area: &Area) -> Result<(Spread, Spread)> {
    let draft = area
        .row(
            conn,
            "SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY extract(epoch FROM i.ready_at - i.created_at)::float8),
                           percentile_cont(0.9) WITHIN GROUP (ORDER BY extract(epoch FROM i.ready_at - i.created_at)::float8)
                    FROM items i WHERE {ITEMS} AND i.ready_at >= $6 AND i.ready_at < $7",
        )
        .await?;
    let certified = area
        .row(
            conn,
            "SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY extract(epoch FROM i.certified_at - i.ready_at)::float8),
                           percentile_cont(0.9) WITHIN GROUP (ORDER BY extract(epoch FROM i.certified_at - i.ready_at)::float8)
                    FROM items i WHERE {ITEMS} AND i.certified_at >= $6 AND i.certified_at < $7",
        )
        .await?;
    Ok((draft, certified))
}
/// Items that wait for a person, by the age of their text.
pub async fn backlog(conn: &mut PgConnection, area: &Area) -> Result<Vec<(&'static str, i64)>> {
    let n: (i64, i64, i64, i64) = area
        .row(conn, "SELECT count(*) FILTER (WHERE age < interval '1 day'), count(*) FILTER (WHERE age >= interval '1 day' AND age < interval '3 days'),
                           count(*) FILTER (WHERE age >= interval '3 days' AND age < interval '7 days'), count(*) FILTER (WHERE age >= interval '7 days')
                    FROM (SELECT now() - coalesce(i.ready_at, i.created_at) AS age FROM items i WHERE {ITEMS} AND i.status = 'needs_review') w")
        .await?;
    Ok(vec![("0-1d", n.0), ("1-3d", n.1), ("3-7d", n.2), ("7d+", n.3)])
}
/// Per language: words the machine wrote, words people changed, words the two models heard differently
/// and the words they were compared over.
pub type Quality = (String, i64, i64, i64, i64);
/// Of text that a model heard or read, or else of text that was taken from a document as it stands there.
pub async fn quality(conn: &mut PgConnection, area: &Area, by_model: bool) -> Result<Vec<Quality>> {
    // A part of a recording that a person split off has no call of its own.
    let which = if by_model { "" } else { "NOT" };
    let sql = format!(
        "SELECT coalesce(s.language, 'und'), coalesce(sum(s.machine_words), 0)::bigint, coalesce(sum(s.corrected_words), 0)::bigint,
                coalesce(sum(s.machine_disputed) FILTER (WHERE r.compared), 0)::bigint, coalesce(sum(s.machine_words) FILTER (WHERE r.compared), 0)::bigint
         FROM items i JOIN segments s ON s.item_id = i.id AND s.generation = i.generation
         LEFT JOIN LATERAL (SELECT bool_or(second_model_call_id IS NOT NULL) AS compared, bool_or(model_call_id IS NOT NULL) AS called
                            FROM segment_revisions WHERE segment_id = s.id) r ON true
         WHERE {{ITEMS}} AND i.certified_at >= $6 AND i.certified_at < $7 AND {which} (i.kind IN ('audio', 'video') OR coalesce(r.called, false))
         GROUP BY 1 ORDER BY 2 DESC"
    );
    area.rows(conn, &sql).await
}

/// Warnings about the sources of items added in the period, by code.
async fn warnings(conn: &mut PgConnection, area: &Area) -> Result<Vec<Value>> {
    let rows: Vec<(String, bool, i64, i64)> = area
        .rows(
            conn,
            "SELECT w.code, w.serious, count(*), count(*) FILTER (WHERE w.serious AND w.acknowledged_at IS NULL)
                     FROM items i JOIN item_warnings w ON w.item_id = i.id
                     WHERE {ITEMS} AND i.created_at >= $6 AND i.created_at < $7 GROUP BY 1, 2 ORDER BY 2 DESC, 3 DESC, 1",
        )
        .await?;
    Ok(rows.into_iter().map(|(code, serious, n, open)| json!({"code": code, "serious": serious, "count": n, "open": open})).collect())
}
const WARNINGS: &str = "Problems found in the sources of items added in the period and in their translated files, by kind. Open: serious ones that nobody has acknowledged yet.";

async fn work(conn: &mut PgConnection, area: &Area) -> Result<Value> {
    let count =
        |list: Vec<(String, i64)>, name: &str| -> Vec<Value> { list.into_iter().map(|(k, n)| json!({name: k, "count": n})).collect() };
    let by_status = area
        .rows(
            conn,
            "SELECT i.status, count(*) FROM items i WHERE {ITEMS} AND i.created_at >= $6 AND i.created_at < $7 GROUP BY 1 ORDER BY 2 DESC",
        )
        .await?;
    let by_kind = area
        .rows(
            conn,
            "SELECT i.kind, count(*) FROM items i WHERE {ITEMS} AND i.created_at >= $6 AND i.created_at < $7 GROUP BY 1 ORDER BY 2 DESC",
        )
        .await?;
    let audio: Vec<(String, String, f64)> = area
        .rows(conn, "SELECT to_char(i.created_at AT TIME ZONE 'Asia/Kuala_Lumpur', 'YYYY-MM-DD'), coalesce(i.languages_detected[1], i.language_hints[1], 'und'),
                            sum(i.duration_ms)::float8 / 3600000
                     FROM items i WHERE {ITEMS} AND i.duration_ms > 0 AND i.created_at >= $6 AND i.created_at < $7 GROUP BY 1, 2 ORDER BY 1, 2")
        .await?;
    let (draft, certified) = turnaround(conn, area).await?;
    let waiting = backlog(conn, area).await?;
    let quality = quality(conn, area, true).await?;
    let compared: i64 = quality.iter().map(|q| q.4).sum();
    let disputed: i64 = quality.iter().map(|q| q.3).sum();
    let (period_cost, workspace_today): (f64, f64) = area
        .row(conn, "SELECT coalesce(sum(m.cost_usd) FILTER (WHERE m.created_at >= $6 AND m.created_at < $7), 0),
                           coalesce(sum(m.cost_usd) FILTER (WHERE m.created_at >= date_trunc('day', now() AT TIME ZONE 'Asia/Kuala_Lumpur') AT TIME ZONE 'Asia/Kuala_Lumpur'), 0)
                    FROM model_call_log m JOIN items i ON i.id = m.item_id WHERE {ITEMS}")
        .await?;
    // The cap is for the whole department, so a department's figure counts every call.
    let (today, cap) = match (area.department, area.workspace) {
        (Some(d), None) => (spent_today(conn, d).await?, crate::settings::department(conn, d).await?.daily_cost_cap_usd),
        (Some(d), Some(_)) => (workspace_today, crate::settings::department(conn, d).await?.daily_cost_cap_usd),
        _ => (workspace_today, None),
    };
    let statements = area
        .rows(conn, "SELECT s.status, count(*) FROM statements s JOIN items i ON i.id = s.item_id WHERE {ITEMS} AND s.created_at >= $6 AND s.created_at < $7 GROUP BY 1 ORDER BY 2 DESC")
        .await?;
    let (due,): (i64,) = area
        .row(
            conn,
            "SELECT count(*) FROM items i WHERE {ITEMS} AND i.status <> 'disposed' AND i.retention_until < now() + interval '30 days'",
        )
        .await?;
    let reviewers: Vec<(Uuid, i64, i64, i64)> = if !area.by_person {
        vec![]
    } else {
        area
        .rows(conn, "SELECT who, sum(waiting)::bigint, sum(certified)::bigint, count(*) OVER () FROM (
                       SELECT i.last_edited_by AS who, 1 AS waiting, 0 AS certified FROM items i WHERE {ITEMS} AND i.status = 'needs_review' AND i.last_edited_by IS NOT NULL
                       UNION ALL
                       SELECT i.certified_by, 0, 1 FROM items i WHERE {ITEMS} AND i.certified_at >= $6 AND i.certified_at < $7) w GROUP BY 1 ORDER BY 3 DESC, 2 DESC LIMIT 50")
        .await?
    };
    let warnings = warnings(conn, area).await?;
    let people = People::load(conn, reviewers.iter().map(|r| Some(r.0))).await?;
    Ok(json!({
        "from": text(area.from), "to": text(area.to), "definitions": work_definitions(area.workspace.is_some()),
        "items_by_status": count(by_status, "status"), "items_by_kind": count(by_kind, "kind"),
        "audio_hours": audio.into_iter().map(|(d, l, h)| json!({"day": d, "language": l, "hours": h})).collect::<Vec<_>>(),
        "turnaround": {"upload_to_draft": spread(draft), "draft_to_certified": spread(certified)},
        "backlog": waiting.into_iter().map(|(b, n)| json!({"bucket": b, "count": n})).collect::<Vec<_>>(),
        "corrections_per_100_words": quality.iter().filter(|q| q.1 > 0).map(|q| json!({"language": q.0, "value": q.2 as f64 * 100.0 / q.1 as f64, "words": q.1})).collect::<Vec<_>>(),
        "disagree_rate": (compared > 0).then(|| disputed as f64 / compared as f64),
        "cost": {"today_usd": today, "period_usd": period_cost, "daily_cap_usd": cap},
        "statements_by_status": count(statements, "status"), "retention_due_30_days": due,
        "reviewers_total": reviewers.first().map_or(0, |r| r.3),
        "reviewers": reviewers.iter().map(|(id, waiting, certified, _)| json!({"user": people.get(Some(*id)), "waiting": waiting, "certified": certified})).collect::<Vec<_>>(),
        "source_warnings": warnings,
    }))
}

fn work_definitions(workspace: bool) -> Value {
    json!({
        "items_by_status": "Items added in the period, by their state now. Only items you may open are counted.",
        "items_by_kind": "Items added in the period, by kind.",
        "audio_hours": "Length of the recordings added in the period, by day (Malaysian time) and main language.",
        "turnaround": "Typical is the median: half took less. p90 means 9 of 10 took less. To draft: from adding the item to its latest machine text. To certified: from there to certification.",
        "backlog": "Items that wait to be checked now, by the time since their text was ready.",
        "corrections_per_100_words": "Words that differ between the machine's first text and the certified text, for every 100 the machine wrote. Recordings and scans certified in the period; typed text that no model wrote is not counted.",
        "disagree_rate": "Share of words that the second model heard differently, in items certified in the period that had a second check.",
        "cost": if workspace { "Estimated from provider prices. The figures are for this workspace; the daily limit is for its whole department." }
                else { "Estimated from provider prices. Today counts every call of the department. All paid calls share one daily limit." },
        "statements_by_status": "Statements started in the period, by their state now.",
        "retention_due_30_days": "Items whose keeping time has ended or ends within 30 days, and that are not disposed of.",
        "reviewers": "Waiting: unchecked items that the person was the last to correct. Certified: items the person certified in the period. Only administrators see this.",
        "source_warnings": WARNINGS,
    })
}

async fn platform(ctx: Ctx, Q(q): Q<Period>) -> Result<Json<Value>> {
    let mut tx = area_tx(&ctx, true).await?;
    let area = Area::new(&mut tx, &ctx.access, None, None, period(q.from.as_deref(), q.to.as_deref())?).await?;
    let (departments, storage, glasses): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM departments), (SELECT coalesce(sum(size), 0)::bigint FROM blobs WHERE deleted_at IS NULL),
                (SELECT count(*) FROM break_glass WHERE ended_at IS NULL AND expires_at > now())",
    )
    .fetch_one(&mut *tx)
    .await?;
    let (from_ms, to_ms) = (area.from.unix_timestamp() * 1000, area.to.unix_timestamp() * 1000);
    let (active, failed): (i64, i64) = sqlx::query_as(
        "SELECT count(DISTINCT actor) FILTER (WHERE action = 'session.start'), coalesce(sum(CASE WHEN action = 'sign_in.failures_counted' THEN (detail::jsonb->>'count')::bigint ELSE 1 END) FILTER (WHERE action IN ('sign_in.failed', 'sign_in.code_failed', 'sign_in.failures_counted')), 0)::bigint
         FROM audit_log WHERE chain = '00000000-0000-0000-0000-000000000000' AND at_ms >= $1 AND at_ms < $2",
    )
    .bind(from_ms)
    .bind(to_ms)
    .fetch_one(&mut *tx)
    .await?;
    let days: Vec<(String, i64, f64)> = area
        .rows(&mut tx, "SELECT to_char(i.created_at AT TIME ZONE 'Asia/Kuala_Lumpur', 'YYYY-MM-DD'), count(*), coalesce(sum(i.duration_ms), 0)::float8 / 3600000
                        FROM items i WHERE {ITEMS} AND i.created_at >= $6 AND i.created_at < $7 GROUP BY 1 ORDER BY 1")
        .await?;
    let (depth, oldest) = super::health::queue(&mut tx, &ctx.state).await?;
    let jobs: Vec<(String, i64, i64, Option<f64>, Option<f64>)> = sqlx::query_as(
        "SELECT kind, count(*) FILTER (WHERE status = 'done'), count(*) FILTER (WHERE status = 'failed'),
                percentile_cont(0.5) WITHIN GROUP (ORDER BY extract(epoch FROM finished_at - started_at)::float8) FILTER (WHERE status = 'done'),
                percentile_cont(0.9) WITHIN GROUP (ORDER BY extract(epoch FROM finished_at - started_at)::float8) FILTER (WHERE status = 'done')
         FROM jobs WHERE finished_at >= $1 AND finished_at < $2 GROUP BY 1 ORDER BY 1",
    )
    .bind(area.from)
    .bind(area.to)
    .fetch_all(&mut *tx)
    .await?;
    let ai: Vec<(String, Option<Uuid>, Option<String>, i64, i64, i64, f64)> = sqlx::query_as(
        "SELECT m.model, m.department_id, d.name, count(*), coalesce(sum(m.input_tokens), 0)::bigint, coalesce(sum(m.output_tokens), 0)::bigint, coalesce(sum(m.cost_usd), 0)
         FROM model_call_log m LEFT JOIN departments d ON d.id = m.department_id
         WHERE m.status <> 'refused' AND m.created_at >= $1 AND m.created_at < $2 GROUP BY 1, 2, 3 ORDER BY 7 DESC",
    )
    .bind(area.from)
    .bind(area.to)
    .fetch_all(&mut *tx)
    .await?;
    let chains = super::health::chains(&mut tx).await?;
    let broken = chains.iter().filter(|c| c.valid == Some(false)).count();
    // A good result that is too old counts as none.
    let valid = chains.iter().filter(|c| c.valid == Some(true) && !c.overdue).count();
    Ok(Json(json!({
        "from": text(area.from), "to": text(area.to),
        "definitions": {
            "departments": "Departments that exist now.",
            "active_users": "People who signed in during the period.",
            "items_by_day": "Items added, by day (Malaysian time).",
            "audio_hours_by_day": "Length of the recordings added, by day (Malaysian time).",
            "queue": "Jobs waiting now, and the longest time for which a person or a batch with waiting work was not served.",
            "jobs": "Jobs that ended in the period. Times are from start to end of the last attempt.",
            "ai": "Calls that were sent to a model in the period. Costs are estimated from provider prices.",
            "storage_bytes": "Size of all stored files before encryption.",
            "chains": "Audit logs by the result of their last check. Unchecked are those without one in the last two hours.",
            "open_break_glass": "Emergency access that is open now.",
            "failed_sign_ins": "Wrong passwords and wrong codes in the period.",
            "source_warnings": WARNINGS,
        },
        "departments": departments, "active_users": active,
        "items_by_day": days.iter().map(|d| json!({"day": d.0, "count": d.1})).collect::<Vec<_>>(),
        "audio_hours_by_day": days.iter().filter(|d| d.2 > 0.0).map(|d| json!({"day": d.0, "hours": d.2})).collect::<Vec<_>>(),
        "queue": {"depth": depth, "oldest_wait_s": oldest},
        "jobs": jobs.into_iter().map(|(kind, ok, failed, m, p)| json!({"kind": kind, "ok": ok, "failed": failed, "median_s": m, "p90_s": p})).collect::<Vec<_>>(),
        "ai": ai.into_iter().map(|(model, id, name, calls, input, output, cost)| json!({"model": model, "department_id": id, "department": name.unwrap_or_else(|| "-".into()),
            "calls": calls, "input_tokens": input, "output_tokens": output, "cost_usd": cost})).collect::<Vec<_>>(),
        "storage_bytes": storage,
        "chains": {"valid": valid, "broken": broken, "unchecked": chains.len() - valid - broken},
        "open_break_glass": glasses, "failed_sign_ins": failed, "source_warnings": warnings(&mut tx, &area).await?,
    })))
}
