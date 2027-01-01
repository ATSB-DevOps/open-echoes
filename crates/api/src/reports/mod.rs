//! Reports: catalogue, runs, schedules, and the files they produce.
//!
//! CSV and JSON are written here at once. PDF and XLSX are drawn by the worker from the same figures.

mod against_log;
mod kinds;
pub mod names;
mod sheet;
pub use sheet::field as csv_field;

use crate::api::{Api, doc};
use crate::authz::{self, Access, Role};
use crate::blob::{self, Owner};
use crate::crypto::place;
use crate::ctx::Ctx;
use crate::db::{Scope, Tx};
use crate::error::{AppError, Result};
use crate::jobs::{self, JobRow, NewJob};
use crate::measures::{Area, area_tx};
use crate::routes::files::{self, Show};
use crate::state::AppState;
use crate::util::{Body, Id, Page, People, Q, TIMEZONE, error_value, list, now, period, text, text_opt};
use axum::Json;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use kinds::{KINDS, Kind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Date, Duration, Month, OffsetDateTime, Time, UtcOffset};
use uuid::Uuid;

const FORMATS: [&str; 4] = ["pdf", "xlsx", "csv", "json"];

pub fn routes(api: &mut Api) {
    const T: &str = "Reports";
    api.get(
        "/reports",
        catalogue,
        doc(T, "Reports I may run, and for what").key("reports:read").ok("{items: [ReportType], next: string?}"),
    );
    api.post(
        "/reports/{kind}/run",
        run,
        doc(T, "Make a report. Without department_id or workspace_id it covers the whole system.")
            .key("reports:read")
            .body::<Run>()
            .ok("Job"),
    );
    api.get(
        "/reports/runs",
        runs,
        doc(T, "Reports that were made").key("reports:read").query::<Paging>().ok("{items: [ReportRun], next: string?}"),
    );
    api.get("/reports/runs/{id}/file", file, doc(T, "Download a report").key("reports:read").file("application/octet-stream")
        .note("The stored file is for who ran the report. Anybody else gets a CSV or JSON file that is built again with their own access, and 409 run_it_yourself for PDF and XLSX. A report that names an item loses its file when the item is disposed of: CSV and JSON are then built again, PDF and XLSX answer 409 report_removed."));
    api.get("/reports/schedules", schedules, doc(T, "Reports made every week or month").ok("{items: [ReportSchedule], next: string?}"));
    api.post("/reports/schedules", add_schedule, doc(T, "Make a report every week or month").body::<NewSchedule>().ok("ReportSchedule")
        .note("Weekly reports cover Monday to Sunday, monthly ones a calendar month. They run with the access their creator has at that time."));
    api.delete("/reports/schedules/{id}", remove_schedule, doc(T, "Stop a schedule"));
}

fn kind(name: &str) -> Result<&'static Kind> {
    KINDS.iter().find(|k| k.name == name).ok_or_else(AppError::not_found)
}
fn scope_word(department: Option<Uuid>, workspace: Option<Uuid>) -> &'static str {
    match (department, workspace) {
        (_, Some(_)) => "workspace",
        (Some(_), None) => "department",
        _ => "platform",
    }
}

async fn catalogue(ctx: Ctx) -> Result<Json<Value>> {
    let platform = ctx.access.platform_role().is_some();
    let member = !ctx.access.department_ids().is_empty();
    let may = |k: &Kind, s: &str| match s {
        "platform" => platform,
        "department" => !ctx.access.departments_with(k.department_role(&ctx.access)).is_empty(),
        _ => member,
    };
    let items = KINDS
        .iter()
        .filter(|k| key_may(&ctx, k))
        .map(|k| (k, k.scopes.iter().filter(|s| may(k, s)).collect::<Vec<_>>()))
        .filter(|(_, scopes)| !scopes.is_empty())
        .map(|(k, scopes)| json!({"kind": k.name, "scopes": scopes, "formats": FORMATS}))
        .collect();
    Ok(Json(list(items)))
}

#[derive(sqlx::FromRow, Clone)]
struct RunRow {
    id: Uuid,
    department_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
    kind: String,
    format: String,
    period_from: OffsetDateTime,
    period_to: OffsetDateTime,
    job_id: Option<Uuid>,
    blob_id: Option<Uuid>,
    schedule_id: Option<Uuid>,
    run_by: Option<Uuid>,
    created_at: OffsetDateTime,
}
struct Wanted<'a> {
    kind: &'a Kind,
    format: &'a str,
    department: Option<Uuid>,
    workspace: Option<Uuid>,
    period: (OffsetDateTime, OffsetDateTime),
    by: Uuid,
    schedule: Option<Uuid>,
}

