//! Who holds the keys to a department. Only its own administrators give access to it; this module
//! covers what happens when it has none yet, when it has lost them, and when an account was reset.
//! See CONTRACT sections 18 and 19.

use crate::authz::{Access, Role};
use crate::ctx::Ctx;
use crate::db::{self, Tx};
use crate::error::{AppError, Result};
use crate::state::AppState;
use crate::util::{People, text, text_opt};
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use std::collections::HashMap;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// How long a department can object when no second platform administrator exists, and how long a
/// platform administrator must have been one, and not been reset, before they count as a second one.
/// Without the latter one person could make an account and approve with it.
pub const WAIT_HOURS: i64 = 72;

/// How long a platform administrator's own action keeps the waiting time of a proposal closed. Otherwise one person
/// could take a department's administrator away and, three days later, put in another.
pub const CLOSED_DAYS: i32 = 90;

/// No open suspension of the grant `g`.
pub const NOT_SUSPENDED: &str = "NOT EXISTS (SELECT 1 FROM access_suspensions s
    WHERE s.user_id = g.user_id AND s.department_id = g.department_id AND s.restored_at IS NULL)";
const ADMIN: &str = "g.scope = 'department' AND g.role = 'admin' AND u.kind = 'person'";

/// People who can give access to the department now.
pub async fn admins(conn: &mut PgConnection, department: Uuid) -> Result<Vec<Uuid>> {
    let sql = format!(
        "SELECT DISTINCT g.user_id FROM grants g JOIN users u ON u.id = g.user_id
         WHERE {ADMIN} AND g.department_id = $1 AND NOT u.disabled AND {NOT_SUSPENDED}"
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(department).fetch_all(&mut *db::whole_access(conn).await?).await?)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AdminState {
    Ok,
    /// Never had an administrator and holds nothing.
    Empty,
    /// Has content, or had administrators, but nobody who can give access.
    Orphaned,
}

/// Reads all departments' rows, so it runs in a transaction of its own.
pub async fn states(state: &AppState, departments: &[Uuid]) -> Result<HashMap<Uuid, AdminState>> {
    let sql = format!(
        "SELECT d.id, EXISTS (SELECT 1 FROM grants g JOIN users u ON u.id = g.user_id WHERE {ADMIN} AND g.department_id = d.id AND NOT u.disabled AND {NOT_SUSPENDED}),
                EXISTS (SELECT 1 FROM grants g JOIN users u ON u.id = g.user_id WHERE {ADMIN} AND g.department_id = d.id)
                  OR EXISTS (SELECT 1 FROM items i WHERE i.department_id = d.id)
         FROM departments d WHERE d.id = ANY($1)"
    );
    let mut tx = Tx::system(state).await?;
    let rows: Vec<(Uuid, bool, bool)> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(departments).fetch_all(&mut *tx).await?;
    Ok(rows
        .into_iter()
        .map(|(id, active, used)| {
            (
                id,
                if active {
                    AdminState::Ok
                } else if used {
                    AdminState::Orphaned
                } else {
                    AdminState::Empty
                },
            )
        })
        .collect())
}
/// Holds the department row, so that two first administrators cannot be named at once.
pub async fn state_locked(tx: &mut Tx, state: &AppState, department: Uuid) -> Result<AdminState> {
    let known: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM departments WHERE id = $1 FOR UPDATE").bind(department).fetch_optional(&mut **tx).await?;
    known.ok_or_else(AppError::not_found)?;
    states(state, &[department]).await?.remove(&department).ok_or_else(AppError::not_found)
}

/// Platform administrators who count as a second pair of eyes.
pub async fn seconds(conn: &mut PgConnection, not: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT g.user_id FROM grants g JOIN users u ON u.id = g.user_id
         WHERE g.scope = 'platform' AND g.role = 'admin' AND u.kind = 'person' AND NOT u.disabled AND u.last_sign_in_at IS NOT NULL
           AND g.created_at < now() - make_interval(hours => $2) AND (u.last_reset_at IS NULL OR u.last_reset_at < now() - make_interval(hours => $2))
           AND NOT g.user_id = ANY($1)",
    )
    .bind(not)
    .bind(WAIT_HOURS as i32)
    .fetch_all(&mut *db::whole_access(conn).await?)
    .await?)
}

