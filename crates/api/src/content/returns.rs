//! Versions of a statement that were sent back after they had been read back or signed. Such a version is closed for good
//! and stays in the history with its signatures, who sent it back, when and why. See CONTRACT section 30.

use super::ItemKey;
use super::statements::{readback_of, signatures, version_row};
use crate::error::{AppError, Result};
use crate::util::{People, text};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReturnCode {
    /// Somebody who has to sign does not want to, or takes the signature back.
    SignerRefused,
    /// Somebody who has to sign cannot be reached any more.
    SignerUnavailable,
    /// The wrong person signed, or the picture cannot be used.
    SignatureInvalid,
    TextWrong,
    /// It is not clear who said something that the statement rests on.
    SpeakerUnclear,
    /// Needs the free text.
    Other,
}

/// Why a version was sent back. Kept in the version that follows it, which nobody can change.
#[derive(Serialize, Deserialize)]
pub struct Why {
    pub code: ReturnCode,
    pub signer: Option<String>,
    pub reason: Option<String>,
}
impl Why {
    pub fn check(self, needed: &[&str]) -> Result<Self> {
        use ReturnCode::*;
        let about_signer = matches!(self.code, SignerRefused | SignerUnavailable | SignatureInvalid);
        match &self.signer {
            None if about_signer => return Err(AppError::invalid("Say with signer who it is about: witness, officer or interpreter.")),
            Some(_) if !about_signer => return Err(AppError::invalid("signer goes only with a code about a signer.")),
            Some(s) if !needed.contains(&s.as_str()) => {
                return Err(AppError::invalid(format!("signer must be one who has to sign this version: {}.", needed.join(", "))));
            }
            _ => {}
        }
        if self.code == Other && self.reason.is_none() {
            return Err(AppError::invalid("Describe the reason when it is not in the list."));
        }
        Ok(self)
    }
    pub fn stored(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

/// What stands beside a version about how it came to be. The words are always the server's own, never a person's.
pub enum Note {
    SentBack(Option<Why>),
    Text(String),
}
impl Note {
    /// From before there were codes.
    const EARLIER: &str = "Sent back after signing";

    pub fn read(stored: String) -> Self {
        match serde_json::from_str(&stored) {
            Ok(why) => Self::SentBack(Some(why)),
            Err(_) if stored == Self::EARLIER => Self::SentBack(None),
            Err(_) => Self::Text(stored),
        }
    }
    pub fn shown(self) -> String {
        match self {
            Self::SentBack(_) => "The version before was sent back".into(),
            Self::Text(t) => t,
        }
    }
}

struct Returned {
    version: i32,
    by: Option<Uuid>,
    at: OffsetDateTime,
    why: Option<Why>,
}
async fn returned(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Vec<Returned>> {
    let rows: Vec<(i32, Option<Uuid>, OffsetDateTime, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT version, author_id, created_at, reason_sealed FROM statement_versions WHERE statement_id = $1 AND reason_sealed IS NOT NULL ORDER BY version",
    )
    .bind(id)
    .fetch_all(conn)
    .await?;
    let mut out = vec![];
    for (version, by, at, stored) in rows {
        let stored = key.open("statement_versions", "reason", version_row(id, version), &stored)?.unwrap_or_default();
        if let Note::SentBack(why) = Note::read(stored) {
            out.push(Returned { version: version - 1, by, at, why });
        }
    }
    Ok(out)
}

/// How many versions of the statement were sent back.
pub async fn count(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<usize> {
    Ok(returned(conn, key, id).await?.len())
}

/// Every version that was sent back, oldest first, with the signatures it already had.
pub async fn list(conn: &mut PgConnection, key: &ItemKey, id: Uuid) -> Result<Vec<Value>> {
    let rows = returned(&mut *conn, key, id).await?;
    let people = People::load(&mut *conn, rows.iter().map(|r| r.by)).await?;
    let mut out = vec![];
    for r in rows {
        let sha: String = sqlx::query_scalar("SELECT sha256 FROM statement_versions WHERE statement_id = $1 AND version = $2")
            .bind(id)
            .bind(r.version)
            .fetch_one(&mut *conn)
            .await?;
        let why = r.why.as_ref();
        out.push(json!({"version": r.version, "by": people.get(r.by), "at": text(r.at), "code": why.map(|w| w.code),
            "signer": why.and_then(|w| w.signer.as_ref()), "reason": why.and_then(|w| w.reason.as_ref()), "content_sha256": sha,
            "readback": readback_of(&mut *conn, key, id, r.version).await?, "signatures": signatures(&mut *conn, key, id, r.version).await?}));
    }
    Ok(out)
}
