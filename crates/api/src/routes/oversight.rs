//! The audit log, its export and verification, and the record of every model call.

use crate::api::{Api, doc};
use crate::audit::{self, Row, chain_id};
use crate::authz::{self, Role, VISIBLE};
use crate::ctx::Ctx;
use crate::db::{Scope, Tx};
use crate::error::{AppError, Result};
use crate::operator;
use crate::state::AppState;
use crate::util::{Body, Page, People, Q, ms_to_text, parse_time, text};
use axum::Json;
use axum::body::{Body as HttpBody, Bytes};
use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Audit";
    api.get(
        "/audit",
        list,
        doc(T, "Audit entries, newest first")
            .key("audit:read")
            .query::<AuditQuery>()
            .ok("{items: [AuditEntry], next: string?}")
            .note("Name one chain: department_id, for its administrators, or platform=true, for platform staff. action matches from the start, so item. finds every item action."),
    );
    api.get(
        "/audit/export",
        export,
        doc(T, "The same entries as a file, oldest first, for the same people").key("audit:read").query::<AuditQuery>().file("text/csv"),
    );
    api.get(
        "/audit/verify",
        verify,
        doc(T, "Recompute every hash of a chain and check its signed checkpoints, for those who may read it")
            .query::<Chain>()
            .ok("{valid: bool, problem: ChainProblem?, entries: int, broken_at: int?, checkpoints: int, last_checkpoint_at: time?}"),
    );
    api.get(
        "/audit/heads",
        heads,
        doc(T, "The end of an audit log in a signed file, to keep somewhere else")
            .query::<Chain>()
            .ok("{format: string, made_at: time, key_fingerprint: string, public_key: string, chains: [{chain: uuid, department_id: uuid?, name: string, entries: int, head: string, checkpoint: any}], signature: string}")
            .note("With platform=true the file holds the ends of every department's log too. `echoes-api verify-audit --against heads.json` compares a log with it later."),
    );
    api.post(
        "/audit/checkpoint",
        checkpoint,
        doc(T, "Sign the head of a chain now")
            .body::<Chain>()
            .ok("{seq: int, entry_hash: string, at: time, signature: string, key_fingerprint: string}"),
    );
    api.get(
        "/model-calls",
        model_calls,
        doc(T, "Every call to a model, also the refused ones")
            .key("audit:read")
            .query::<CallQuery>()
            .ok("{items: [ModelCall], next: string?}")
            .note("With department_id for administrators of the department, with item_id for administrators of its case: only calls about items they may open. Platform staff see every call, without the item, the job, the person and all hashes."),
    );
    api.get(
        "/signing-key",
        signing_key,
        doc(T, "The key that signs evidence packs and audit logs here, for anybody who wants to check one").public().ok("SigningKey"),
    );
}

async fn signing_key(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(audit::signing_key(&mut *state.db.acquire().await?, &state).await?))
}

/// true, "true" or "1", because queries carry text and bodies carry booleans.
#[derive(Deserialize, JsonSchema, Clone)]
#[serde(untagged)]
enum Flag {
    Is(bool),
    Text(String),
}
#[derive(Deserialize, JsonSchema)]
struct Chain {
    department_id: Option<Uuid>,
    platform: Option<Flag>,
}
fn chain(department: Option<Uuid>, platform: &Option<Flag>) -> Result<Option<Uuid>> {
    let platform = match platform {
        Some(Flag::Is(b)) => *b,
        Some(Flag::Text(t)) => t == "true" || t == "1",
        None => false,
    };
    match (department, platform) {
        (Some(d), false) => Ok(Some(d)),
        (None, true) => Ok(None),
        _ => Err(AppError::invalid("Name one audit log: department_id, or platform=true.")),
    }
}

#[derive(Deserialize, JsonSchema, Clone)]
struct AuditQuery {
    department_id: Option<Uuid>,
    platform: Option<Flag>,
    action: Option<String>,
    /// An account id, or worker or system.
    actor: Option<String>,
    object_id: Option<String>,
    from: Option<String>,
    to: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
    /// csv or json, for the export
    format: Option<String>,
}