/// The departments that this person can administer now.
pub async fn led_by(conn: &mut PgConnection, user: Uuid) -> Result<Vec<Uuid>> {
    let sql = format!(
        "SELECT DISTINCT g.department_id FROM grants g JOIN users u ON u.id = g.user_id WHERE {ADMIN} AND g.user_id = $1 AND NOT u.disabled AND {NOT_SUSPENDED}"
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(user).fetch_all(&mut *db::whole_access(conn).await?).await?)
}
/// Call after a platform administrator's action, with the departments that someone led before it. Those that now have
/// no administrator are marked.
pub async fn note_lost(tx: &mut Tx, before: &[Uuid], by: Uuid) -> Result<()> {
    if before.is_empty() {
        return Ok(());
    }
    // Two administrators removed at the same moment by two requests must not each look as if the other stayed.
    let held: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM departments WHERE id = ANY($1) ORDER BY id FOR UPDATE")
        .bind(before)
        .fetch_all(&mut **tx)
        .await?;
    for d in held {
        if admins(tx, d).await?.is_empty() {
            sqlx::query("UPDATE departments SET admins_lost_at = now(), admins_lost_by = $2 WHERE id = $1")
                .bind(d)
                .bind(by)
                .execute(&mut **tx)
                .await?;
            for chain in [Some(d), None] {
                tx.audit(chain, "department.admins_lost", ("department", d), json!({"by": by}));
            }
        }
    }
    Ok(())
}

// Accounts that were reset.

/// Closes the account's departments until each of them has made sure who is behind it. `by` are the people who could
/// have taken the account over: they cannot restore it.
pub async fn suspend(tx: &mut Tx, user: Uuid, by: &[Uuid], why: &'static str, detail: Value) -> Result<()> {
    let led = led_by(tx, user).await?;
    tx.manage_access().await?;
    sqlx::query("UPDATE users SET last_reset_at = now() WHERE id = $1").bind(user).execute(&mut **tx).await?;
    let departments: Vec<Uuid> =
        sqlx::query_scalar("SELECT DISTINCT department_id FROM grants WHERE user_id = $1 AND department_id IS NOT NULL ORDER BY 1")
            .bind(user)
            .fetch_all(&mut **tx)
            .await?;
    for d in departments {
        for who in by {
            sqlx::query(
                "INSERT INTO access_suspensions (id, user_id, department_id, reason, reset_by) VALUES ($1,$2,$3,$4,$5)
                 ON CONFLICT (user_id, department_id, reset_by) WHERE restored_at IS NULL DO UPDATE SET reason = excluded.reason, reset_at = now()",
            )
            .bind(Uuid::new_v4())
            .bind(user)
            .bind(d)
            .bind(why)
            .bind(who)
            .execute(&mut **tx)
            .await?;
        }
        let mut entry = json!({"department_id": d, "reason": why, "by": by});
        if let (Some(entry), Some(more)) = (entry.as_object_mut(), detail.as_object()) {
            entry.extend(more.clone());
        }
        for chain in [Some(d), None] {
            tx.audit(chain, "access.suspended", ("user", user), entry.clone());
        }
    }
    match by.first() {
        Some(first) => note_lost(tx, &led, *first).await,
        None => Ok(()),
    }
}
/// What the person is told on every page.
pub async fn suspended(conn: &mut PgConnection, user: Uuid) -> Result<Vec<Value>> {
    let rows: Vec<(Uuid, String, String, OffsetDateTime)> = sqlx::query_as(
        "SELECT DISTINCT ON (s.department_id) s.department_id, d.name, s.reason, s.reset_at FROM access_suspensions s JOIN departments d ON d.id = s.department_id
         WHERE s.user_id = $1 AND s.restored_at IS NULL ORDER BY s.department_id, s.reset_at DESC",
    )
    .bind(user)
    .fetch_all(&mut *db::as_person(conn, user).await?)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, reason, at)| json!({"department_id": id, "department": name, "reason": reason, "since": text(at)}))
        .collect())
}

