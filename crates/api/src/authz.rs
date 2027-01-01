//! The one place that decides who may see or do what. Handlers never compare roles themselves.
//!
//! Rules (CONTRACT section 2): department grants cover their workspaces except sealed ones;
//! platform grants give no content access; break-glass gives department viewer for a time;
//! restricted items open only for their access list and workspace admins. Something the caller
//! may not see answers 404; something they see but may not do answers 403.

use crate::db::{self, Tx};
use crate::error::{AppError, Result};
use crate::records;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection};
use std::collections::HashMap;
use std::str::FromStr;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Operator,
    Admin,
}
impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Operator => "operator",
            Role::Admin => "admin",
        }
    }
}
impl FromStr for Role {
    type Err = AppError;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "viewer" => Ok(Role::Viewer),
            "operator" => Ok(Role::Operator),
            "admin" => Ok(Role::Admin),
            _ => Err(AppError::invalid("Unknown role.")),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Platform,
    Department,
    Workspace,
}
impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Platform => "platform",
            Scope::Department => "department",
            Scope::Workspace => "workspace",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Classification {
    Public,
    Internal,
    Confidential,
    Restricted,
}
impl Classification {
    pub fn as_str(self) -> &'static str {
        match self {
            Classification::Public => "public",
            Classification::Internal => "internal",
            Classification::Confidential => "confidential",
            Classification::Restricted => "restricted",
        }
    }
    /// What people read, in English and Malay. "Restricted" is never shown: Terhad is the lowest official level in
    /// Malaysia, and this is the highest here.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Classification::Public => ("Public", "Umum"),
            Classification::Internal => ("Internal", "Dalaman"),
            Classification::Confidential => ("Confidential", "Sulit"),
            Classification::Restricted => ("Highly confidential", "Sangat sulit"),
        }
    }
    /// The same for documents, beside the stored value.
    pub fn labels(stored: &str) -> serde_json::Value {
        stored.parse::<Self>().map_or(serde_json::Value::Null, |c| {
            let (en, ms) = c.label();
            serde_json::json!({"en": en, "ms": ms})
        })
    }
}
impl FromStr for Classification {
    type Err = AppError;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "public" => Ok(Self::Public),
            "internal" => Ok(Self::Internal),
            "confidential" => Ok(Self::Confidential),
            "restricted" => Ok(Self::Restricted),
            _ => Err(AppError::invalid("Unknown classification.")),
        }
    }
}

/// Everything a principal may do, read fresh for each request.
#[derive(Clone, Debug)]
pub struct Access {
    pub user_id: Uuid,
    pub service: bool,
    platform: Option<Role>,
    departments: HashMap<Uuid, Role>,
    /// Workspace id to (department, direct role).
    workspaces: HashMap<Uuid, (Uuid, Role)>,
    break_glass: Vec<Uuid>,
}

#[derive(FromRow)]
struct GrantRow {
    scope: String,
    department_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
    role: String,
}

