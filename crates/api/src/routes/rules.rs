//! Rules that turn the groups of single sign-on into access.

use crate::api::{Api, doc};
use crate::authz::{Role, Scope};
use crate::ctx::Ctx;
use crate::custody;
use crate::db::{Scope as Rows, Tx};
use crate::error::{AppError, Result};
use crate::util::{Body, Id, list, require_text};
use axum::Json;
use axum::http::StatusCode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::FromRow;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "People and access";
    api.get(
        "/oidc-rules",
        rules,
        doc(T, "Group rules of single sign-on")
            .ok("{items: [OidcRule], next: string?}")
            .note("Administrators of a department see the rules that lead to it."),
    );
    api.post(
        "/oidc-rules",
        add,
        doc(T, "Add a group rule")
            .body::<NewRule>()
            .ok("OidcRule")
            .note("A rule that leads to a department works once an administrator of that department has made or approved it."),
    );
    api.post("/oidc-rules/{id}/approve", approve, doc(T, "Approve a group rule that leads to my department").ok("OidcRule"));
    api.delete("/oidc-rules/{id}", remove, doc(T, "Remove a group rule and the access that came from it"));
}

#[derive(FromRow)]
struct Rule {
    id: Uuid,
    group_name: String,
    scope: String,
    department_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
    role: String,
    state: String,
}
impl Rule {
    fn scope_id(&self) -> Option<Uuid> {
        self.workspace_id.or(self.department_id)
    }
    fn value(&self) -> Value {
        json!({"id": self.id, "group": self.group_name, "scope": self.scope, "scope_id": self.scope_id(), "role": self.role, "state": self.state})
    }
    fn audit(&self, tx: &mut Tx, action: &'static str) {
        let detail =
            json!({"group": self.group_name, "scope": self.scope, "scope_id": self.scope_id(), "role": self.role, "state": self.state});
        tx.audit(None, action, ("oidc_rule", self.id), detail.clone());
        if self.department_id.is_some() {
            tx.audit(self.department_id, action, ("oidc_rule", self.id), detail);
        }
    }
}
const COLUMNS: &str = "id, group_name, scope, department_id, workspace_id, role, state";

fn leads(ctx: &Ctx, department: Option<Uuid>) -> bool {
    department.is_some_and(|d| ctx.access.department_role(d) == Some(Role::Admin))
}

async fn rules(ctx: Ctx) -> Result<Json<Value>> {
    let own = ctx.access.departments_with(Role::Admin);
    let all = ctx.access.platform_role().is_some();
    if !all && own.is_empty() {
        return Err(AppError::forbidden("Only administrators can see this."));
    }
    let mut tx = ctx.tx().await?;
    if all {
        tx.manage_access().await?;
    }
    let rows: Vec<Rule> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM oidc_group_rules WHERE $1 OR department_id = ANY($2) ORDER BY group_name, scope"
    )))
    .bind(all)
    .bind(own)
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(list(rows.iter().map(Rule::value).collect())))
}

