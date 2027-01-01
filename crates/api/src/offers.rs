//! Access that a department offers to an e-mail address. Who has an account here is the platform's knowledge, so the department
//! gets the same answer for every address that it does not know already. The account takes the offer when it next signs in.

use crate::authz::{Role, Scope};
use crate::ctx::Ctx;
use crate::custody::NOT_SUSPENDED;
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::util::text;
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use time::OffsetDateTime;
use uuid::Uuid;

const DAYS: i32 = 14;
const OPEN: &str = "closed_at IS NULL AND expires_at > now()";

type Row = (Uuid, String, String, Uuid, String, OffsetDateTime, OffsetDateTime);
const COLUMNS: &str = "id, email, scope, coalesce(workspace_id, department_id), role, offered_at, expires_at";
/// As a Grant, so that both stand in one list. An offer that waits says who has seen the invitation of the account.
fn value((id, email, scope, target, role, at, until): Row, seen_by: Option<Value>) -> Value {
    json!({"id": id, "user": {"id": null, "display_name": null, "email": email, "email_unverified": null, "service": false, "invite_seen_by": seen_by}, "scope": scope, "scope_id": target,
        "role": role, "source": "manual", "rule": null, "created_at": text(at), "pending": true, "waits": seen_by.is_some().then_some("invitation_seen"),
        "expires_at": text(until)})
}

pub async fn make(tx: &mut Tx, ctx: &Ctx, email: &str, scope: Scope, target: (Uuid, Option<Uuid>), role: Role) -> Result<Value> {
    let (department, id) = target;
    let workspace = id.filter(|_| scope == Scope::Workspace);
    sqlx::query(
        "UPDATE access_offers SET closed_at = now(), outcome = 'replaced'
         WHERE email = $1 AND department_id = $2 AND workspace_id IS NOT DISTINCT FROM $3 AND closed_at IS NULL",
    )
    .bind(email)
    .bind(department)
    .bind(workspace)
    .execute(&mut **tx)
    .await?;
    let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO access_offers (id, email, scope, department_id, workspace_id, role, offered_by, expires_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7, now() + make_interval(days => $8)) RETURNING {COLUMNS}"
    )))
    .bind(Uuid::new_v4())
    .bind(email)
    .bind(scope.as_str())
    .bind(department)
    .bind(workspace)
    .bind(role.as_str())
    .bind(ctx.user_id())
    .bind(DAYS)
    .fetch_one(&mut **tx)
    .await?;
    let detail = json!({"scope": scope.as_str(), "scope_id": row.3, "role": role.as_str()});
    tx.audit(Some(department), "grant.offered", ("access_offer", row.0), detail);
    Ok(value(row, None))
}

