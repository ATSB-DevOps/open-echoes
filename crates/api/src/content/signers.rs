//! Who has to sign a statement before it can be locked. The lock, the way back from a half-signed statement and the
//! counts in the list all ask here.

use crate::error::{AppError, Result};
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;

/// The present version of a statement: whose signatures it needs, and which of them are not there yet.
pub struct Signers {
    pub needed: Vec<&'static str>,
    pub missing: Vec<&'static str>,
}
impl Signers {
    fn new(method: Option<&str>, signed: &[String]) -> Self {
        let mut needed = vec!["witness", "officer"];
        if method == Some("interpreter") {
            // The witness knows only what the interpreter said, so the interpreter stands for it.
            needed.insert(1, "interpreter");
        }
        let missing = needed.iter().copied().filter(|r| !signed.iter().any(|s| s == r)).collect();
        Self { needed, missing }
    }
    pub fn done(&self) -> usize {
        self.needed.len() - self.missing.len()
    }

    pub async fn load(conn: &mut PgConnection, statements: &[Uuid]) -> Result<HashMap<Uuid, Self>> {
        let rows: Vec<(Uuid, Option<String>, Vec<String>)> = sqlx::query_as(
            "SELECT s.id,
                (SELECT r.method FROM readbacks r WHERE r.statement_id = s.id AND r.version = s.version
                   AND s.status IN ('read_back', 'signed', 'locked') ORDER BY r.created_at DESC LIMIT 1),
                ARRAY(SELECT DISTINCT g.signer_role FROM signatures g WHERE g.statement_id = s.id AND g.version = s.version)
             FROM statements s WHERE s.id = ANY($1)",
        )
        .bind(statements)
        .fetch_all(conn)
        .await?;
        Ok(rows.into_iter().map(|(id, method, signed)| (id, Self::new(method.as_deref(), &signed))).collect())
    }
    pub async fn of(conn: &mut PgConnection, statement: Uuid) -> Result<Self> {
        Self::load(conn, &[statement]).await?.remove(&statement).ok_or_else(AppError::not_found)
    }
}

/// Only those who have to sign can sign. The name of an interpreter who was not there would say that somebody interpreted.
pub async fn require_needed(conn: &mut PgConnection, statement: Uuid, role: &str) -> Result<()> {
    if Signers::of(conn, statement).await?.needed.contains(&role) {
        return Ok(());
    }
    let text = format!("This version was read back without an interpreter, so the {role} does not sign it.");
    Err(AppError::conflict("signer_not_needed", text))
}
/// Refuses while a signature is missing, and says whose.
pub async fn require_signed(conn: &mut PgConnection, statement: Uuid) -> Result<()> {
    let missing = Signers::of(conn, statement).await?.missing;
    if missing.is_empty() {
        return Ok(());
    }
    let who = missing.iter().map(|r| format!("the {r}")).collect::<Vec<_>>().join(" and ");
    let mut e = AppError::conflict("signatures_missing", format!("The statement cannot be locked yet. Still to sign: {who}."));
    e.signers = Some(missing.into());
    Err(e)
}