impl Access {
    pub async fn load(conn: &mut PgConnection, user_id: Uuid, service: bool) -> Result<Self> {
        let mut own = db::as_person(conn, user_id).await?;
        let grants: Vec<GrantRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT g.scope, g.department_id, g.workspace_id, g.role FROM grants g WHERE g.user_id = $1 AND {}",
            crate::custody::NOT_SUSPENDED
        )))
        .bind(user_id)
        .fetch_all(&mut *own)
        .await?;
        let break_glass: Vec<Uuid> =
            sqlx::query_scalar("SELECT department_id FROM break_glass WHERE user_id = $1 AND ended_at IS NULL AND expires_at > now()")
                .bind(user_id)
                .fetch_all(&mut *own)
                .await?;
        own.rollback().await?;
        let mut access = Self { user_id, service, platform: None, departments: HashMap::new(), workspaces: HashMap::new(), break_glass };
        for g in grants {
            let role: Role = g.role.parse()?;
            match (g.scope.as_str(), g.department_id, g.workspace_id) {
                ("platform", _, _) => access.platform = access.platform.max(Some(role)),
                ("department", Some(d), _) => {
                    access.departments.entry(d).and_modify(|r| *r = role.max(*r)).or_insert(role);
                }
                ("workspace", Some(d), Some(w)) => {
                    access.workspaces.entry(w).and_modify(|r| r.1 = role.max(r.1)).or_insert((d, role));
                }
                _ => {}
            }
        }
        // Break-glass only means something while the person still runs the platform.
        if access.platform != Some(Role::Admin) {
            access.break_glass.clear();
        }
        Ok(access)
    }

    /// Departments whose rows this principal's transactions may touch.
    pub fn department_ids(&self) -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = self.departments.keys().copied().collect();
        ids.extend(self.workspaces.values().map(|(d, _)| *d));
        ids.extend(&self.break_glass);
        ids.sort();
        ids.dedup();
        ids
    }
    /// Withholds platform rights until the person uses an authenticator app.
    pub fn suspend_platform(&mut self) -> bool {
        self.break_glass.clear();
        self.platform.take().is_some()
    }
    /// Departments open to this person through break-glass and nothing else.
    pub fn break_glass_only(&self) -> Vec<Uuid> {
        let own = |d: &Uuid| self.departments.contains_key(d) || self.workspaces.values().any(|(w, _)| w == d);
        self.break_glass.iter().filter(|d| !own(d)).copied().collect()
    }
    pub fn platform_role(&self) -> Option<Role> {
        self.platform
    }
    pub fn department_role(&self, department: Uuid) -> Option<Role> {
        let glass = self.break_glass.contains(&department).then_some(Role::Viewer);
        self.departments.get(&department).copied().max(glass)
    }
    fn workspace_role(&self, workspace: Uuid, department: Uuid, sealed: bool) -> Option<Role> {
        let direct = self.workspaces.get(&workspace).map(|(_, r)| *r);
        if sealed { direct } else { direct.max(self.department_role(department)) }
    }
    pub fn is_department_member(&self, department: Uuid) -> bool {
        self.department_ids().contains(&department)
    }
    /// Departments where this principal has at least this role.
    pub fn departments_with(&self, need: Role) -> Vec<Uuid> {
        self.department_ids().into_iter().filter(|d| self.department_role(*d) >= Some(need)).collect()
    }
    /// Admin of a workspace of this department.
    pub fn runs_workspace_in(&self, department: Uuid) -> bool {
        self.workspaces.values().any(|(d, r)| *d == department && *r == Role::Admin)
    }
    /// May give or take access there. Only for them are the e-mail addresses of other people.
    pub fn manages_access(&self, department: Option<Uuid>, workspace: Option<Uuid>) -> bool {
        self.platform == Some(Role::Admin)
            || department.is_some_and(|d| self.departments.get(&d) == Some(&Role::Admin))
            || workspace.is_some_and(|w| self.workspaces.get(&w).is_some_and(|(_, r)| *r == Role::Admin))
    }
    /// The departments and the workspaces of which it is an administrator.
    pub fn administers(&self) -> (Vec<Uuid>, Vec<Uuid>) {
        let departments = self.departments.iter().filter(|(_, r)| **r == Role::Admin).map(|(d, _)| *d).collect();
        (departments, self.workspaces.iter().filter(|(_, (_, r))| *r == Role::Admin).map(|(w, _)| *w).collect())
    }
    /// Admin of the platform, a department or a workspace: may look people up to give them access.
    pub fn is_any_admin(&self) -> bool {
        self.platform == Some(Role::Admin)
            || self.departments.values().any(|r| *r == Role::Admin)
            || self.workspaces.values().any(|(_, r)| *r == Role::Admin)
    }

    pub fn require_platform(&self, need: Role) -> Result<()> {
        if self.platform >= Some(need) {
            return Ok(());
        }
        Err(AppError::forbidden("Only platform staff with the right role can do this."))
    }
    pub fn require_department(&self, department: Uuid, need: Role) -> Result<Role> {
        match self.department_role(department) {
            Some(role) if role >= need => Ok(role),
            Some(_) => Err(AppError::forbidden("Your role in this department does not allow this.")),
            None if self.is_department_member(department) => Err(AppError::forbidden("Only members of the whole department can do this.")),
            None => Err(AppError::not_found()),
        }
    }
    /// Platform chain or system pages when None, else a department.
    pub fn require_scope(&self, department: Option<Uuid>, need: Role) -> Result<()> {
        match department {
            Some(d) => self.require_department(d, need).map(|_| ()),
            None => self.require_platform(need),
        }
    }

    /// The role that a department's log needs, and what a case's log needs in that case. Reading the shared items does
    /// not include who did what with them. For another system the scope audit:read of its key decides, which only an
    /// administrator of the department can have given it, so its account needs no more than to belong there.
    pub fn log_role(&self) -> Role {
        if self.service { Role::Viewer } else { Role::Admin }
    }
    /// The audit log and everything that is drawn from it: a department's for its administrators, the platform's for
    /// platform staff. Emergency access does not include it.
    pub fn require_log(&self, department: Option<Uuid>) -> Result<()> {
        self.require_scope(department, if department.is_some() { self.log_role() } else { Role::Viewer })
    }
    pub fn reads_log(&self, department: Uuid) -> bool {
        self.department_role(department) >= Some(self.log_role())
    }
}

