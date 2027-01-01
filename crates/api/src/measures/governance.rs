//! What AI is used for, under which rules, and what still needs a person.

use super::{Area, area_tx};
use crate::api::{Api, doc};
use crate::audit;
use crate::authz::Role;
use crate::broker::prompts;
use crate::ctx::Ctx;
use crate::error::Result;
use crate::routes::people::glass_values;
use crate::util::{Q, list, now, start_of_today, text, text_opt};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Governance";
    api.get(
        "/governance/overview",
        overview,
        doc(T, "AI register, rules, review, emergency access, audit chains and retention")
            .query::<Which>()
            .ok("Governance")
            .note("Calls and costs are for the last 30 days. Without department_id: every department, for platform staff. In a department, break_glass and chains are empty for anybody but its administrators."),
    );
    api.get(
        "/governance/prompts",
        prompt_list,
        doc(T, "Every instruction the models are given, word for word").ok("{items: [Prompt], next: string?}"),
    );
}

#[derive(Deserialize, JsonSchema)]
struct Which {
    department_id: Option<Uuid>,
}

async fn overview(ctx: Ctx, Q(q): Q<Which>) -> Result<Json<Value>> {
    let mut tx = area_tx(&ctx, q.department_id.is_none()).await?;
    let from = now() - time::Duration::days(30);
    let area = Area::new(&mut tx, &ctx.access, q.department_id, None, (from, now())).await?;
    let models: Vec<(String, String, Vec<String>, i64, f64, Option<OffsetDateTime>)> = sqlx::query_as(
        "SELECT model, host, array_agg(DISTINCT purpose ORDER BY purpose), count(*), coalesce(sum(cost_usd), 0), max(created_at) FROM model_call_log
         WHERE status <> 'refused' AND ($1::uuid IS NULL OR department_id = $1) AND created_at >= $2 GROUP BY 1, 2 ORDER BY 4 DESC",
    )
    .bind(q.department_id)
    .bind(from)
    .fetch_all(&mut *tx)
    .await?;
    let departments: Vec<(Uuid, String, sqlx::types::Json<crate::settings::DepartmentSettings>, i64, i64, f64, f64)> = sqlx::query_as(
        "SELECT d.id, d.name, d.settings, count(m.id) FILTER (WHERE m.status <> 'refused'), count(m.id) FILTER (WHERE m.status = 'refused'),
                coalesce(sum(m.cost_usd), 0), coalesce(sum(m.cost_usd) FILTER (WHERE m.created_at >= $3), 0)
         FROM departments d LEFT JOIN model_call_log m ON m.department_id = d.id AND m.created_at >= $2
         WHERE $1::uuid IS NULL OR d.id = $1 GROUP BY d.id ORDER BY lower(d.name)",
    )
    .bind(q.department_id)
    .bind(from)
    .bind(start_of_today())
    .fetch_all(&mut *tx)
    .await?;
    let (waiting, certified): (i64, i64) =
        area.row(&mut tx, "SELECT count(*) FILTER (WHERE i.status = 'needs_review'), count(*) FILTER (WHERE i.status = 'certified') FROM items i WHERE {ITEMS}").await?;
    let (segments, edited, words, disputed): (i64, i64, i64, i64) = area
        .row(&mut tx, "SELECT count(*), count(*) FILTER (WHERE s.edited), coalesce(sum(s.machine_words) FILTER (WHERE r.compared), 0)::bigint, coalesce(sum(s.machine_disputed) FILTER (WHERE r.compared), 0)::bigint
                       FROM items i JOIN segments s ON s.item_id = i.id AND s.generation = i.generation
                       LEFT JOIN LATERAL (SELECT bool_or(second_model_call_id IS NOT NULL) AS compared FROM segment_revisions WHERE segment_id = s.id) r ON true
                       WHERE {ITEMS} AND i.status <> 'disposed'")
        .await?;
    let (overdue, due, held): (i64, i64, i64) = area
        .row(&mut tx, "SELECT count(*) FILTER (WHERE i.retention_until <= now()), count(*) FILTER (WHERE i.retention_until > now() AND i.retention_until < now() + interval '30 days'),
                              count(*) FILTER (WHERE i.legal_hold) FROM items i WHERE {ITEMS} AND i.status <> 'disposed'")
        .await?;
    // Which items these are is for the department to know.
    let late: Vec<(Uuid, OffsetDateTime, bool)> = if area.totals_only() {
        vec![]
    } else {
        area
        .rows(&mut tx, "SELECT i.id, i.retention_until, i.legal_hold FROM items i WHERE {ITEMS} AND i.status <> 'disposed' AND i.retention_until < now() + interval '30 days'
                        ORDER BY i.retention_until LIMIT 100")
        .await?
    };
    let mut admins = crate::custody::admin_lists(&mut tx).await?;
    // Who opened a department in an emergency and why, and the state of its log, are for those who may read them elsewhere.
    let oversees = ctx.access.platform_role().is_some() || q.department_id.is_some_and(|d| ctx.access.reads_log(d));
    let only = q.department_id.map(|d| vec![d]);
    let glasses = if oversees { glass_values(&mut tx, only.as_deref(), true).await?.0 } else { vec![] };
    let mut chains = vec![];
    for (department, name) in if oversees { audit::all_chains(&mut tx).await? } else { vec![] } {
        if q.department_id.is_some() && department != q.department_id {
            continue;
        }
        let check: Option<Value> = sqlx::query_scalar("SELECT value FROM settings WHERE key = $1")
            .bind(format!("chain:{}", audit::chain_id(department)))
            .fetch_optional(&mut *tx)
            .await?;
        let entries: Option<i64> = sqlx::query_scalar("SELECT max(seq) FROM audit_log WHERE chain = $1")
            .bind(audit::chain_id(department))
            .fetch_one(&mut *tx)
            .await?;
        let check = check.unwrap_or_default();
        chains.push(json!({"department_id": department, "name": name, "valid": check["valid"].as_bool(), "entries": entries.unwrap_or(0), "checked_at": check["checked_at"].as_str()}));
    }
    Ok(Json(json!({
        "from": text(from), "to": text(area.to),
        "models": models.into_iter().map(|(model, host, purposes, calls, cost, last)| json!({"model": model, "host": host, "purposes": purposes, "calls": calls,
            "cost_usd": cost, "last_used_at": text_opt(last)})).collect::<Vec<_>>(),
        "departments": departments.into_iter().map(|(id, name, settings, calls, refused, cost, today)| json!({"id": id, "name": name, "settings": settings, "calls": calls,
            "refused": refused, "cost_usd": cost, "cost_today_usd": today, "admins": admins.remove(&id).unwrap_or_default()})).collect::<Vec<_>>(),
        "review": {"needs_review": waiting, "certified": certified, "segments": segments, "segments_edited": edited, "words": words, "words_disagreed": disputed},
        "break_glass": glasses, "chains": chains, "signing_key": audit::signing_key(&mut tx, &ctx.state).await?,
        "retention": {"overdue": overdue, "due_30_days": due, "on_hold": held,
            "items": late.into_iter().map(|(id, until, held)| json!({"id": id, "retention_until": text(until), "legal_hold": held})).collect::<Vec<_>>()},
    })))
}

async fn prompt_list(ctx: Ctx) -> Result<Json<Value>> {
    if ctx.access.platform_role().is_none() && ctx.access.department_ids().is_empty() {
        ctx.access.require_platform(Role::Viewer)?;
    }
    let endpoints = crate::broker::openai::list(&mut *ctx.tx().await?).await?;
    Ok(Json(list(
        prompts::ALL
            .iter()
            .map(|p| json!({"id": p.id, "purpose": p.purpose, "version": p.version, "sha256": p.sha256(), "text": p.text, "model": endpoints.iter().find(|e|e.purposes.iter().any(|j|j==p.purpose)).map_or(&ctx.state.cfg.model_text,|e|&e.model)}))
            .collect(),
    )))
}