fn check(kind: &Kind, format: &str, department: Option<Uuid>, workspace: Option<Uuid>) -> Result<()> {
    if !FORMATS.contains(&format) {
        return Err(AppError::invalid("format must be pdf, xlsx, csv or json."));
    }
    if !kind.scopes.contains(&scope_word(department, workspace)) {
        return Err(AppError::invalid("This report cannot be made for that."));
    }
    Ok(())
}

/// What a key may ask for: the audit log only with the scope for it, and never who has access.
fn key_may(ctx: &Ctx, kind: &Kind) -> bool {
    match kind.name {
        "access_review" => ctx.key_id.is_none(),
        _ if kind.of_log() => ctx.key_has("audit:read"),
        _ => true,
    }
}
fn require_key(ctx: &Ctx, kind: &Kind) -> Result<()> {
    if key_may(ctx, kind) {
        return Ok(());
    }
    Err(match kind.name {
        "access_review" => AppError::denied("key_scope", "A review of access is made by a person, not with an API key."),
        _ => AppError::denied("key_scope", "This report also needs the scope audit:read."),
    })
}

/// Who has access to what is for people who may read the list of grants, and who did what for those who may read the log.
async fn require_kind(
    conn: &mut PgConnection,
    access: &Access,
    kind: &Kind,
    department: Option<Uuid>,
    workspace: Option<Uuid>,
) -> Result<()> {
    match (department, workspace) {
        _ if kind.of_log() => access.require_log(department),
        _ if kind.name != "access_review" => Ok(()),
        _ if access.service => Err(AppError::forbidden("A review of access is made by a person.")),
        (_, Some(w)) => authz::workspace(conn, access, w, Role::Admin).await.map(|_| ()),
        (Some(d), None) => access.require_scope(Some(d), kind.department_role(access)),
        _ => Ok(()),
    }
}

/// Creates the run and its job, and writes the file at once when no drawing is needed.
async fn start(tx: &mut Tx, state: &AppState, access: &Access, w: Wanted<'_>) -> Result<JobRow> {
    check(w.kind, w.format, w.department, w.workspace)?;
    let area = Area::new(tx, access, w.department, w.workspace, w.period).await?;
    require_kind(tx, access, w.kind, w.department, w.workspace).await?;
    let id = Uuid::new_v4();
    let new = NewJob {
        asked: w.schedule.is_none(),
        department: area.department,
        item: None,
        target: Some(id),
        kind: "report",
        params: json!({"kind": w.kind.name, "format": w.format}),
        requested_by: Some(w.by),
    };
    let job = jobs::enqueue(tx, new).await?;
    let row: RunRow = sqlx::query_as(
        "INSERT INTO report_runs (id, department_id, workspace_id, kind, format, period_from, period_to, job_id, schedule_id, run_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING *",
    )
    .bind(id)
    .bind(area.department)
    .bind(w.workspace)
    .bind(w.kind.name)
    .bind(w.format)
    .bind(w.period.0)
    .bind(w.period.1)
    .bind(job)
    .bind(w.schedule)
    .bind(w.by)
    .fetch_one(&mut **tx)
    .await?;
    tx.audit(area.department, "report.run", ("report", id), json!({"kind": w.kind.name, "format": w.format, "workspace_id": w.workspace, "from": text(w.period.0), "to": text(w.period.1), "schedule_id": w.schedule}));
    if matches!(w.format, "csv" | "json") {
        let (data, mime, named) = written(tx, state, access, &row).await?;
        names_items(tx, id, &named).await?;
        let mut writer = state.blobs.writer().await?;
        writer.write(data.as_bytes()).await?;
        let blob = writer.finish().await?;
        blob::insert(tx, state, Owner { department: area.department, item: None, job: Some(job) }, &blob, "report", &file_name(&row), mime)
            .await?;
        let job = jobs::row(tx, job).await?;
        finished(tx, &job, blob.id).await?;
        jobs::finish(tx, &job, Some(blob.id), &[blob.id]).await?;
    }
    jobs::row(tx, job).await
}
/// A CSV or JSON report as the holder of this access may see it.
async fn written(tx: &mut Tx, state: &AppState, access: &Access, run: &RunRow) -> Result<(String, &'static str, Vec<Uuid>)> {
    let (report, named) = build(tx, state, access, run).await?;
    let (data, mime) = match run.format.as_str() {
        "csv" => (sheet::csv(&report), "text/csv"),
        _ => (serde_json::to_string_pretty(&report)?, "application/json"),
    };
    Ok((data, mime, named))
}
/// Whose titles the stored file will hold, so that it goes with them.
async fn names_items(conn: &mut PgConnection, run: Uuid, items: &[Uuid]) -> Result<()> {
    sqlx::query("UPDATE report_runs SET named_items = $2 WHERE id = $1").bind(run).bind(items).execute(conn).await?;
    Ok(())
}
/// An item was disposed of. Reports that hold its title go as well; they can be made again without it.
pub async fn forget(tx: &mut Tx, item: Uuid) -> Result<usize> {
    let files: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE report_runs r SET blob_id = NULL FROM report_runs o WHERE o.id = r.id AND r.blob_id IS NOT NULL AND $1 = ANY(r.named_items) RETURNING o.blob_id",
    )
    .bind(item)
    .fetch_all(&mut **tx)
    .await?;
    for file in &files {
        blob::destroy(tx, *file).await?;
    }
    Ok(files.len())
}
/// The first and the last day that a report covers.
fn days(run: &RunRow) -> (Date, Date) {
    let day = |t: OffsetDateTime| t.to_offset(LOCAL).date();
    (day(run.period_from), day(run.period_to - Duration::seconds(1)))
}
fn file_name(run: &RunRow) -> String {
    let (first, last) = days(run);
    format!("{}_{first}_{last}.{}", run.kind, run.format)
}

