//! Sending a statement back. What was read back or signed is not reopened: it is closed, kept, and followed by a new version.

use super::reason;
use super::statements::{done, open};
use crate::api::{Api, doc};
use crate::authz::Role;
use crate::content::returns::{ReturnCode, Why};
use crate::content::seen;
use crate::content::signers::Signers;
use crate::content::statements;
use crate::ctx::Ctx;
use crate::error::{AppError, Result};
use crate::util::{Body, Id};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes(api: &mut Api) {
    api.post(
        "/statements/{id}/return",
        give_back,
        doc("Statements", "Send back for changes").body::<Return>().ok("Statement").note(
            "From in_review, read_back and signed, never once it is locked. Once it was read back it needs code. Then a new version begins, which needs the read-back and all signatures again. The one before stays in sent_back with its signatures, who sent it back, when and why. Whoever sends back counts as having worked on the statement.",
        ),
    );
}

#[derive(Deserialize, JsonSchema)]
struct Return {
    /// Free text. Needed from in_review, and with the code other.
    reason: Option<String>,
    /// Needed from read_back and signed, refused from in_review.
    code: Option<ReturnCode>,
    /// witness, officer or interpreter. Goes with signer_refused, signer_unavailable and signature_invalid.
    signer: Option<String>,
    /// The version that the person has read.
    expected_version: i32,
    /// How many signatures of it he has seen (the length of Statement.signatures). None of them holds afterwards.
    expected_signatures: i64,
}
async fn give_back(ctx: Ctx, Id(id): Id, Body(b): Body<Return>) -> Result<Json<Value>> {
    let words = b.reason.as_deref().filter(|r| !r.trim().is_empty()).map(|r| reason(r, 3)).transpose()?;
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Operator, &["in_review", "read_back", "signed"]).await?;
    let (content, sha, calls) = o.seen(&mut tx, b.expected_version).await?;
    seen::signatures(&mut tx, id, o.row.version, b.expected_signatures).await?;
    let mut detail = json!({"from": o.row.status});
    match b.code {
        // Also before the first signature: a refusal must not go unrecorded.
        None if o.row.status != "in_review" => {
            return Err(AppError::invalid("This statement was read back. Choose a reason from the list to send it back."));
        }
        None if b.signer.is_some() => return Err(AppError::invalid("signer goes only with a code about a signer.")),
        None if words.is_none() => return Err(AppError::invalid("Give a reason of 3 to 1000 characters.")),
        None => {}
        Some(_) if o.row.status == "in_review" => {
            return Err(AppError::invalid("code is for a statement that was read back. Describe in reason what has to change."));
        }
        Some(code) => {
            let signers = Signers::of(&mut tx, id).await?;
            let why = Why { code, signer: b.signer, reason: words.clone() }.check(&signers.needed)?;
            let signed: Vec<String> =
                sqlx::query_scalar("SELECT signer_role FROM signatures WHERE statement_id = $1 AND version = $2 ORDER BY created_at, id")
                    .bind(id)
                    .bind(o.row.version)
                    .fetch_all(&mut *tx)
                    .await?;
            // The free text stays with the statement and out of the log.
            detail["sent_back"] =
                json!({"version": o.row.version, "content_sha256": sha, "code": why.code, "signer": why.signer, "signed": signed});
            // Signatures and the read-back belong to a version, so in the next one they have to be given again.
            let (version, by) = (o.row.version + 1, Some(ctx.user_id()));
            statements::add_version(&mut tx, &o.key, &o.row, version, &content, by, Some(&why.stored()?), &calls).await?;
        }
    }
    let words = words.map(|w| o.key.seal("statements", "returned_reason", id, &w)).transpose()?;
    sqlx::query("UPDATE statements SET status = 'draft', returned_reason_sealed = $2, template = neutral_template(template) WHERE id = $1")
        .bind(id)
        .bind(words)
        .execute(&mut *tx)
        .await?;
    done(tx, &ctx, o, "statement.returned", detail).await
}
