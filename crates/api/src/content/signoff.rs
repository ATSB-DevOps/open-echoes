//! Who may certify a transcript or lock a statement: an administrator of the case who did not work on it, unless the
//! department lets people sign off their own work. Certifying, locking and the lists of who can do it all ask here.

use super::{certificates, statements};
use crate::authz::{self, Access, ItemRow, Role};
use crate::error::{AppError, Result};
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Clone, Copy)]
pub enum Work {
    Transcript,
    Statement(Uuid),
}

/// Refuses whoever may not. True when the person worked on it and the department lets them.
pub async fn check(conn: &mut PgConnection, access: &Access, item: &ItemRow, work: Work) -> Result<bool> {
    if access.service {
        return Err(AppError::forbidden("Only a person can do this."));
    }
    authz::workspace(&mut *conn, access, item.workspace_id, Role::Admin).await?;
    let (own, refusal) = match work {
        Work::Transcript => (
            certificates::worked_on(&mut *conn, item, access.user_id).await?,
            "You worked on this transcript, so someone else has to certify it.",
        ),
        Work::Statement(id) => {
            (statements::worked_on(&mut *conn, id, access.user_id).await?, "You worked on this statement, so someone else has to lock it.")
        }
    };
    if own && !crate::settings::department(conn, item.department_id).await?.allow_self_certify {
        return Err(AppError::denied("self_certify", refusal));
    }
    Ok(own)
}

/// Everybody for whom [`check`] passes now and who can sign in, by name.
pub async fn people(conn: &mut PgConnection, item: &ItemRow, work: Work) -> Result<Vec<Value>> {
    // Only narrows down whom to ask about. The rules are in `check`.
    let admins: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT u.id, u.display_name FROM users u WHERE u.kind = 'person' AND NOT u.disabled AND u.last_sign_in_at IS NOT NULL
           AND EXISTS (SELECT 1 FROM grants g WHERE g.user_id = u.id AND g.role = 'admin'
                       AND ((g.scope = 'department' AND g.department_id = $1) OR (g.scope = 'workspace' AND g.workspace_id = $2)))
         ORDER BY lower(u.display_name), u.id",
    )
    .bind(item.department_id)
    .bind(item.workspace_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut can = vec![];
    for (id, name) in admins {
        let access = Access::load(&mut *conn, id, false).await?;
        match check(&mut *conn, &access, item, work).await {
            Ok(_) => can.push(json!({"id": id, "name": name})),
            Err(e) if e.status.is_client_error() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(can)
}

/// The same for the page of a reader: null for those who may not read who has access to the case.
pub async fn shown(conn: &mut PgConnection, access: &Access, role: Role, item: &ItemRow, work: Work, open: bool) -> Result<Value> {
    if access.service || role < Role::Operator {
        return Ok(Value::Null);
    }
    Ok(if open { people(conn, item, work).await?.into() } else { json!([]) })
}