#[derive(Deserialize, JsonSchema)]
struct Run {
    department_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
    from: Option<String>,
    to: Option<String>,
    /// pdf, xlsx, csv or json
    format: String,
}
async fn run(ctx: Ctx, Path(name): Path<String>, Body(b): Body<Run>) -> Result<Json<Value>> {
    let kind = kind(&name)?;
    require_key(&ctx, kind)?;
    let period = period(b.from.as_deref(), b.to.as_deref())?;
    ctx.state.limits.take(&format!("report:{}", ctx.user_id()), 20.0, 20.0)?;
    let mut tx = area_tx(&ctx, b.department_id.is_none() && b.workspace_id.is_none()).await?;
    let wanted = Wanted {
        kind,
        format: &b.format,
        department: b.department_id,
        workspace: b.workspace_id,
        period,
        by: ctx.user_id(),
        schedule: None,
    };
    let job = start(&mut tx, &ctx.state, &ctx.access, wanted).await?;
    let v = jobs::value(&mut tx, &ctx.state, &job).await?;
    tx.commit().await?;
    Ok(Json(v))
}

async fn scope_name(
    conn: &mut PgConnection,
    state: &AppState,
    department: Option<Uuid>,
    workspace: Option<Uuid>,
    ms: bool,
) -> Result<String> {
    let Some(d) = department else {
        return Ok(if ms { "Seluruh sistem" } else { "Whole system" }.into());
    };
    let name: String = sqlx::query_scalar("SELECT name FROM departments WHERE id = $1").bind(d).fetch_one(&mut *conn).await?;
    let Some(w) = workspace else { return Ok(name) };
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT name_sealed FROM workspaces WHERE id = $1").bind(w).fetch_one(&mut *conn).await?;
    let key = crate::keys::department(conn, state, d).await?;
    Ok(format!("{name}, {}", key.open_str(place("workspaces", "name", &w.to_string(), None), &sealed)?))
}

/// The figures of a run, as the holder of this access may see them.
async fn build(tx: &mut Tx, state: &AppState, access: &Access, run: &RunRow) -> Result<(Value, Vec<Uuid>)> {
    let area = Area::new(tx, access, run.department_id, run.workspace_id, (run.period_from, run.period_to)).await?;
    let labels = jobs::contexts::labels(tx, run.run_by, run.department_id).await?;
    let words = sheet::Words { ms: labels["locale"] == "ms" };
    let kind = kind(&run.kind)?;
    require_kind(tx, access, kind, run.department_id, run.workspace_id).await?;
    let coded = run.format == "json";
    let (mut report, named) = kinds::figures(tx, state, &area, kind, (words, coded), !access.service).await?;
    report["kind"] = kind.name.into();
    report["title"] = words.t(kind.title.0, kind.title.1).into();
    let (first, last) = days(run);
    report["period"] =
        json!({"from": first.to_string(), "to": last.to_string(), "starts_at": text(run.period_from), "ends_before": text(run.period_to)});
    report["scope"] = scope_name(tx, state, run.department_id, run.workspace_id, words.ms).await?.into();
    report["run_by"] = labels["generated_by"].clone();
    report["run_at"] = text(run.created_at).into();
    report["organisation"] = labels["organisation"].clone();
    report["locale"] = labels["locale"].clone();
    report["timezone"] = TIMEZONE.into();
    Ok((report, named))
}