pub async fn open(conn: &mut PgConnection, scope: Scope, target: Uuid) -> Result<Vec<Value>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM access_offers WHERE scope = $1 AND coalesce(workspace_id, department_id) = $2 AND {OPEN} ORDER BY email"
    );
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(scope.as_str()).bind(target).fetch_all(&mut *conn).await?;
    let seen: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT o.id, s.id, s.display_name FROM access_offers o JOIN users u ON lower(u.email) = o.email AND u.kind = 'person'
         JOIN users s ON s.id = u.invite_seen_by WHERE o.id = ANY($1) AND o.waits_since IS NOT NULL",
    )
    .bind(rows.iter().map(|r| r.0).collect::<Vec<_>>())
    .fetch_all(conn)
    .await?;
    let by = |offer: Uuid| seen.iter().find(|s| s.0 == offer).map(|s| json!({"id": s.1, "name": s.2}));
    Ok(rows.into_iter().map(|r| (by(r.0), r)).map(|(seen, r)| value(r, seen)).collect())
}
/// Its scope, target and role, when it is open and of a department that the transaction works for.
pub async fn find(conn: &mut PgConnection, id: Uuid) -> Result<Option<(Scope, Uuid, Role)>> {
    let sql = format!("SELECT {COLUMNS} FROM access_offers WHERE id = $1 AND {OPEN} FOR UPDATE");
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id).fetch_optional(conn).await?;
    row.map(|r| Ok((if r.2 == "workspace" { Scope::Workspace } else { Scope::Department }, r.3, r.4.parse()?))).transpose()
}
pub async fn withdraw(tx: &mut Tx, id: Uuid) -> Result<()> {
    let department: Option<Uuid> = sqlx::query_scalar(
        "UPDATE access_offers SET closed_at = now(), outcome = 'withdrawn' WHERE id = $1 AND closed_at IS NULL RETURNING department_id",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    tx.audit(Some(department.ok_or_else(AppError::not_found)?), "grant.offer_withdrawn", ("access_offer", id), json!({}));
    Ok(())
}

#[derive(FromRow)]
struct Offer {
    id: Uuid,
    scope: String,
    department_id: Uuid,
    workspace_id: Option<Uuid>,
    role: String,
    offered_by: Uuid,
    /// Whoever offered it could still give it.
    may: bool,
    /// Another person had the invitation link of the account in hand and could have opened it.
    seen_by: Option<Uuid>,
    waits_since: Option<OffsetDateTime>,
}

/// Turns what was offered to this account into access. Called while it signs in, with everything open to the transaction. Only
/// for an address that is shown to be theirs, and only while whoever offered it could still give it. When somebody else has
/// seen the invitation of the account, the offer waits until it is confirmed, or until the person has set a new password.
pub async fn take(tx: &mut Tx, user: Uuid) -> Result<()> {
    let sql = format!(
        "SELECT o.id, o.scope, o.department_id, o.workspace_id, o.role, o.offered_by, u.invite_seen_by AS seen_by, o.waits_since,
                EXISTS (SELECT 1 FROM grants g JOIN users b ON b.id = g.user_id WHERE g.user_id = o.offered_by AND NOT b.disabled AND g.role = 'admin'
                          AND g.department_id = o.department_id AND {NOT_SUSPENDED}
                          AND (g.workspace_id = o.workspace_id
                               OR (g.scope = 'department' AND NOT EXISTS (SELECT 1 FROM workspaces w WHERE w.id = o.workspace_id AND w.sealed)))) AS may
         FROM access_offers o JOIN users u ON lower(u.email) = o.email AND u.kind = 'person' AND NOT u.email_unverified
         WHERE u.id = $1 AND o.closed_at IS NULL AND o.expires_at > now() ORDER BY o.offered_at FOR UPDATE OF o"
    );
    let offers: Vec<Offer> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(user).fetch_all(&mut **tx).await?;
    for o in offers {
        let (id, department) = (o.id, Some(o.department_id));
        if !o.may {
            close(tx, id, "lapsed").await?;
            tx.audit(department, "grant.offer_lapsed", ("access_offer", id), json!({"offered_by": o.offered_by}));
            continue;
        }
        if let Some(seen_by) = o.seen_by {
            if o.waits_since.is_none() {
                sqlx::query("UPDATE access_offers SET waits_since = now() WHERE id = $1").bind(id).execute(&mut **tx).await?;
                let detail = json!({"because": "invitation_seen", "user_id": user, "seen_by": seen_by, "offered_by": o.offered_by});
                tx.audit(department, "grant.offer_waits", ("access_offer", id), detail);
            }
            continue;
        }
        give(tx, &o, user, o.offered_by).await?;
    }
    Ok(())
}
async fn close(tx: &mut Tx, id: Uuid, outcome: &str) -> Result<()> {
    sqlx::query("UPDATE access_offers SET closed_at = now(), outcome = $2 WHERE id = $1").bind(id).bind(outcome).execute(&mut **tx).await?;
    Ok(())
}
async fn give(tx: &mut Tx, o: &Offer, user: Uuid, by: Uuid) -> Result<()> {
    close(tx, o.id, "taken").await?;
    // Access that was given in the meantime is newer than the offer.
    let grant: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO grants (id, user_id, scope, department_id, workspace_id, role, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7)
         ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(user)
    .bind(&o.scope)
    .bind(o.department_id)
    .bind(o.workspace_id)
    .bind(&o.role)
    .bind(by)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(grant) = grant {
        let detail = json!({"grant_id": grant, "scope": o.scope, "scope_id": o.workspace_id.unwrap_or(o.department_id), "role": o.role, "first_admin": false, "offer_id": o.id, "offered_by": o.offered_by});
        tx.audit(Some(o.department_id), "grant.added", ("user", user), detail);
    }
    Ok(())
}

/// Somebody who may give this access says that the account is in the right hands. The caller has checked that they may, and
/// holds the offer. Returns the access.
pub async fn confirm(tx: &mut Tx, id: Uuid, by: Uuid) -> Result<Uuid> {
    let sql = "SELECT o.*, true AS may, u.invite_seen_by AS seen_by, u.id AS user_id FROM access_offers o
        JOIN users u ON lower(u.email) = o.email AND u.kind = 'person' AND NOT u.email_unverified AND NOT u.disabled
        WHERE o.id = $1 AND o.waits_since IS NOT NULL FOR UPDATE OF o";
    #[derive(FromRow)]
    struct Waiting {
        user_id: Uuid,
        #[sqlx(flatten)]
        offer: Offer,
    }
    let found: Option<Waiting> = sqlx::query_as(sql).bind(id).fetch_optional(&mut **tx).await?;
    // Nothing is said about an address before its owner has signed in.
    let Waiting { user_id: user, offer: o } = found.ok_or_else(|| {
        AppError::conflict(
            "offer_not_waiting",
            "This offer does not wait for a confirmation. The person gets the access at the next sign-in.",
        )
    })?;
    let detail = json!({"user_id": user, "seen_by": o.seen_by, "offered_by": o.offered_by});
    tx.audit(Some(o.department_id), "grant.offer_confirmed", ("access_offer", id), detail);
    give(tx, &o, user, by).await?;
    Ok(sqlx::query_scalar(
        "SELECT id FROM grants WHERE user_id = $1 AND scope = $2 AND department_id = $3 AND workspace_id IS NOT DISTINCT FROM $4 ORDER BY source LIMIT 1",
    )
    .bind(user)
    .bind(&o.scope)
    .bind(o.department_id)
    .bind(o.workspace_id)
    .fetch_one(&mut **tx)
    .await?)
}