#[derive(FromRow)]
pub struct Suspension {
    pub id: Uuid,
    pub user_id: Uuid,
    pub department_id: Uuid,
    reason: String,
    reset_by: Uuid,
    reset_at: OffsetDateTime,
    email: String,
    display_name: String,
    department: String,
}
const SUSPENSION: &str =
    "SELECT s.id, s.user_id, s.department_id, s.reason, s.reset_by, s.reset_at, u.email, u.display_name, d.name AS department
    FROM access_suspensions s JOIN users u ON u.id = s.user_id JOIN departments d ON d.id = s.department_id WHERE s.restored_at IS NULL";

/// An administrator of the department who had no part in the reset. If it has no such person, a second
/// platform administrator. If there is neither, the department's administrator who did it, after the waiting time.
async fn may_restore(conn: &mut PgConnection, access: &Access, s: &Suspension) -> Result<bool> {
    let me = access.user_id;
    if access.service || me == s.user_id {
        return Ok(false);
    }
    let own = access.department_role(s.department_id) == Some(Role::Admin);
    if own && me != s.reset_by {
        return Ok(true);
    }
    let involved = [s.user_id, s.reset_by];
    if admins(&mut *conn, s.department_id).await?.iter().any(|a| !involved.contains(a)) {
        return Ok(false);
    }
    let seconds = seconds(conn, &involved).await?;
    if me == s.reset_by {
        return Ok(own && seconds.is_empty() && crate::util::now() - s.reset_at > Duration::hours(WAIT_HOURS));
    }
    Ok(access.platform_role() == Some(Role::Admin) && seconds.contains(&me))
}
/// The newest that wait, and how many there are.
pub async fn restorations(conn: &mut PgConnection, access: &Access, departments: Option<&[Uuid]>) -> Result<(Vec<Value>, i64)> {
    const THEIRS: &str = "($1::uuid[] IS NULL OR s.department_id = ANY($1))";
    let sql = format!("{SUSPENSION} AND {THEIRS} ORDER BY s.reset_at DESC LIMIT 500");
    let rows: Vec<Suspension> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(departments).fetch_all(&mut *db::whole_access(conn).await?).await?;
    let sql = format!("SELECT count(*) FROM access_suspensions s WHERE s.restored_at IS NULL AND {THEIRS}");
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(departments).fetch_one(&mut *db::whole_access(conn).await?).await?;
    let people = People::load(&mut *conn, rows.iter().map(|r| Some(r.reset_by))).await?;
    let mut out = vec![];
    for s in rows {
        out.push(json!({"id": s.id, "user": {"id": s.user_id, "display_name": s.display_name, "email": s.email}, "department_id": s.department_id,
            "department": s.department, "reason": s.reason, "reset_by": people.get(Some(s.reset_by)), "reset_at": text(s.reset_at),
            "may_approve": may_restore(&mut *conn, access, &s).await?}));
    }
    Ok((out, total))
}
pub async fn restore(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<()> {
    let platform = ctx.access.platform_role() == Some(Role::Admin);
    if platform {
        tx.manage_access().await?;
    }
    let sql = format!("{SUSPENSION} AND s.id = $1 FOR UPDATE OF s");
    let s: Option<Suspension> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id).fetch_optional(&mut **tx).await?;
    let s = s.ok_or_else(AppError::not_found)?;
    if !platform && ctx.access.department_role(s.department_id) != Some(Role::Admin) {
        return Err(AppError::not_found());
    }
    if !may_restore(tx, &ctx.access, &s).await? {
        return Err(AppError::forbidden("Another administrator of the department has to decide this."));
    }
    sqlx::query("UPDATE access_suspensions SET restored_at = now(), restored_by = $2 WHERE id = $1")
        .bind(id)
        .bind(ctx.user_id())
        .execute(&mut **tx)
        .await?;
    for chain in [Some(s.department_id), None] {
        tx.audit(
            chain,
            "access.restored",
            ("user", s.user_id),
            json!({"department_id": s.department_id, "reason": s.reason, "reset_by": s.reset_by}),
        );
    }
    Ok(())
}