struct Filter {
    chain: Uuid,
    action: Option<String>,
    actor: Option<String>,
    object: Option<String>,
    from_ms: i64,
    to_ms: i64,
}
impl Filter {
    fn new(q: AuditQuery, department: Option<Uuid>) -> Result<Self> {
        let filled = |v: Option<String>| v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let ms = |t: Option<String>, end: bool, default: i64| match filled(t) {
            Some(t) => parse_time(&t, end).map(|t| t.unix_timestamp() * 1000),
            None => Ok(default),
        };
        Ok(Self {
            chain: chain_id(department),
            action: filled(q.action),
            actor: filled(q.actor),
            object: filled(q.object_id),
            from_ms: ms(q.from, false, 0)?,
            to_ms: ms(q.to, true, i64::MAX)?,
        })
    }
    /// Entries on one side of `seq`, newest or oldest first.
    async fn page(&self, conn: &mut PgConnection, newest_first: bool, seq: i64, limit: i64) -> Result<Vec<Row>> {
        let (side, order) = if newest_first { ("<", "DESC") } else { (">", "ASC") };
        let sql = format!(
            "SELECT seq, department_id, actor, action, object_type, object_id, detail, at_ms, request_id, body_hash, prev_hash, entry_hash FROM audit_log
             WHERE chain = $1 AND seq {side} $2 AND ($3::text IS NULL OR starts_with(action, $3)) AND ($4::text IS NULL OR actor IN ($4, 'user:' || $4, 'service:' || $4))
               AND ($5::text IS NULL OR object_id = $5) AND at_ms >= $6 AND at_ms < $7 ORDER BY seq {order} LIMIT $8"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(self.chain)
            .bind(seq)
            .bind(&self.action)
            .bind(&self.actor)
            .bind(&self.object)
            .bind(self.from_ms)
            .bind(self.to_ms)
            .bind(limit)
            .fetch_all(conn)
            .await?)
    }
}

/// "user:<id>" to the kind and the id.
fn actor_of(actor: &str) -> (&'static str, Option<Uuid>) {
    match actor.split_once(':') {
        Some(("user", id)) => ("user", id.parse().ok()),
        Some(("service", id)) => ("service", id.parse().ok()),
        Some(("server", _)) => ("server", None),
        _ => ("system", None),
    }
}
async fn values(conn: &mut PgConnection, rows: &[Row]) -> Result<Vec<Value>> {
    let people = People::load(conn, rows.iter().map(|r| actor_of(&r.actor).1)).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let (kind, id) = actor_of(&r.actor);
            let actor_name = match (id, r.actor.strip_prefix(operator::PREFIX)) {
                (Some(id), _) => Some(people.name(id).to_owned()),
                (None, Some(name)) => Some(format!("{} ({name})", operator::TITLE)),
                _ => None,
            };
            json!({"seq": r.seq, "at": ms_to_text(r.at_ms), "department_id": r.department_id, "actor": people.get(id), "actor_kind": kind, "actor_name": actor_name, "action": r.action,
                "object_type": r.object_type, "object_id": r.object_id, "detail": serde_json::from_str::<Value>(&r.detail).unwrap_or_default(), "request_id": r.request_id,
                "entry_hash": r.entry_hash, "prev_hash": r.prev_hash, "body_hash": r.body_hash})
        })
        .collect())
}

async fn list(ctx: Ctx, Q(q): Q<AuditQuery>) -> Result<Json<Value>> {
    let department = chain(q.department_id, &q.platform)?;
    ctx.access.require_log(department)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let before = match q.cursor.as_deref().filter(|c| !c.is_empty()) {
        Some(c) => c.parse().map_err(|_| AppError::invalid("The cursor is not valid."))?,
        None => i64::MAX,
    };
    let filter = Filter::new(q, department)?;
    let mut tx = ctx.tx().await?;
    let rows = filter.page(&mut tx, true, before, limit).await?;
    let next = (rows.len() as i64 == limit).then(|| rows.last().map(|r| r.seq.to_string())).flatten();
    Ok(Json(json!({"items": values(&mut tx, &rows).await?, "next": next})))
}