/// What the worker needs to draw a report.
pub async fn context(tx: &mut Tx, state: &AppState, job: &JobRow) -> Result<Value> {
    let run: RunRow = sqlx::query_as("SELECT * FROM report_runs WHERE id = $1")
        .bind(job.target_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(AppError::not_found)?;
    let service: Option<bool> = sqlx::query_scalar("SELECT kind = 'service' FROM users WHERE id = $1 AND NOT disabled")
        .bind(run.run_by)
        .fetch_optional(&mut **tx)
        .await?;
    let access = Access::load(tx, run.run_by.unwrap_or_default(), service.ok_or_else(AppError::not_found)?).await?;
    let (report, named) = build(tx, state, &access, &run).await?;
    names_items(tx, run.id, &named).await?;
    Ok(json!({"format": run.format, "report": report}))
}

/// Records the file of a run.
pub async fn finished(tx: &mut Tx, job: &JobRow, file: Uuid) -> Result<()> {
    let (sha256, size): (String, i64) =
        sqlx::query_as("SELECT sha256, size FROM blobs WHERE id = $1").bind(file).fetch_one(&mut **tx).await?;
    let id: Uuid = sqlx::query_scalar("UPDATE report_runs SET blob_id = $2 WHERE id = $1 RETURNING id")
        .bind(job.target_id)
        .bind(file)
        .fetch_one(&mut **tx)
        .await?;
    tx.audit(job.department_id, "report.created", ("report", id), json!({"sha256": sha256, "size": size}));
    // While it was drawn, an item in it may have been disposed of.
    let gone: Option<Uuid> = sqlx::query_scalar(
        "SELECT i.id FROM report_runs r JOIN items i ON i.id = ANY(r.named_items) WHERE r.id = $1 AND i.status = 'disposed' LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(item) = gone {
        forget(tx, item).await?;
    }
    Ok(())
}

/// Condition on `report_runs r` or `report_schedules r`: made by me about something still open to me, or about something I administer.
const MAY: &str =
    "((r.{BY} = $1 AND (r.workspace_id = ANY($2) OR (r.workspace_id IS NULL AND (r.department_id IS NULL OR r.department_id = ANY($10))))) OR (r.workspace_id IS NULL AND r.department_id = ANY($3))
    OR r.workspace_id = ANY($4) OR (r.department_id IS NULL AND $5))";
struct May {
    user: Uuid,
    workspaces: Vec<Uuid>,
    departments: Vec<Uuid>,
    member: Vec<Uuid>,
    admin: Vec<Uuid>,
    platform: bool,
}
async fn may(conn: &mut PgConnection, ctx: &Ctx) -> Result<May> {
    let v = authz::visible(conn, &ctx.access).await?;
    let (departments, member) = (ctx.access.departments_with(Role::Admin), ctx.access.departments_with(Role::Viewer));
    Ok(May {
        user: ctx.user_id(),
        workspaces: v.workspaces,
        departments,
        member,
        admin: v.admin,
        platform: ctx.access.platform_role().is_some(),
    })
}
async fn run_rows(conn: &mut PgConnection, ctx: &Ctx, only: Option<Uuid>, page: &Page) -> Result<Vec<RunRow>> {
    let m = may(conn, ctx).await?;
    let sql = format!(
        "SELECT r.* FROM report_runs r WHERE {} AND ($6::uuid IS NULL OR r.id = $6) AND (r.created_at, r.id) < ($7, $8) ORDER BY r.created_at DESC, r.id DESC LIMIT $9",
        MAY.replace("{BY}", "run_by")
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(m.user)
        .bind(m.workspaces)
        .bind(m.departments)
        .bind(m.admin)
        .bind(m.platform)
        .bind(only)
        .bind(page.before)
        .bind(page.before_id)
        .bind(page.limit)
        .bind(m.member)
        .fetch_all(conn)
        .await?)
}
async fn one_run(conn: &mut PgConnection, ctx: &Ctx, id: Uuid) -> Result<RunRow> {
    run_rows(conn, ctx, Some(id), &Page::new(None, Some(1))?).await?.pop().ok_or_else(AppError::not_found)
}
/// The reports whose stored file has this hash, of those that this person may have.
pub async fn with_file(conn: &mut PgConnection, ctx: &Ctx, sha256: &str) -> Result<Vec<(OffsetDateTime, Value)>> {
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT r.id FROM report_runs r JOIN blobs b ON b.id = r.blob_id WHERE b.sha256 = $1 AND b.deleted_at IS NULL")
            .bind(sha256)
            .fetch_all(&mut *conn)
            .await?;
    let ms = jobs::contexts::labels(&mut *conn, Some(ctx.user_id()), None).await?["locale"] == "ms";
    let mut out = vec![];
    for id in ids {
        let run = match one_run(&mut *conn, ctx, id).await {
            Err(e) if e.code == "not_found" => continue,
            other => other?,
        };
        let kind = kind(&run.kind)?;
        match require_kind(&mut *conn, &ctx.access, kind, run.department_id, run.workspace_id).await {
            Err(e) if e.status.is_client_error() => continue,
            other => other?,
        }
        let title = if ms { kind.title.1 } else { kind.title.0 };
        let v = json!({"type": "report", "item_id": null, "report_id": run.id, "title": title, "name": file_name(&run), "at": text(run.created_at)});
        out.push((run.created_at, v));
    }
    Ok(out)
}
/// Lets a report's job be seen by those who may see the report, and be stopped by who ran it or an administrator.
pub async fn require_run(conn: &mut PgConnection, ctx: &Ctx, id: Option<Uuid>, need: Role) -> Result<()> {
    let run = one_run(conn, ctx, id.ok_or_else(AppError::not_found)?).await?;
    if need == Role::Viewer || run.run_by == Some(ctx.user_id()) {
        return Ok(());
    }
    ctx.access.require_scope(run.department_id, Role::Admin)
}