// Departments without an administrator.

#[derive(FromRow)]
struct Proposal {
    id: Uuid,
    department_id: Uuid,
    user_id: Uuid,
    proposed_by: Uuid,
    proposed_at: OffsetDateTime,
    takes_effect_at: Option<OffsetDateTime>,
    email: String,
    display_name: String,
    disabled: bool,
    department: String,
    /// A platform administrator's own action lately left the department without an administrator.
    closed: bool,
}
impl Proposal {
    /// What it takes for this to happen, given the platform administrators who can approve it.
    fn needs(&self, seconds: &[Uuid]) -> &'static str {
        match (self.closed, seconds.is_empty(), self.takes_effect_at) {
            (_, false, None) | (true, false, _) => "second_admin",
            (true, true, _) => "server",
            _ => "wait",
        }
    }
}
const PROPOSAL: &str = "SELECT p.id, p.department_id, p.user_id, p.proposed_by, p.proposed_at, p.takes_effect_at, u.email, u.display_name, u.disabled, d.name AS department,
    coalesce(d.admins_lost_at > now() - interval '90 days', false) AS closed
    FROM admin_proposals p JOIN users u ON u.id = p.user_id JOIN departments d ON d.id = p.department_id WHERE p.closed_at IS NULL";

/// Has any grant there, also one that is suspended: whoever belongs to the department may say no.
async fn belongs(conn: &mut PgConnection, user: Uuid) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT department_id FROM grants WHERE user_id = $1 AND department_id IS NOT NULL")
        .bind(user)
        .fetch_all(&mut *db::as_person(conn, user).await?)
        .await?)
}

/// The open proposals of these departments, by department; None means those the caller belongs to.
pub async fn proposals(conn: &mut PgConnection, access: &Access, departments: Option<&[Uuid]>) -> Result<Vec<(Uuid, Value)>> {
    let mine = belongs(&mut *conn, access.user_id).await?;
    let sql = format!("{PROPOSAL} AND p.department_id = ANY($1) ORDER BY p.proposed_at");
    let rows: Vec<Proposal> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(departments.unwrap_or(&mine)).fetch_all(&mut *db::whole_access(conn).await?).await?;
    let people = People::load(&mut *conn, rows.iter().map(|r| Some(r.proposed_by))).await?;
    let platform = access.platform_role() == Some(Role::Admin);
    let mut out = vec![];
    for p in rows {
        let seconds = seconds(&mut *conn, &[p.proposed_by, p.user_id]).await?;
        let may_approve = platform && seconds.contains(&access.user_id);
        let known = access.manages_access(Some(p.department_id), None) || p.user_id == access.user_id;
        out.push((
            p.department_id,
            json!({"id": p.id, "department_id": p.department_id, "department": p.department,
                "user": {"id": p.user_id, "display_name": p.display_name, "email": known.then_some(&p.email)}, "proposed_by": people.get(Some(p.proposed_by)),
                "proposed_at": text(p.proposed_at), "takes_effect_at": text_opt(p.takes_effect_at), "needs": p.needs(&seconds), "may_approve": may_approve,
                "may_object": platform || mine.contains(&p.department_id)}),
        ));
    }
    Ok(out)
}