/// A cell that a spreadsheet will not take for a formula.
fn cell(text: &str) -> String {
    let risky = text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    format!("\"{}{}\"", if risky { "'" } else { "" }, text.replace('"', "\"\""))
}
const COLUMNS: [&str; 13] = [
    "seq",
    "at",
    "department_id",
    "actor_kind",
    "actor_id",
    "actor_name",
    "action",
    "object_type",
    "object_id",
    "detail",
    "request_id",
    "prev_hash",
    "entry_hash",
];
fn csv_line(v: &Value) -> String {
    let get = |k: &str| match &v[k] {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let actor = |k: &str| v["actor"][k].as_str().unwrap_or("").to_owned();
    let cells: Vec<String> = COLUMNS
        .iter()
        .map(|c| match *c {
            "actor_id" => cell(&actor("id")),
            other => cell(&get(other)),
        })
        .collect();
    cells.join(",") + "\r\n"
}

async fn export(ctx: Ctx, Q(q): Q<AuditQuery>) -> Result<Response> {
    let department = chain(q.department_id, &q.platform)?;
    ctx.access.require_log(department)?;
    let csv = match q.format.as_deref().unwrap_or("csv") {
        "csv" => true,
        "json" => false,
        _ => return Err(AppError::invalid("format must be csv or json.")),
    };
    let filter = Filter::new(q, department)?;
    let mut tx = ctx.tx().await?;
    // The entry about this export comes after the last one that is exported.
    let last: Option<i64> =
        sqlx::query_scalar("SELECT max(seq) FROM audit_log WHERE chain = $1").bind(filter.chain).fetch_one(&mut *tx).await?;
    let last = last.unwrap_or(0);
    tx.audit(
        department,
        "audit.exported",
        ("audit_log", filter.chain),
        json!({"format": if csv { "csv" } else { "json" }, "action": filter.action, "up_to_seq": last}),
    );
    tx.commit().await?;
    let stream = async_stream::try_stream! {
        let failed = |e: AppError| std::io::Error::other(e.message);
        if csv {
            yield Bytes::from(COLUMNS.join(",") + "\r\n");
        } else {
            yield Bytes::from_static(b"[");
        }
        let (mut seq, mut first) = (0i64, true);
        loop {
            let mut tx = ctx.tx().await.map_err(failed)?;
            let rows = filter.page(&mut tx, false, seq, 1000).await.map_err(failed)?;
            let mut out = String::new();
            for v in values(&mut tx, &rows[..rows.iter().position(|r| r.seq > last).unwrap_or(rows.len())]).await.map_err(failed)? {
                if csv {
                    out.push_str(&csv_line(&v));
                } else {
                    out.push_str(if first { "\n" } else { ",\n" });
                    out.push_str(&v.to_string());
                }
                first = false;
            }
            drop(tx);
            yield Bytes::from(out);
            match rows.last() {
                Some(r) if rows.len() == 1000 && r.seq < last => seq = r.seq,
                _ => break,
            }
        }
        if !csv {
            yield Bytes::from_static(b"\n]\n");
        }
    };
    let stream: std::pin::Pin<Box<dyn futures_util::Stream<Item = std::io::Result<Bytes>> + Send>> = Box::pin(stream);
    let mut response = HttpBody::from_stream(stream).into_response();
    let (kind, name) = if csv {
        ("text/csv; charset=utf-8", "attachment; filename=\"audit.csv\"")
    } else {
        ("application/json", "attachment; filename=\"audit.json\"")
    };
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    response.headers_mut().insert(header::CONTENT_DISPOSITION, HeaderValue::from_static(name));
    Ok(response)
}

async fn verify(ctx: Ctx, Q(q): Q<Chain>) -> Result<Json<Value>> {
    let department = chain(q.department_id, &q.platform)?;
    ctx.access.require_log(department)?;
    ctx.state.limits.take(&format!("verify-chain:{}", ctx.user_id()), 10.0, 10.0)?;
    Ok(Json(serde_json::to_value(audit::verify_and_store(&ctx.state, department).await?)?))
}

async fn heads(ctx: Ctx, Q(q): Q<Chain>) -> Result<Response> {
    let department = chain(q.department_id, &q.platform)?;
    ctx.access.require_log(department)?;
    let mut tx = if department.is_none() { ctx.tx_scope(Scope::System).await? } else { ctx.tx().await? };
    let file = audit::heads(&mut tx, &ctx.state.signing, department, true).await?;
    let mut response = Json(file).into_response();
    response.headers_mut().insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"audit-heads.json\""));
    Ok(response)
}

async fn checkpoint(ctx: Ctx, Body(b): Body<Chain>) -> Result<Json<Value>> {
    let department = chain(b.department_id, &b.platform)?;
    ctx.access.require_scope(department, Role::Admin)?;
    let mut tx = ctx.tx().await?;
    tx.audit(department, "audit.checkpoint", ("audit_log", chain_id(department)), json!({}));
    tx.commit().await?;
    let mut tx = ctx.tx().await?;
    let point = tx.checkpoint(department).await?.ok_or_else(AppError::not_found)?;
    tx.commit().await?;
    Ok(Json(
        json!({"seq": point.seq, "entry_hash": point.entry_hash, "at": ms_to_text(point.at_ms), "signature": point.signature, "key_fingerprint": point.key_fingerprint}),
    ))
}

#[derive(Deserialize, JsonSchema)]
struct CallQuery {
    department_id: Option<Uuid>,
    item_id: Option<Uuid>,
    purpose: Option<String>,
    /// ok, error or refused
    status: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}
