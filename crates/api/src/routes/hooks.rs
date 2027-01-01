//! Webhooks of a department.

use crate::api::{Api, doc};
use crate::authz::Role;
use crate::crypto::{new_token, place};
use crate::ctx::Ctx;
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::settings::AiSettings;
use crate::util::{Body, Id, list, newest, text};
use crate::{keys, webhooks};
use axum::Json;
use axum::http::StatusCode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Webhooks";
    api.get("/webhooks", all, doc(T, "Webhooks of the departments I administer").ok("{items: [Webhook], next: string?}"));
    api.post("/webhooks", create, doc(T, "Add a webhook").body::<NewHook>()
        .ok("{id: uuid, department_id: uuid, url: string, events: [string], created_at: time, last_delivery: any, secret: string}")
        .note("The secret is shown once. Each delivery carries X-Echoes-Signature: t=UNIX,v1=HEX, where HEX is HMAC-SHA256 of \"t.body\" with the secret."));
    api.delete("/webhooks/{id}", remove, doc(T, "Remove a webhook"));
    api.get(
        "/webhooks/{id}/deliveries",
        deliveries,
        doc(T, "Latest deliveries")
            .ok("{items: [WebhookDelivery], next: string?, total: int}")
            .note("The newest 100. total counts all that are kept."),
    );
    api.post("/webhooks/{id}/test", test, doc(T, "Send a test delivery").ok("{delivery_id: uuid}"));
}

type Row = (Uuid, Uuid, String, Vec<String>, OffsetDateTime, Option<bool>, Option<OffsetDateTime>);
async fn all(ctx: Ctx) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT w.id, w.department_id, w.url, w.events, w.created_at, d.ok, d.at FROM webhooks w
         LEFT JOIN LATERAL (SELECT status = 'ok' AS ok, coalesce(finished_at, created_at) AS at FROM webhook_deliveries
                            WHERE webhook_id = w.id AND attempt > 0 ORDER BY created_at DESC LIMIT 1) d ON true
         WHERE w.deleted_at IS NULL ORDER BY w.created_at DESC",
    )
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(list(
        rows.into_iter()
            .filter(|r| ctx.access.department_role(r.1) == Some(Role::Admin))
            .map(|(id, department, url, events, at, ok, last)| {
                json!({"id": id, "department_id": department, "url": url, "events": events, "created_at": text(at),
                    "last_delivery": last.map(|l| json!({"ok": ok, "at": text(l)}))})
            })
            .collect(),
    )))
}

#[derive(Deserialize, JsonSchema)]
struct NewHook {
    department_id: Uuid,
    url: String,
    events: Vec<String>,
}
async fn create(ctx: Ctx, Body(b): Body<NewHook>) -> Result<Json<Value>> {
    ctx.access.require_department(b.department_id, Role::Admin)?;
    let mut events = b.events;
    events.sort();
    events.dedup();
    if events.is_empty() || !events.iter().all(|e| webhooks::EVENTS.contains(&e.as_str())) {
        return Err(AppError::invalid("Choose at least one known event."));
    }
    let mut tx = ctx.tx().await?;
    let settings = AiSettings::load(&mut tx, &ctx.state).await?;
    let url = webhooks::check_url(&ctx.state.cfg, &settings, b.url.trim())?.to_string();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM webhooks WHERE department_id = $1 AND deleted_at IS NULL")
        .bind(b.department_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= 20 {
        return Err(AppError::conflict("too_many", "A department can have at most 20 webhooks."));
    }
    let id = Uuid::new_v4();
    let secret = format!("whsec_{}", new_token().0);
    let key = keys::department(&mut tx, &ctx.state, b.department_id).await?;
    let at: OffsetDateTime = sqlx::query_scalar(
        "INSERT INTO webhooks (id, department_id, url, secret_sealed, events, created_by) VALUES ($1,$2,$3,$4,$5,$6) RETURNING created_at",
    )
    .bind(id)
    .bind(b.department_id)
    .bind(&url)
    .bind(key.seal_str(place("webhooks", "secret", &id.to_string(), None), &secret)?)
    .bind(&events)
    .bind(ctx.user_id())
    .fetch_one(&mut *tx)
    .await?;
    tx.audit(Some(b.department_id), "webhook.created", ("webhook", id), json!({"events": events}));
    tx.commit().await?;
    Ok(Json(
        json!({"id": id, "department_id": b.department_id, "url": url, "events": events, "created_at": text(at), "last_delivery": null, "secret": secret}),
    ))
}

async fn department(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<Uuid> {
    let d: Option<Uuid> = sqlx::query_scalar("SELECT department_id FROM webhooks WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    let d = d.ok_or_else(AppError::not_found)?;
    ctx.access.require_department(d, Role::Admin)?;
    Ok(d)
}

async fn remove(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    let d = department(&mut tx, &ctx, id).await?;
    sqlx::query("UPDATE webhooks SET deleted_at = now() WHERE id = $1").bind(id).execute(&mut *tx).await?;
    // Nobody would send them any more, and what waits is never cleaned up.
    let cancelled = sqlx::query(
        "UPDATE webhook_deliveries SET status = 'failed', error = 'The webhook was removed.', finished_at = now() WHERE webhook_id = $1 AND status = 'pending'",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.audit(Some(d), "webhook.removed", ("webhook", id), json!({"cancelled_deliveries": cancelled}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn deliveries(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    department(&mut tx, &ctx, id).await?;
    type Row = (Uuid, String, OffsetDateTime, i32, Option<i32>, String, Option<String>, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, event, created_at, attempt, status_code, status, error, count(*) OVER () FROM webhook_deliveries WHERE webhook_id = $1 ORDER BY created_at DESC LIMIT 100",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let total = rows.first().map_or(0, |r| r.7);
    let items = rows
        .into_iter()
        .map(|(id, event, at, attempt, code, status, error, _)| {
            json!({"id": id, "event": event, "at": text(at), "attempt": attempt, "status_code": code, "ok": status == "ok", "error": error})
        })
        .collect();
    Ok(Json(newest((items, total))))
}

async fn test(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let d = department(&mut tx, &ctx, id).await?;
    // Only now: nobody uses up the tries of somebody else's webhook.
    ctx.state.limits.take(&format!("hooktest:{id}"), 6.0, 3.0)?;
    let delivery = webhooks::deliver(&mut tx, id, d, "test", json!({"department_id": d})).await?;
    tx.audit(Some(d), "webhook.tested", ("webhook", id), json!({"delivery_id": delivery}));
    tx.commit().await?;
    Ok(Json(json!({"delivery_id": delivery})))
}