pub async fn propose(tx: &mut Tx, ctx: &Ctx, department: Uuid, user: Uuid, reason: &str) -> Result<Value> {
    if state_locked(tx, &ctx.state, department).await? != AdminState::Orphaned {
        return Err(AppError::conflict("has_admin", "Only a department that has lost its administrators can be given one this way."));
    }
    tx.manage_access().await?;
    let closed: bool =
        sqlx::query_scalar("SELECT coalesce(admins_lost_at > now() - make_interval(days => $2), false) FROM departments WHERE id = $1")
            .bind(department)
            .bind(CLOSED_DAYS)
            .fetch_one(&mut **tx)
            .await?;
    let wait = !closed && seconds(tx, &[ctx.user_id(), user]).await?.is_empty();
    let id = Uuid::new_v4();
    let made: Option<Option<OffsetDateTime>> = sqlx::query_scalar(
        "INSERT INTO admin_proposals (id, department_id, user_id, reason, proposed_by, takes_effect_at)
         VALUES ($1,$2,$3,$4,$5, CASE WHEN $6 THEN now() + make_interval(hours => $7) END) ON CONFLICT DO NOTHING RETURNING takes_effect_at",
    )
    .bind(id)
    .bind(department)
    .bind(user)
    .bind(reason)
    .bind(ctx.user_id())
    .bind(wait)
    .bind(WAIT_HOURS as i32)
    .fetch_optional(&mut **tx)
    .await?;
    let at = made.ok_or_else(|| AppError::conflict("proposal_open", "Someone has already been proposed for this department."))?;
    for chain in [Some(department), None] {
        tx.audit(
            chain,
            "admin_proposal.made",
            ("admin_proposal", id),
            json!({"department_id": department, "user_id": user, "reason": reason, "takes_effect_at": text_opt(at)}),
        );
    }
    let list = proposals(tx, &ctx.access, Some(&[department])).await?;
    list.into_iter().next().map(|p| p.1).ok_or_else(AppError::not_found)
}

/// Whoever belongs to the department may object, also with access that is suspended, so the callers check who asks.
async fn open_proposal(tx: &mut Tx, id: Uuid) -> Result<Proposal> {
    tx.manage_access().await?;
    let sql = format!("{PROPOSAL} AND p.id = $1 FOR UPDATE OF p");
    let p: Option<Proposal> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id).fetch_optional(&mut **tx).await?;
    p.ok_or_else(AppError::not_found)
}
async fn close(tx: &mut Tx, p: &Proposal, outcome: &'static str, by: Option<Uuid>, objection: Option<&str>) -> Result<&'static str> {
    sqlx::query("UPDATE admin_proposals SET outcome = $2, closed_at = now(), closed_by = $3, objection = $4 WHERE id = $1")
        .bind(p.id)
        .bind(outcome)
        .bind(by)
        .bind(objection)
        .execute(&mut **tx)
        .await?;
    let action = match outcome {
        "applied" => "admin_proposal.applied",
        "stopped" => "admin_proposal.stopped",
        _ => "admin_proposal.lapsed",
    };
    for chain in [Some(p.department_id), None] {
        tx.audit(
            chain,
            action,
            ("admin_proposal", p.id),
            json!({"department_id": p.department_id, "user_id": p.user_id, "proposed_by": p.proposed_by, "approved_by": by.filter(|_| outcome == "applied"), "objection": objection}),
        );
    }
    Ok(outcome)
}

pub async fn approve(tx: &mut Tx, ctx: &Ctx, id: Uuid) -> Result<()> {
    ctx.access.require_platform(Role::Admin)?;
    let p = open_proposal(tx, id).await?;
    if !seconds(tx, &[p.proposed_by, p.user_id]).await?.contains(&ctx.user_id()) {
        return Err(AppError::forbidden(format!(
            "A second platform administrator has to approve this: not the person who proposed it or is proposed, and one of at least {WAIT_HOURS} hours' standing."
        )));
    }
    apply(tx, &ctx.state, &p, Some(ctx.user_id())).await.map(|_| ())
}
/// The way out when there is no second platform administrator and waiting is closed.
pub async fn approve_on_server(tx: &mut Tx, state: &AppState, id: Uuid) -> Result<&'static str> {
    let p = open_proposal(tx, id).await?;
    apply(tx, state, &p, None).await
}
pub async fn object(tx: &mut Tx, ctx: &Ctx, id: Uuid, reason: &str) -> Result<()> {
    let p = open_proposal(tx, id).await?;
    if ctx.access.platform_role() != Some(Role::Admin) && !belongs(tx, ctx.user_id()).await?.contains(&p.department_id) {
        return Err(AppError::not_found());
    }
    close(tx, &p, "stopped", Some(ctx.user_id()), Some(reason)).await.map(|_| ())
}