#[derive(Deserialize, JsonSchema)]
struct NewRule {
    group: String,
    scope: Scope,
    scope_id: Option<Uuid>,
    role: Role,
}
async fn add(ctx: Ctx, Body(b): Body<NewRule>) -> Result<Json<Value>> {
    let group = require_text(&b.group, "The group", 200)?;
    // Platform administrators see no workspaces, but may prepare a rule for one.
    let mut tx = ctx.tx_scope(Rows::System).await?;
    let department: Option<Uuid> = match b.scope {
        Scope::Platform => None,
        Scope::Department => {
            sqlx::query_scalar("SELECT id FROM departments WHERE id = $1").bind(b.scope_id).fetch_optional(&mut *tx).await?
        }
        Scope::Workspace => {
            sqlx::query_scalar("SELECT department_id FROM workspaces WHERE id = $1").bind(b.scope_id).fetch_optional(&mut *tx).await?
        }
    };
    let own = leads(&ctx, department);
    if !own && ctx.access.platform_role() != Some(Role::Admin) {
        return Err(match department {
            Some(d) if ctx.access.is_department_member(d) => AppError::forbidden("Only administrators can make group rules."),
            Some(_) => AppError::not_found(),
            None => AppError::forbidden("Only administrators can make group rules."),
        });
    }
    if b.scope != Scope::Platform && department.is_none() {
        return Err(AppError::not_found());
    }
    let active = own || b.scope == Scope::Platform;
    let rule: Rule = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO oidc_group_rules (id, group_name, scope, department_id, workspace_id, role, state, created_by, approved_by, approved_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8, CASE WHEN $9 THEN $8 END, CASE WHEN $9 THEN now() END) RETURNING {COLUMNS}"
    )))
    .bind(Uuid::new_v4())
    .bind(&group)
    .bind(b.scope.as_str())
    .bind(department)
    .bind(b.scope_id.filter(|_| b.scope == Scope::Workspace))
    .bind(b.role.as_str())
    .bind(if active { "active" } else { "pending" })
    .bind(ctx.user_id())
    .bind(active)
    .fetch_one(&mut *tx)
    .await?;
    rule.audit(&mut tx, "oidc_rule.added");
    tx.commit().await?;
    Ok(Json(rule.value()))
}

async fn find(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<Rule> {
    if ctx.access.platform_role().is_some() {
        tx.manage_access().await?;
    }
    let row: Option<Rule> = sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLUMNS} FROM oidc_group_rules WHERE id = $1 FOR UPDATE")))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    row.ok_or_else(AppError::not_found)
}

async fn approve(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let mut rule = find(&mut tx, &ctx, id).await?;
    if !leads(&ctx, rule.department_id) {
        return Err(if ctx.access.platform_role().is_some() {
            AppError::denied("department_admin_only", "Only an administrator of the department can approve this.")
        } else {
            AppError::not_found()
        });
    }
    if rule.state == "pending" {
        sqlx::query("UPDATE oidc_group_rules SET state = 'active', approved_by = $2, approved_at = now() WHERE id = $1")
            .bind(id)
            .bind(ctx.user_id())
            .execute(&mut *tx)
            .await?;
        rule.state = "active".into();
        rule.audit(&mut tx, "oidc_rule.approved");
    }
    tx.commit().await?;
    Ok(Json(rule.value()))
}

async fn remove(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    let rule = find(&mut tx, &ctx, id).await?;
    if !leads(&ctx, rule.department_id) && ctx.access.platform_role() != Some(Role::Admin) {
        return Err(if ctx.access.platform_role().is_some() {
            AppError::forbidden("Only administrators can remove group rules.")
        } else {
            AppError::not_found()
        });
    }
    let led: Vec<Uuid> = match (rule.scope.as_str(), rule.department_id) {
        ("department", Some(d)) if !custody::admins(&mut tx, d).await?.is_empty() => vec![d],
        _ => vec![],
    };
    sqlx::query("DELETE FROM oidc_group_rules WHERE id = $1").bind(id).execute(&mut *tx).await?;
    // Access must not outlive the rule until the person happens to sign in again.
    let lost: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "DELETE FROM grants WHERE source = 'oidc' AND rule_group = $1 AND scope = $2 AND department_id IS NOT DISTINCT FROM $3
           AND workspace_id IS NOT DISTINCT FROM $4 RETURNING id, user_id",
    )
    .bind(&rule.group_name)
    .bind(&rule.scope)
    .bind(rule.department_id)
    .bind(rule.workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    for (grant, user) in lost {
        let detail =
            json!({"grant_id": grant, "scope": rule.scope, "scope_id": rule.scope_id(), "role": rule.role, "rule": rule.group_name});
        tx.audit(rule.department_id, "grant.removed", ("user", user), detail);
    }
    if ctx.access.platform_role() == Some(Role::Admin) {
        custody::note_lost(&mut tx, &led, ctx.user_id()).await?;
    }
    rule.audit(&mut tx, "oidc_rule.removed");
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