#[derive(FromRow, Clone)]
pub struct WorkspaceRow {
    pub id: Uuid,
    pub department_id: Uuid,
    pub name_sealed: Vec<u8>,
    pub kind: String,
    pub reference_sealed: Option<Vec<u8>>,
    pub sealed: bool,
    pub closed: bool,
    pub created_at: OffsetDateTime,
}

/// Workspaces the principal can open, with the effective role in each.
pub async fn workspaces(conn: &mut PgConnection, access: &Access) -> Result<Vec<(WorkspaceRow, Role)>> {
    let rows: Vec<WorkspaceRow> = sqlx::query_as(
        "SELECT id, department_id, name_sealed, kind, reference_sealed, sealed, closed, created_at
         FROM workspaces WHERE department_id = ANY($1) ORDER BY created_at DESC",
    )
    .bind(access.department_ids())
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().filter_map(|w| access.workspace_role(w.id, w.department_id, w.sealed).map(|role| (w, role))).collect())
}

pub async fn workspace(conn: &mut PgConnection, access: &Access, id: Uuid, need: Role) -> Result<(WorkspaceRow, Role)> {
    let row: WorkspaceRow = sqlx::query_as(
        "SELECT id, department_id, name_sealed, kind, reference_sealed, sealed, closed, created_at
         FROM workspaces WHERE id = $1 AND department_id = ANY($2)",
    )
    .bind(id)
    .bind(access.department_ids())
    .fetch_optional(conn)
    .await?
    .ok_or_else(AppError::not_found)?;
    let role = access.workspace_role(row.id, row.department_id, row.sealed).ok_or_else(AppError::not_found)?;
    if role < need {
        return Err(AppError::forbidden("Your role in this workspace does not allow this."));
    }
    Ok((row, role))
}

/// Parameters $1 to $3 of [`VISIBLE`].
pub struct Visible {
    pub workspaces: Vec<Uuid>,
    pub admin: Vec<Uuid>,
    pub user_id: Uuid,
}
/// Condition on table `items i` that holds for the items the principal may open.
pub const VISIBLE: &str = "(i.workspace_id = ANY($1) AND (NOT i.restricted OR i.workspace_id = ANY($2)
    OR EXISTS (SELECT 1 FROM item_acl a WHERE a.item_id = i.id AND a.user_id = $3)))";

pub async fn visible(conn: &mut PgConnection, access: &Access) -> Result<Visible> {
    let list = workspaces(conn, access).await?;
    Ok(Visible {
        workspaces: list.iter().map(|(w, _)| w.id).collect(),
        admin: list.iter().filter(|(_, r)| *r == Role::Admin).map(|(w, _)| w.id).collect(),
        user_id: access.user_id,
    })
}