async fn apply(tx: &mut Tx, state: &AppState, p: &Proposal, by: Option<Uuid>) -> Result<&'static str> {
    if p.disabled || state_locked(tx, state, p.department_id).await? != AdminState::Orphaned {
        return close(tx, p, "lapsed", by, None).await;
    }
    let grant: Uuid = sqlx::query_scalar(
        "INSERT INTO grants AS g (id, user_id, scope, department_id, role, created_by) VALUES ($1,$2,'department',$3,'admin',$4)
         ON CONFLICT (user_id, scope, coalesce(workspace_id, department_id, '00000000-0000-0000-0000-000000000000'), source)
         DO UPDATE SET role = 'admin', created_by = $4, created_at = CASE WHEN g.role = 'admin' THEN g.created_at ELSE now() END RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(p.user_id)
    .bind(p.department_id)
    .bind(p.proposed_by)
    .fetch_one(&mut **tx)
    .await?;
    let approver = by.unwrap_or(p.proposed_by);
    sqlx::query("UPDATE access_suspensions SET restored_at = now(), restored_by = $3 WHERE user_id = $1 AND department_id = $2 AND restored_at IS NULL")
        .bind(p.user_id)
        .bind(p.department_id)
        .bind(approver)
        .execute(&mut **tx)
        .await?;
    tx.audit(
        Some(p.department_id),
        "grant.added",
        ("user", p.user_id),
        json!({"grant_id": grant, "scope": "department", "scope_id": p.department_id, "role": "admin", "proposal_id": p.id}),
    );
    close(tx, p, "applied", by, None).await
}

/// Applies what has waited long enough. A proposal whose second administrator is gone starts its waiting time, and one
/// whose department has since lost its administrators to a platform administrator stops waiting.
pub async fn run_due(state: &AppState) -> Result<()> {
    let mut tx = Tx::system(state).await?;
    let sql = format!("{PROPOSAL} ORDER BY p.proposed_at FOR UPDATE OF p SKIP LOCKED");
    let open: Vec<Proposal> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(&mut *tx).await?;
    for p in open {
        match p.takes_effect_at {
            Some(_) if p.closed => {
                sqlx::query("UPDATE admin_proposals SET takes_effect_at = NULL WHERE id = $1").bind(p.id).execute(&mut *tx).await?;
                tx.audit(Some(p.department_id), "admin_proposal.waiting_closed", ("admin_proposal", p.id), json!({}));
            }
            Some(at) if at <= crate::util::now() => _ = apply(&mut tx, state, &p, None).await?,
            Some(_) => {}
            None if p.closed => {}
            None if seconds(&mut tx, &[p.proposed_by, p.user_id]).await?.is_empty() => {
                let at: OffsetDateTime = sqlx::query_scalar(
                    "UPDATE admin_proposals SET takes_effect_at = now() + make_interval(hours => $2) WHERE id = $1 RETURNING takes_effect_at",
                )
                .bind(p.id)
                .bind(WAIT_HOURS as i32)
                .fetch_one(&mut *tx)
                .await?;
                tx.audit(Some(p.department_id), "admin_proposal.waiting", ("admin_proposal", p.id), json!({"takes_effect_at": text(at)}));
            }
            None => {}
        }
    }
    tx.commit().await
}

/// The administrators of each department, for the governance page.
pub async fn admin_lists(conn: &mut PgConnection) -> Result<HashMap<Uuid, Vec<Value>>> {
    let sql = format!(
        "SELECT DISTINCT g.department_id, lower(u.display_name), u.id, u.display_name,
                EXISTS (SELECT 1 FROM grants p WHERE p.user_id = u.id AND p.scope = 'platform' AND p.role = 'admin')
         FROM grants g JOIN users u ON u.id = g.user_id WHERE {ADMIN} AND NOT u.disabled AND {NOT_SUSPENDED} ORDER BY 1, 2, 3"
    );
    let rows: Vec<(Uuid, String, Uuid, String, bool)> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(&mut *db::whole_access(conn).await?).await?;
    let mut out: HashMap<Uuid, Vec<Value>> = HashMap::new();
    for (department, _, id, name, platform) in rows {
        out.entry(department).or_default().push(json!({"id": id, "name": name, "platform_admin": platform}));
    }
    Ok(out)
}
