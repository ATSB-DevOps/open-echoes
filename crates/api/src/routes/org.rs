//! Departments and workspaces.

use super::items::present;
use crate::api::{Api, doc};
use crate::authz::{self, Role, WorkspaceRow};
use crate::content::Keyring;
use crate::crypto::{DataKey, place};
use crate::ctx::Ctx;
use crate::custody;
use crate::db::{Scope, Tx};
use crate::error::{AppError, Result};
use crate::measures::raise;
use crate::settings::{self, DepartmentSettings};
use crate::state::AppState;
use crate::util::{Body, Id, Q, list, require_text, text};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Departments and workspaces";
    api.get(
        "/departments",
        departments,
        doc(T, "Departments I belong to; all of them for platform staff").ok("{items: [Department], next: string?}"),
    );
    api.post(
        "/departments",
        add_department,
        doc(T, "Add a department with its own encryption key").body::<NewDepartment>().ok("Department"),
    );
    api.patch(
        "/departments/{id}",
        patch_department,
        doc(T, "Change a department's name or rules")
            .body::<PatchDepartment>()
            .ok("Department")
            .note("settings may hold only the fields to change. Open to its administrators and to platform administrators. What a platform administrator changes is entered in the platform's log too, and the department's administrators get the alert settings_changed."),
    );
    api.get(
        "/workspaces",
        workspaces,
        doc(T, "Workspaces I may open").key("items:read").query::<WorkspaceQuery>().ok("{items: [Workspace], next: string?}"),
    );
    api.post(
        "/workspaces",
        add_workspace,
        doc(T, "Add a case or project. Its creator becomes its administrator.").body::<NewWorkspace>().ok("Workspace"),
    );
    api.patch("/workspaces/{id}", patch_workspace, doc(T, "Change a workspace").body::<PatchWorkspace>().ok("Workspace"));
}

type DepartmentRow = (Uuid, String, Value, OffsetDateTime);
async fn department_values(ctx: &Ctx, rows: Vec<DepartmentRow>) -> Result<Vec<Value>> {
    let ids: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
    let states = custody::states(&ctx.state, &ids).await?;
    let mut proposals: HashMap<Uuid, Value> =
        custody::proposals(&mut *ctx.state.db.acquire().await?, &ctx.access, Some(&ids)).await?.into_iter().collect();
    Ok(rows
        .into_iter()
        .map(|(id, name, settings, created)| {
            // The same for what is shown.
            let settings = serde_json::from_value::<DepartmentSettings>(settings.clone())
                .ok()
                .and_then(|s| serde_json::to_value(s).ok())
                .unwrap_or(settings);
            json!({"id": id, "name": name, "settings": settings, "my_role": ctx.access.department_role(id), "created_at": text(created),
                "admin_state": states.get(&id), "proposal": proposals.remove(&id)})
        })
        .collect())
}
async fn department_value(ctx: &Ctx, id: Uuid, name: String, settings: Value, created: OffsetDateTime) -> Result<Json<Value>> {
    department_values(ctx, vec![(id, name, settings, created)]).await?.pop().map(Json).ok_or_else(AppError::not_found)
}
async fn departments(ctx: Ctx) -> Result<Json<Value>> {
    let rows: Vec<DepartmentRow> =
        sqlx::query_as("SELECT id, name, settings, created_at FROM departments WHERE $1 OR id = ANY($2) ORDER BY lower(name)")
            .bind(ctx.access.platform_role().is_some())
            .bind(ctx.access.department_ids())
            .fetch_all(&ctx.state.db)
            .await?;
    Ok(Json(list(department_values(&ctx, rows).await?)))
}

#[derive(Deserialize, JsonSchema)]
struct NewDepartment {
    name: String,
}
async fn add_department(ctx: Ctx, Body(b): Body<NewDepartment>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let name = require_text(&b.name, "The name", 120)?;
    let mut tx = ctx.tx().await?;
    let (id, (settings, created)) = create_department(&mut tx, &ctx.state, &name).await?;
    tx.commit().await?;
    department_value(&ctx, id, name, settings, created).await
}
/// A department with a key of its own. Returns its id, settings and time.
pub async fn create_department(tx: &mut Tx, state: &AppState, name: &str) -> Result<(Uuid, (Value, OffsetDateTime))> {
    let id = Uuid::new_v4();
    let wrapped = state.master.wrap_department(id, &DataKey::random())?;
    let settings = serde_json::to_value(DepartmentSettings::default())?;
    let created: Option<OffsetDateTime> = sqlx::query_scalar(
        "INSERT INTO departments (id, name, wrapped_dek, settings) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING RETURNING created_at",
    )
    .bind(id)
    .bind(name)
    .bind(wrapped)
    .bind(&settings)
    .fetch_optional(&mut **tx)
    .await?;
    let created = created.ok_or_else(name_taken)?;
    tx.audit(None, "department.created", ("department", id), json!({}));
    tx.audit(Some(id), "department.created", ("department", id), json!({"settings": settings}));
    Ok((id, (settings, created)))
}
fn name_taken() -> AppError {
    AppError::conflict("name_taken", "There is already a department with this name.")
}