#[derive(Deserialize, JsonSchema)]
struct Paging {
    cursor: Option<String>,
    limit: Option<i64>,
}
async fn runs(ctx: Ctx, Q(q): Q<Paging>) -> Result<Json<Value>> {
    let page = Page::new(q.cursor.as_deref(), q.limit)?;
    let mut tx = ctx.tx().await?;
    let rows = run_rows(&mut tx, &ctx, None, &page).await?;
    let people = People::load(&mut tx, rows.iter().map(|r| r.run_by)).await?;
    let next = page.next(&rows.iter().map(|r| (r.created_at, r.id)).collect::<Vec<_>>());
    let mut items = vec![];
    for r in rows {
        let job: Option<(String, Option<String>, Option<String>)> =
            sqlx::query_as("SELECT status, error_code, error_message FROM jobs WHERE id = $1")
                .bind(r.job_id)
                .fetch_optional(&mut *tx)
                .await?;
        let (status, code, message) = job.unwrap_or_else(|| ("done".into(), None, None));
        // The stored file is only for who ran the report; anybody else gets another one.
        let stored = r.blob_id.filter(|_| r.run_by == Some(ctx.user_id()));
        let file: Option<(i64, String)> =
            sqlx::query_as("SELECT size, sha256 FROM blobs WHERE id = $1").bind(stored).fetch_optional(&mut *tx).await?;
        items.push(json!({"id": r.id, "kind": r.kind, "format": r.format, "scope_name": scope_name(&mut tx, &ctx.state, r.department_id, r.workspace_id, false).await?,
            "from": text(r.period_from), "to": text(r.period_to), "status": status, "error": error_value(&code, &message), "run_by": people.get(r.run_by),
            "schedule_id": r.schedule_id, "job_id": r.job_id, "created_at": text(r.created_at), "size": file.as_ref().map(|f| f.0), "sha256": file.map(|f| f.1)}));
    }
    Ok(Json(json!({"items": items, "next": next})))
}

