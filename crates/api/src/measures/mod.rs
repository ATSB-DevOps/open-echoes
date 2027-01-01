//! Figures for dashboards, governance, health and alerts. Counts, times and money only, never content.

pub mod alerts;
mod dashboards;
pub mod governance;
pub mod health;
pub mod raise;

pub use dashboards::{backlog, quality, turnaround};

use crate::api::Api;
use crate::authz::{self, Access, Role, VISIBLE, Visible};
use crate::ctx::Ctx;
use crate::db::{Scope, Tx};
use crate::error::{AppError, Result};
use sqlx::PgConnection;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    dashboards::routes(api);
    governance::routes(api);
    health::routes(api);
    alerts::routes(api);
}

/// The items a figure is about: the whole system, a department or a workspace, and of those only what
/// the person may open. The whole system counts everything.
pub struct Area {
    pub department: Option<Uuid>,
    pub workspace: Option<Uuid>,
    pub from: OffsetDateTime,
    pub to: OffsetDateTime,
    /// Whether to say who did how much. That is for administrators of the department or the workspace.
    pub by_person: bool,
    visible: Visible,
}

impl Area {
    pub async fn new(
        conn: &mut PgConnection,
        access: &Access,
        department: Option<Uuid>,
        workspace: Option<Uuid>,
        (from, to): (OffsetDateTime, OffsetDateTime),
    ) -> Result<Self> {
        let mut department = department;
        let (visible, role) = match (department, workspace) {
            (_, Some(w)) => {
                let (row, role) = authz::workspace(conn, access, w, Role::Viewer).await?;
                if department.is_some_and(|d| d != row.department_id) {
                    return Err(AppError::not_found());
                }
                department = Some(row.department_id);
                (authz::visible(conn, access).await?, role)
            }
            (Some(d), None) => {
                let role = access.require_department(d, Role::Viewer)?;
                (authz::visible(conn, access).await?, role)
            }
            (None, None) => {
                access.require_platform(Role::Viewer)?;
                let all: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM workspaces").fetch_all(conn).await?;
                (Visible { workspaces: all.clone(), admin: all, user_id: access.user_id }, Role::Viewer)
            }
        };
        Ok(Self { department, workspace, from, to, by_person: role == Role::Admin, visible })
    }

    /// Figures for the whole system are totals: what is about one item or one person stays inside its department.
    pub fn totals_only(&self) -> bool {
        self.department.is_none()
    }

    pub fn may_open(&self, workspace: Uuid) -> bool {
        self.visible.workspaces.contains(&workspace)
    }

    /// Runs a query over items. {ITEMS} stands for the condition on `items i`; $6 and $7 are the period.
    pub async fn rows<T>(&self, conn: &mut PgConnection, sql: &str) -> Result<Vec<T>>
    where
        T: for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
    {
        let items = format!("{VISIBLE} AND ($4::uuid IS NULL OR i.department_id = $4) AND ($5::uuid IS NULL OR i.workspace_id = $5)");
        // Every parameter is used, so that the database knows its type.
        let sql = sql.replace("{ITEMS}", &format!("({items} AND $6::timestamptz IS NOT NULL AND $7::timestamptz IS NOT NULL)"));
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(&self.visible.workspaces)
            .bind(&self.visible.admin)
            .bind(self.visible.user_id)
            .bind(self.department)
            .bind(self.workspace)
            .bind(self.from)
            .bind(self.to)
            .fetch_all(conn)
            .await?)
    }
    pub async fn row<T>(&self, conn: &mut PgConnection, sql: &str) -> Result<T>
    where
        T: for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
    {
        self.rows(conn, sql).await?.pop().ok_or_else(|| anyhow::anyhow!("an aggregate returned no row").into())
    }
}

/// A transaction that can see the area: everything for platform figures, else the caller's departments.
pub async fn area_tx(ctx: &Ctx, whole_system: bool) -> Result<Tx> {
    if whole_system {
        ctx.access.require_platform(Role::Viewer)?;
        ctx.tx_scope(Scope::System).await
    } else {
        ctx.tx().await
    }
}