#[derive(Deserialize, JsonSchema)]
struct PatchDepartment {
    name: Option<String>,
    settings: Option<Map<String, Value>>,
}
async fn patch_department(ctx: Ctx, Id(id): Id, Body(b): Body<PatchDepartment>) -> Result<Json<Value>> {
    if ctx.access.platform_role() != Some(Role::Admin) {
        ctx.access.require_department(id, Role::Admin)?;
    }
    let platform = ctx.access.platform_role() == Some(Role::Admin);
    let mut tx = if platform { ctx.tx_scope(Scope::System).await? } else { ctx.tx().await? };
    let row: Option<(String, Value, OffsetDateTime)> =
        sqlx::query_as("SELECT name, settings, created_at FROM departments WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (mut name, before, created) = row.ok_or_else(AppError::not_found)?;
    let renamed = b.name.as_deref().map(|n| require_text(n, "The name", 120)).transpose()?.filter(|n| *n != name);
    if let Some(n) = &renamed {
        let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM departments WHERE lower(name) = lower($1) AND id <> $2)")
            .bind(n)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        if taken {
            return Err(name_taken());
        }
        name = n.clone();
    }
    // Rows from before a setting existed get its default first.
    let mut after = serde_json::to_value(serde_json::from_value::<DepartmentSettings>(before.clone())?)?;
    let before = after.clone();
    for (field, value) in b.settings.unwrap_or_default() {
        if after.get(&field).is_none() {
            return Err(AppError::invalid(format!("There is no department setting named {}.", field.chars().take(40).collect::<String>())));
        }
        after[field] = value;
    }
    if after["mask_before_ai"] != before["mask_before_ai"] {
        ctx.access.require_department(id, Role::Admin)?;
    }
    let mut checked: DepartmentSettings =
        serde_json::from_value(after).map_err(|_| AppError::invalid("A department setting has the wrong type."))?;
    checked.check()?;
    let after = serde_json::to_value(checked)?;
    sqlx::query("UPDATE departments SET name = $2, settings = $3 WHERE id = $1")
        .bind(id)
        .bind(&name)
        .bind(&after)
        .execute(&mut *tx)
        .await?;
    let changed: Map<String, Value> = before
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| after[k.as_str()] != **v)
        .map(|(k, v)| (k.clone(), json!({"from": v, "to": after[k.as_str()]})))
        .collect();
    if renamed.is_some() || !changed.is_empty() {
        let detail = json!({"renamed": renamed.is_some(), "settings": changed});
        if platform {
            tx.audit(None, "department.changed", ("department", id), detail.clone());
            // An administrator of the department does not need to be told what they did there themselves.
            if ctx.access.department_role(id) != Some(Role::Admin) {
                let names = renamed.iter().map(|_| "name").chain(changed.keys().map(String::as_str));
                raise::raise(&mut tx, &ctx.state, &raise::settings_changed(id, names)).await?;
            }
        }
        tx.audit(Some(id), "department.changed", ("department", id), detail);
    }
    tx.commit().await?;
    department_value(&ctx, id, name, after, created).await
}