async fn file(ctx: Ctx, Id(id): Id, headers: HeaderMap) -> Result<Response> {
    let mut tx = ctx.tx().await?;
    let run = one_run(&mut tx, &ctx, id).await?;
    let kind = kind(&run.kind)?;
    require_key(&ctx, kind)?;
    // Also for who made it: that person may have lost the role since.
    require_kind(&mut tx, &ctx.access, kind, run.department_id, run.workspace_id).await?;
    if run.run_by != Some(ctx.user_id()) {
        return rebuilt(tx, &ctx, &run).await;
    }
    let Some(stored) = run.blob_id else {
        let removed: bool = sqlx::query_scalar(
            "SELECT named_items <> '{}' AND status = 'done' FROM report_runs r JOIN jobs j ON j.id = r.job_id WHERE r.id = $1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or(false);
        return match (removed, run.format.as_str()) {
            (true, "csv" | "json") => rebuilt(tx, &ctx, &run).await,
            (true, _) => Err(AppError::conflict(
                "report_removed",
                "This report named an item that has been disposed of since, so its file was removed. Run the report again.",
            )),
            _ => Err(AppError::not_found()),
        };
    };
    let mut handle = blob::load(&mut tx, &ctx.state, stored).await?;
    handle.name = file_name(&run);
    tx.audit(run.department_id, "report.download", ("report", id), json!({"sha256": handle.sha256}));
    tx.commit().await?;
    files::send(&ctx.state, &headers, &handle, Show::Download)
}

/// A report holds what its maker may open. Somebody else gets the figures of the same period with their own access.
async fn rebuilt(mut tx: Tx, ctx: &Ctx, run: &RunRow) -> Result<Response> {
    if !matches!(run.format.as_str(), "csv" | "json") {
        return Err(AppError::conflict(
            "run_it_yourself",
            "This file was made with the access of the person who ran it. Run the report yourself to get it with yours.",
        ));
    }
    let department = run.department_id;
    drop(tx);
    tx = area_tx(ctx, department.is_none()).await?;
    let mine = RunRow { run_by: Some(ctx.user_id()), created_at: now(), ..run.clone() };
    let (data, mime, _) = written(&mut tx, &ctx.state, &ctx.access, &mine).await?;
    let detail = json!({"sha256": crate::crypto::sha256_hex(data.as_bytes()), "built_again": true});
    tx.audit(department, "report.download", ("report", run.id), detail);
    tx.commit().await?;
    let name = format!("attachment; filename=\"{}\"", file_name(run));
    Ok(([(header::CONTENT_TYPE, mime.to_owned()), (header::CONTENT_DISPOSITION, name)], data).into_response())
}

const LOCAL: UtcOffset = match UtcOffset::from_hms(8, 0, 0) {
    Ok(o) => o,
    Err(_) => UtcOffset::UTC,
};
/// The first day after `day` on which a report of this cadence is due: Mondays, or the first of a month.
fn next_day(cadence: &str, day: Date) -> Date {
    if cadence == "weekly" {
        return day.next_occurrence(time::Weekday::Monday);
    }
    let (year, month) = if day.month() == Month::December { (day.year() + 1, Month::January) } else { (day.year(), day.month().next()) };
    Date::from_calendar_date(year, month, 1).unwrap_or(day)
}
/// The whole week or month before `day`.
fn period_before(cadence: &str, day: Date) -> (OffsetDateTime, OffsetDateTime) {
    let start = if cadence == "weekly" { day - Duration::days(7) } else { (day - Duration::days(1)).replace_day(1).unwrap_or(day) };
    (start.midnight().assume_offset(LOCAL), day.midnight().assume_offset(LOCAL))
}
fn at_six(day: Date) -> OffsetDateTime {
    day.with_time(Time::MIDNIGHT + Duration::hours(6)).assume_offset(LOCAL)
}

#[derive(sqlx::FromRow)]
struct ScheduleRow {
    id: Uuid,
    department_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
    kind: String,
    cadence: String,
    format: String,
    next_run_at: OffsetDateTime,
    created_by: Uuid,
    last_run_at: Option<OffsetDateTime>,
    last_error: Option<String>,
}
async fn schedule_value(conn: &mut PgConnection, state: &AppState, s: &ScheduleRow) -> Result<Value> {
    let mut params = json!({});
    match (s.department_id, s.workspace_id) {
        (_, Some(w)) => params["workspace_id"] = json!(w),
        (Some(d), None) => params["department_id"] = json!(d),
        _ => {}
    }
    let people = People::load(&mut *conn, [Some(s.created_by)]).await?;
    // A PDF or XLSX file is drawn later, so its failure is on the job of the last run.
    let drawing: Option<Option<String>> = sqlx::query_scalar(
        "SELECT CASE WHEN j.status = 'failed' THEN j.error_message END FROM report_runs r JOIN jobs j ON j.id = r.job_id WHERE r.schedule_id = $1 ORDER BY r.created_at DESC, r.id DESC LIMIT 1",
    )
    .bind(s.id)
    .fetch_optional(&mut *conn)
    .await?;
    let last_error = s.last_error.clone().or(drawing.flatten());
    Ok(
        json!({"last_run_at": text_opt(s.last_run_at), "last_error": last_error, "id": s.id, "kind": s.kind, "params": params, "scope_name": scope_name(conn, state, s.department_id, s.workspace_id, false).await?, "cadence": s.cadence,
        "format": s.format, "next_run_at": text(s.next_run_at), "created_by": people.get(Some(s.created_by))}),
    )
}
async fn schedule_rows(conn: &mut PgConnection, ctx: &Ctx, only: Option<Uuid>) -> Result<Vec<ScheduleRow>> {
    let m = may(conn, ctx).await?;
    let sql = format!(
        "SELECT r.* FROM report_schedules r WHERE {} AND ($6::uuid IS NULL OR r.id = $6) ORDER BY r.created_at DESC",
        MAY.replace("{BY}", "created_by").replace("$10", "$7")
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(m.user)
        .bind(m.workspaces)
        .bind(m.departments)
        .bind(m.admin)
        .bind(m.platform)
        .bind(only)
        .bind(m.member)
        .fetch_all(conn)
        .await?)
}
async fn schedules(ctx: Ctx) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let mut items = vec![];
    for s in schedule_rows(&mut tx, &ctx, None).await? {
        items.push(schedule_value(&mut tx, &ctx.state, &s).await?);
    }
    Ok(Json(list(items)))
}