#[derive(FromRow, Clone)]
pub struct ItemRow {
    pub id: Uuid,
    pub department_id: Uuid,
    pub workspace_id: Uuid,
    pub kind: String,
    /// None once the item has been disposed of.
    pub wrapped_key: Option<Vec<u8>>,
    pub title_sealed: Option<Vec<u8>>,
    pub filename_sealed: Option<Vec<u8>>,
    pub url_sealed: Option<Vec<u8>>,
    pub waveform_sealed: Option<Vec<u8>>,
    pub mime: String,
    pub size: i64,
    pub sha256: String,
    pub classification: String,
    pub status: String,
    pub options: serde_json::Value,
    pub language_hints: Vec<String>,
    pub languages_detected: Vec<String>,
    pub duration_ms: Option<i64>,
    pub original_blob_id: Uuid,
    pub playback_blob_id: Option<Uuid>,
    pub generation: i32,
    /// Rises with every change that a certificate covers.
    pub transcript_version: i32,
    /// Rises only when a translation would come out differently.
    pub text_version: i32,
    /// Rises when the words change, are divided or joined, or a reading is settled.
    pub words_version: i32,
    /// Rises when a part is given to another speaker. A name is compared itself.
    pub speakers_version: i32,
    pub restricted: bool,
    pub legal_hold: bool,
    pub retention_until: Option<OffsetDateTime>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub created_by: Uuid,
    pub created_at: OffsetDateTime,
    pub last_edited_by: Option<Uuid>,
    pub certified_at: Option<OffsetDateTime>,
    pub certified_by: Option<Uuid>,
    pub certify_note_sealed: Option<Vec<u8>>,
    pub disposed_at: Option<OffsetDateTime>,
}

impl ItemRow {
    /// Refuses changes to certified and disposed items.
    pub fn require_editable(&self) -> Result<()> {
        self.require_live()?;
        match self.status.as_str() {
            "certified" => Err(AppError::conflict("item_certified", "This item is certified. Reopen it before changing it.")),
            "uploaded" | "processing" => Err(AppError::conflict("item_processing", "This item is still being processed.")),
            _ => Ok(()),
        }
    }
    pub fn require_live(&self) -> Result<()> {
        if self.status == "disposed" {
            return Err(AppError::conflict("item_disposed", "This item was disposed of. Its content no longer exists."));
        }
        Ok(())
    }
}

/// Loads an item the principal may open and checks the role in its workspace.
pub async fn item(conn: &mut PgConnection, access: &Access, id: Uuid, need: Role) -> Result<(ItemRow, Role)> {
    item_inner(conn, access, id, need, false).await
}
/// The same, holding the row so that a decision about its state stays true until commit. What changes on it from here on is
/// written into the log with the entry of the change.
pub async fn item_for_update(tx: &mut Tx, access: &Access, id: Uuid, need: Role) -> Result<(ItemRow, Role)> {
    let (row, role) = item_inner(tx, access, id, need, true).await?;
    records::watch(tx, &row).await?;
    Ok((row, role))
}
async fn item_inner(conn: &mut PgConnection, access: &Access, id: Uuid, need: Role, lock: bool) -> Result<(ItemRow, Role)> {
    let v = visible(conn, access).await?;
    let sql = format!("SELECT i.* FROM items i WHERE {VISIBLE} AND i.id = $4{}", if lock { " FOR UPDATE" } else { "" });
    let row: ItemRow = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(&v.workspaces)
        .bind(&v.admin)
        .bind(v.user_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(AppError::not_found)?;
    let (_, role) = workspace(conn, access, row.workspace_id, need).await?;
    Ok((row, role))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access() -> Access {
        Access {
            user_id: Uuid::new_v4(),
            service: false,
            platform: None,
            departments: HashMap::new(),
            workspaces: HashMap::new(),
            break_glass: vec![],
        }
    }

    #[test]
    fn sealed_workspaces_need_a_direct_grant() {
        let (d, w) = (Uuid::new_v4(), Uuid::new_v4());
        let mut a = access();
        a.departments.insert(d, Role::Admin);
        assert_eq!(a.workspace_role(w, d, false), Some(Role::Admin));
        assert_eq!(a.workspace_role(w, d, true), None);
        a.workspaces.insert(w, (d, Role::Viewer));
        assert_eq!(a.workspace_role(w, d, true), Some(Role::Viewer));
        assert_eq!(a.workspace_role(w, d, false), Some(Role::Admin));
    }

    #[test]
    fn platform_admins_have_no_department_role() {
        let d = Uuid::new_v4();
        let mut a = access();
        a.platform = Some(Role::Admin);
        assert!(a.department_ids().is_empty());
        assert_eq!(a.require_department(d, Role::Viewer).unwrap_err().code, "not_found");
        a.break_glass.push(d);
        assert_eq!(a.department_role(d), Some(Role::Viewer));
        assert_eq!(a.require_department(d, Role::Operator).unwrap_err().code, "forbidden");
        assert_eq!(a.workspace_role(Uuid::new_v4(), d, true), None);
    }
}