#[derive(sqlx::FromRow)]
struct Call {
    id: Uuid,
    created_at: OffsetDateTime,
    department_id: Option<Uuid>,
    purpose: String,
    provider: String,
    host: String,
    model: String,
    prompt_id: Option<String>,
    prompt_version: Option<String>,
    masking: Option<Value>,
    prompt_sha256: Option<String>,
    input_sha256: Option<String>,
    request_sha256: Option<String>,
    output_sha256: Option<String>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    audio_ms: Option<i64>,
    cost_usd: Option<f64>,
    cost_estimated: bool,
    latency_ms: Option<i64>,
    attempts: i32,
    status: String,
    error_code: Option<String>,
    policy_decision: String,
    policy_reason: Option<String>,
    job_id: Option<Uuid>,
    item_id: Option<Uuid>,
    requested_by: Option<Uuid>,
}
impl Call {
    fn without_traces(self) -> Self {
        Self {
            prompt_sha256: None,
            input_sha256: None,
            request_sha256: None,
            output_sha256: None,
            job_id: None,
            item_id: None,
            requested_by: None,
            ..self
        }
    }
}
/// Whose calls are shown, and how much of them.
enum Sight {
    /// Calls about items the caller may open, with everything.
    Items,
    /// Every call, without what leads to an item, a person or a text.
    Totals,
}
async fn call_tx(ctx: &Ctx, q: &CallQuery) -> Result<(Tx, Sight)> {
    match (q.item_id, q.department_id) {
        (Some(item), _) => {
            let mut tx = ctx.tx().await?;
            authz::item(&mut tx, &ctx.access, item, ctx.access.log_role()).await?;
            Ok((tx, Sight::Items))
        }
        (None, Some(d)) if ctx.access.reads_log(d) || ctx.access.platform_role().is_none() => {
            ctx.access.require_log(Some(d))?;
            Ok((ctx.tx().await?, Sight::Items))
        }
        _ => {
            ctx.access.require_platform(Role::Viewer)?;
            Ok((ctx.tx_scope(Scope::System).await?, Sight::Totals))
        }
    }
}
async fn model_calls(ctx: Ctx, Q(q): Q<CallQuery>) -> Result<Json<Value>> {
    let page = Page::new(q.cursor.as_deref(), q.limit)?;
    let (mut tx, sight) = call_tx(&ctx, &q).await?;
    let v = authz::visible(&mut tx, &ctx.access).await?;
    let open = matches!(sight, Sight::Items);
    let rows: Vec<Call> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT m.* FROM model_call_log m WHERE (NOT $4 OR EXISTS (SELECT 1 FROM items i WHERE i.id = m.item_id AND {VISIBLE}))
           AND ($5::uuid IS NULL OR m.department_id = $5) AND ($6::uuid IS NULL OR m.item_id = $6) AND ($7::text IS NULL OR m.purpose = $7)
           AND ($8::text IS NULL OR m.status = $8) AND (m.created_at, m.id) < ($9, $10) ORDER BY m.created_at DESC, m.id DESC LIMIT $11"
    )))
    .bind(&v.workspaces)
    .bind(&v.admin)
    .bind(v.user_id)
    .bind(open)
    .bind(q.department_id)
    .bind(q.item_id)
    .bind(q.purpose.filter(|p| !p.is_empty()))
    .bind(q.status.filter(|p| !p.is_empty()))
    .bind(page.before)
    .bind(page.before_id)
    .bind(page.limit)
    .fetch_all(&mut *tx)
    .await?;
    let people = People::load(&mut tx, rows.iter().map(|r| r.requested_by).filter(|_| open)).await?;
    let next = page.next(&rows.iter().map(|r| (r.created_at, r.id)).collect::<Vec<_>>());
    let items: Vec<Value> = rows
        .into_iter()
        .map(|c| if open { c } else { c.without_traces() })
        .map(|c| {
            json!({"id": c.id, "at": text(c.created_at), "department_id": c.department_id, "purpose": c.purpose, "provider": c.provider, "host": c.host, "model": c.model,
                "masking":c.masking,"prompt_id": c.prompt_id, "prompt_version": c.prompt_version, "prompt_sha256": c.prompt_sha256, "input_sha256": c.input_sha256, "request_sha256": c.request_sha256, "output_sha256": c.output_sha256,
                "input_tokens": c.input_tokens, "output_tokens": c.output_tokens, "audio_ms": c.audio_ms, "cost_usd": c.cost_usd, "cost_estimated": c.cost_estimated, "latency_ms": c.latency_ms, "attempts": c.attempts,
                "status": c.status, "error_code": c.error_code, "policy_decision": c.policy_decision, "policy_reason": c.policy_reason, "job_id": c.job_id, "item_id": c.item_id,
                "user": people.get(c.requested_by)})
        })
        .collect();
    Ok(Json(json!({"items": items, "next": next})))
}

#[cfg(test)]
mod tests {
    use super::cell;

    #[test]
    fn cells_are_quoted_and_never_formulas() {
        assert_eq!(cell("a \"b\""), "\"a \"\"b\"\"\"");
        assert_eq!(cell("=1+1"), "\"'=1+1\"");
    }
}