#[derive(Deserialize, Serialize, JsonSchema, Default)]
struct Params {
    department_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
}
#[derive(Deserialize, JsonSchema)]
struct NewSchedule {
    kind: String,
    #[serde(default)]
    params: Params,
    /// weekly or monthly
    cadence: String,
    format: String,
}
async fn add_schedule(ctx: Ctx, Body(b): Body<NewSchedule>) -> Result<Json<Value>> {
    let kind = kind(&b.kind).map_err(|_| AppError::invalid("Unknown kind of report."))?;
    if b.cadence != "weekly" && b.cadence != "monthly" {
        return Err(AppError::invalid("cadence must be weekly or monthly."));
    }
    check(kind, &b.format, b.params.department_id, b.params.workspace_id)?;
    let mut tx = area_tx(&ctx, b.params.department_id.is_none() && b.params.workspace_id.is_none()).await?;
    let area = Area::new(&mut tx, &ctx.access, b.params.department_id, b.params.workspace_id, period(None, None)?).await?;
    require_kind(&mut tx, &ctx.access, kind, b.params.department_id, b.params.workspace_id).await?;
    let next = at_six(next_day(&b.cadence, now().to_offset(LOCAL).date()));
    let row: ScheduleRow = sqlx::query_as(
        "INSERT INTO report_schedules (id, department_id, workspace_id, kind, cadence, format, next_run_at, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING *",
    )
    .bind(Uuid::new_v4())
    .bind(area.department)
    .bind(b.params.workspace_id)
    .bind(kind.name)
    .bind(&b.cadence)
    .bind(&b.format)
    .bind(next)
    .bind(ctx.user_id())
    .fetch_one(&mut *tx)
    .await?;
    tx.audit(
        area.department,
        "report_schedule.added",
        ("report_schedule", row.id),
        json!({"kind": kind.name, "cadence": b.cadence, "format": b.format, "workspace_id": b.params.workspace_id}),
    );
    let v = schedule_value(&mut tx, &ctx.state, &row).await?;
    tx.commit().await?;
    Ok(Json(v))
}
async fn remove_schedule(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    let row = schedule_rows(&mut tx, &ctx, Some(id)).await?.pop().ok_or_else(AppError::not_found)?;
    if row.created_by != ctx.user_id() {
        ctx.access.require_scope(row.department_id, Role::Admin)?;
    }
    sqlx::query("DELETE FROM report_schedules WHERE id = $1").bind(id).execute(&mut *tx).await?;
    tx.audit(row.department_id, "report_schedule.removed", ("report_schedule", id), json!({"kind": row.kind}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A schedule that was not looked after for longer than this many periods skips the oldest of them.
const CATCH_UP: usize = 12;

/// Every day on which this schedule was due and nothing was made, oldest first.
fn missed(cadence: &str, first: Date, today: Date) -> Vec<Date> {
    let mut days = vec![first];
    while let Some(next) = days.last().map(|d| next_day(cadence, *d)).filter(|d| *d <= today) {
        days.push(next);
    }
    days
}

/// Makes the reports whose time has come: one period at a time, oldest first, also those that were missed. A report that
/// cannot be made is tried again every hour, so its period is not lost.
pub async fn run_due(state: &AppState) -> Result<()> {
    loop {
        let mut tx = Tx::begin(state, Scope::System, "system").await?;
        let row: Option<ScheduleRow> = sqlx::query_as(
            "SELECT * FROM report_schedules WHERE next_run_at <= now() AND (retry_at IS NULL OR retry_at <= now()) ORDER BY next_run_at LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(s) = row else { return Ok(()) };
        // Before six in the morning the reports of today are not due yet.
        let latest = (now() - Duration::hours(6)).to_offset(LOCAL).date();
        let days = missed(&s.cadence, s.next_run_at.to_offset(LOCAL).date(), latest);
        let skipped = days.len().saturating_sub(CATCH_UP);
        let due = days[skipped];
        if skipped > 0 {
            let from = text(period_before(&s.cadence, days[0]).0);
            let detail = json!({"periods": skipped, "from": from, "to": text(period_before(&s.cadence, due).0)});
            tx.audit(s.department_id, "report_schedule.skipped", ("report_schedule", s.id), detail);
            let message = format!("{skipped} periods of a scheduled report were too long ago and were not made.");
            state.system_event("warn", "reports", "schedule_skipped", json!({"schedule_id": s.id}), message);
        }
        match run_schedule(&mut tx, state, &s, due).await {
            Ok(()) => {
                sqlx::query(
                    "UPDATE report_schedules SET next_run_at = $2, last_run_at = now(), last_error = NULL, retry_at = NULL WHERE id = $1",
                )
                .bind(s.id)
                .bind(at_six(next_day(&s.cadence, due)))
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
            }
            Err(e) => {
                drop(tx);
                schedule_failed(state, &s, due, e).await?;
            }
        }
    }
}
async fn schedule_failed(state: &AppState, s: &ScheduleRow, due: Date, e: AppError) -> Result<()> {
    tracing::warn!(schedule = %s.id, code = e.code, cause = ?e.source, "scheduled report failed");
    let mut tx = Tx::begin(state, Scope::System, "system").await?;
    sqlx::query("UPDATE report_schedules SET last_error = $2, retry_at = now() + interval '1 hour' WHERE id = $1")
        .bind(s.id)
        .bind(&e.message)
        .execute(&mut *tx)
        .await?;
    // Said once, not every hour.
    if s.last_error.as_ref() != Some(&e.message) {
        let detail = json!({"kind": s.kind, "code": e.code, "from": text(period_before(&s.cadence, due).0)});
        tx.audit(s.department_id, "report_schedule.failed", ("report_schedule", s.id), detail);
        let message = format!("A scheduled report could not be made ({}). It is tried again every hour.", e.code);
        state.system_event("warn", "reports", "schedule_failed", json!({"schedule_id": s.id}), message);
    }
    tx.commit().await
}
async fn run_schedule(tx: &mut Tx, state: &AppState, s: &ScheduleRow, due: Date) -> Result<()> {
    let active: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1 AND NOT disabled)")
        .bind(s.created_by)
        .fetch_one(&mut **tx)
        .await?;
    if !active {
        return Err(AppError::conflict("creator_blocked", "The person who made this schedule is blocked."));
    }
    let access = Access::load(tx, s.created_by, false).await?;
    // A workspace implies its department, which Area works out again.
    let department = if s.workspace_id.is_some() { None } else { s.department_id };
    let wanted = Wanted {
        kind: kind(&s.kind)?,
        format: &s.format,
        department,
        workspace: s.workspace_id,
        period: period_before(&s.cadence, due),
        by: s.created_by,
        schedule: Some(s.id),
    };
    start(tx, state, &access, wanted).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, datetime};

    #[test]
    fn every_missed_day_is_found() {
        let days = missed("monthly", date!(2026 - 10 - 01), date!(2026 - 12 - 25));
        assert_eq!(days, [date!(2026 - 10 - 01), date!(2026 - 11 - 01), date!(2026 - 12 - 01)]);
        assert_eq!(missed("weekly", date!(2026 - 12 - 21), date!(2026 - 12 - 21)), [date!(2026 - 12 - 21)]);
        assert_eq!(missed("weekly", date!(2026 - 12 - 21), date!(2026 - 12 - 20)), [date!(2026 - 12 - 21)]);
    }

    #[test]
    fn schedules_cover_whole_weeks_and_months() {
        assert_eq!(next_day("weekly", date!(2026 - 12 - 25)), date!(2026 - 12 - 28));
        assert_eq!(next_day("weekly", date!(2026 - 12 - 28)), date!(2027 - 01 - 04));
        assert_eq!(next_day("monthly", date!(2026 - 12 - 01)), date!(2027 - 01 - 01));
        assert_eq!(period_before("monthly", date!(2026 - 03 - 01)), (datetime!(2026-02-01 0:00 +8), datetime!(2026-03-01 0:00 +8)));
        assert_eq!(period_before("weekly", date!(2026 - 12 - 28)).0, datetime!(2026-12-21 0:00 +8));
    }
}