async fn workspace_values(tx: &mut Tx, ctx: &Ctx, rows: Vec<(WorkspaceRow, Role)>) -> Result<Vec<Value>> {
    let ids: Vec<Uuid> = rows.iter().map(|(w, _)| w.id).collect();
    let v = authz::visible(tx, &ctx.access).await?;
    // Only what the caller may open is counted, so an item for named people only does not show through.
    let sql = format!("SELECT i.workspace_id, count(*) FROM items i WHERE {} AND i.workspace_id = ANY($4) GROUP BY 1", authz::VISIBLE);
    let counts: Vec<(Uuid, i64)> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(&v.workspaces).bind(&v.admin).bind(v.user_id).bind(&ids).fetch_all(&mut **tx).await?;
    let counts: HashMap<Uuid, i64> = counts.into_iter().collect();
    let mut ring = Keyring::new(&ctx.state);
    let mut out = vec![];
    for (w, role) in rows {
        let key = ring.department(tx, w.department_id).await?;
        let row = w.id.to_string();
        out.push(json!({"id": w.id, "department_id": w.department_id, "name": key.open_str(place("workspaces", "name", &row, None), &w.name_sealed)?,
            "kind": w.kind, "reference": key.open_opt(place("workspaces", "reference", &row, None), w.reference_sealed.as_deref())?, "sealed": w.sealed,
            "closed": w.closed, "item_count": counts.get(&w.id).unwrap_or(&0), "my_role": role, "created_at": text(w.created_at)}));
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
struct WorkspaceQuery {
    department_id: Option<Uuid>,
}
async fn workspaces(ctx: Ctx, Q(q): Q<WorkspaceQuery>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let mut rows = authz::workspaces(&mut tx, &ctx.access).await?;
    rows.retain(|(w, _)| q.department_id.is_none_or(|d| d == w.department_id));
    Ok(Json(list(workspace_values(&mut tx, &ctx, rows).await?)))
}

#[derive(Deserialize, JsonSchema)]
struct NewWorkspace {
    department_id: Uuid,
    name: String,
    /// "project" or "case"
    kind: String,
    reference: Option<String>,
    #[serde(default)]
    sealed: bool,
}
fn optional(value: Option<&str>, what: &str, max: usize) -> Result<Option<String>> {
    value.map(str::trim).filter(|v| !v.is_empty()).map(|v| require_text(v, what, max)).transpose()
}
async fn add_workspace(ctx: Ctx, Body(b): Body<NewWorkspace>) -> Result<Json<Value>> {
    ctx.access.require_department(b.department_id, Role::Operator)?;
    if b.kind != "project" && b.kind != "case" {
        return Err(AppError::invalid("kind must be project or case."));
    }
    let name = require_text(&b.name, "The name", 200)?;
    let reference = optional(b.reference.as_deref(), "The reference", 120)?;
    let mut tx = ctx.tx().await?;
    let key = crate::keys::department(&mut tx, &ctx.state, b.department_id).await?;
    let id = Uuid::new_v4();
    let row = id.to_string();
    let w: WorkspaceRow = sqlx::query_as(
        "INSERT INTO workspaces (id, department_id, name_sealed, kind, reference_sealed, sealed, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7)
         RETURNING id, department_id, name_sealed, kind, reference_sealed, sealed, closed, created_at",
    )
    .bind(id)
    .bind(b.department_id)
    .bind(key.seal_str(place("workspaces", "name", &row, None), &name)?)
    .bind(&b.kind)
    .bind(reference.map(|r| key.seal_str(place("workspaces", "reference", &row, None), &r)).transpose()?)
    .bind(b.sealed)
    .bind(ctx.user_id())
    .fetch_one(&mut *tx)
    .await?;
    let grant = Uuid::new_v4();
    sqlx::query("INSERT INTO grants (id, user_id, scope, department_id, workspace_id, role, created_by) VALUES ($1,$2,'workspace',$3,$4,'admin',$2)")
        .bind(grant)
        .bind(ctx.user_id())
        .bind(b.department_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.audit(Some(b.department_id), "workspace.created", ("workspace", id), json!({"kind": b.kind, "sealed": b.sealed, "grant_id": grant}));
    let v = workspace_values(&mut tx, &ctx, vec![(w, Role::Admin)]).await?.remove(0);
    tx.commit().await?;
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct PatchWorkspace {
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<String>")]
    reference: Option<Option<String>>,
    sealed: Option<bool>,
    closed: Option<bool>,
}
async fn patch_workspace(ctx: Ctx, Id(id): Id, Body(b): Body<PatchWorkspace>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (mut w, role) = authz::workspace(&mut tx, &ctx.access, id, Role::Admin).await?;
    let key = crate::keys::department(&mut tx, &ctx.state, w.department_id).await?;
    let row = id.to_string();
    if b.sealed == Some(true) && !w.sealed {
        let direct: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM grants WHERE workspace_id = $1 AND role = 'admin')")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        if !direct {
            return Err(AppError::conflict(
                "no_direct_admin",
                "Give someone the administrator role in this workspace before sealing it, or nobody could open it.",
            ));
        }
    }
    if let Some(name) = &b.name {
        w.name_sealed = key.seal_str(place("workspaces", "name", &row, None), &require_text(name, "The name", 200)?)?;
    }
    if let Some(reference) = &b.reference {
        let value = optional(reference.as_deref(), "The reference", 120)?;
        w.reference_sealed = value.map(|r| key.seal_str(place("workspaces", "reference", &row, None), &r)).transpose()?;
    }
    w.sealed = b.sealed.unwrap_or(w.sealed);
    w.closed = b.closed.unwrap_or(w.closed);
    sqlx::query("UPDATE workspaces SET name_sealed = $2, reference_sealed = $3, sealed = $4, closed = $5 WHERE id = $1")
        .bind(id)
        .bind(&w.name_sealed)
        .bind(&w.reference_sealed)
        .bind(w.sealed)
        .bind(w.closed)
        .execute(&mut *tx)
        .await?;
    tx.audit(
        Some(w.department_id),
        "workspace.changed",
        ("workspace", id),
        json!({"renamed": b.name.is_some(), "reference_changed": b.reference.is_some(), "sealed": b.sealed, "closed": b.closed}),
    );
    let v = workspace_values(&mut tx, &ctx, vec![(w, role)]).await?.remove(0);
    tx.commit().await?;
    Ok(Json(v))
}

/// Used by the audit of settings pages: the names of departments by id.
pub async fn department_names(conn: &mut sqlx::PgConnection) -> Result<HashMap<Uuid, (String, DepartmentSettings)>> {
    let ids: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, name FROM departments").fetch_all(&mut *conn).await?;
    let mut out = HashMap::new();
    for (id, name) in ids {
        out.insert(id, (name, settings::department(conn, id).await?));
    }
    Ok(out)
}
