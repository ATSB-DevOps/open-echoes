//! The text to sign and the signatures, on the officer's screen or on a device that was handed over.

use super::items::viewed;
use super::statements::{Open, done, open, set_status};
use crate::api::{Api, doc};
use crate::authz::Role;
use crate::content::signers::require_needed;
use crate::content::unnamed::require_confirmed;
use crate::content::{self, statements};
use crate::crypto::sha256_hex;
use crate::ctx::Ctx;
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::handover;
use crate::util::{Body, Id, require_text};
use crate::{record, records};
use axum::Json;
use base64::Engine;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Statements";
    api.post(
        "/statements/{id}/sign",
        sign,
        doc(T, "Add a signature")
            .body::<Sign>()
            .max_body(2 * 1024 * 1024)
            .ok("Statement | Signing")
            .note("A witness or an interpreter signs only on a device that was handed over to that role, otherwise 409 handover_needed. The officer signs in their own session. Only those who have to sign can sign: 409 signer_not_needed for an interpreter when this version was read back without one. One signature for each role and version, otherwise 409 already_signed. The picture is decoded first: 400 signature_unreadable for what is not one still PNG image, 400 signature_not_visible for one without visible strokes. While the device is handed over the answer is that of /signing."),
    );
    api.get(
        "/statements/{id}/signing",
        signing,
        doc(T, "The text to sign, and nothing about where it came from").ok("Signing").note(
            "While the device is handed over: 409 version_conflict when the statement is no longer at the version that was handed over.",
        ),
    );
}

#[derive(Deserialize, JsonSchema)]
struct Sign {
    expected_version: i32,
    signer_name: String,
    /// witness, officer or interpreter
    signer_role: String,
    /// drawn or thumbprint
    method: String,
    image_png_base64: String,
    consent_text: String,
}
const SIGNABLE: &[&str] = &["read_back", "signed"];

/// One signature for each role and version. The row of the statement is held, so two requests cannot both pass.
async fn require_unsigned(tx: &mut Tx, o: &Open, role: &str) -> Result<()> {
    let signed: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM signatures WHERE statement_id = $1 AND version = $2 AND signer_role = $3)")
            .bind(o.row.id)
            .bind(o.row.version)
            .bind(role)
            .fetch_one(&mut **tx)
            .await?;
    if signed {
        let text = format!("The {role} has already signed this version. To correct a signature, send the statement back.");
        return Err(AppError::conflict("already_signed", text));
    }
    Ok(())
}
/// Checks that this version can be signed now by this role, for handing the device over. Returns the department.
pub async fn for_signing(tx: &mut Tx, ctx: &Ctx, id: Uuid, version: i32, role: &str) -> Result<Uuid> {
    let o = open(tx, ctx, id, Role::Operator, SIGNABLE).await?;
    let (content, _, _) = o.seen(tx, version).await?;
    require_confirmed(tx, &o.item, &o.row, &content).await?;
    require_needed(tx, o.row.id, role).await?;
    require_unsigned(tx, &o, role).await?;
    Ok(o.row.department_id)
}
async fn signing_value(tx: &mut Tx, ctx: &Ctx, o: &Open, signed: bool) -> Result<Value> {
    let role = ctx.handover.as_ref().map_or("witness", |h| h.role.as_str());
    let name = match role {
        "interpreter" => statements::readback(tx, &o.key, o.row.id).await?["interpreter_name"].clone(),
        _ => content::speakers(tx, &o.key).await?.into_iter().find(|s| s["role"] == "witness").map_or(Value::Null, |s| s["name"].clone()),
    };
    let (content, _, _) = statements::content(tx, &o.key, o.row.id, o.row.version).await?;
    let blocks: Vec<Value> = content
        .blocks
        .iter()
        .map(|b| {
            let mut v = json!({"id": b.id, "type": b.kind});
            for (k, text) in [("question", &b.question), ("answer", &b.answer), ("text", &b.text)] {
                if let Some(text) = text {
                    v[k] = text.as_str().into();
                }
            }
            v
        })
        .collect();
    let t = &o.row.template;
    Ok(json!({"id": o.row.id, "version": o.row.version, "classification": o.item.classification, "language": o.row.language,
        "template": {"name": t["name"], "header_fields": t["header_fields"], "opening": t["opening"], "closing": t["closing"]},
        "header": content.header, "blocks": blocks, "suggested_name": name, "signed": signed}))
}
/// A witness is not told what happened to the text in the meantime.
fn outdated(ctx: &Ctx, e: AppError) -> AppError {
    if ctx.handover.is_some() && ["version_conflict", "wrong_status", "statement_locked"].contains(&e.code) {
        return AppError::conflict(
            "version_conflict",
            "This is no longer the text that was handed over. Please give the device back to the officer.",
        );
    }
    if ctx.handover.is_some() && e.code == "already_signed" {
        return handover::already_signed();
    }
    if ctx.handover.is_some() && e.code == "signer_not_needed" {
        return AppError::conflict("signer_not_needed", "This signature is not needed. Please give the device back to the officer.");
    }
    if ctx.handover.is_some() && ["speaker_unconfirmed", record::DIFFERS].contains(&e.code) {
        return AppError::conflict(e.code, "This text cannot be signed yet. Please give the device back to the officer.");
    }
    e
}
async fn signing(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Operator, SIGNABLE).await.map_err(|e| outdated(&ctx, e))?;
    let version = ctx.handover.as_ref().map_or(o.row.version, |h| h.version);
    let signed = ctx.handover.as_ref().is_some_and(|h| h.signed);
    let (content, _, _) = o.seen(&mut tx, version).await.map_err(|e| outdated(&ctx, e))?;
    if !signed {
        require_confirmed(&mut tx, &o.item, &o.row, &content).await.map_err(|e| outdated(&ctx, e))?;
    }
    let v = signing_value(&mut tx, &ctx, &o, signed).await?;
    viewed(&mut tx, &ctx, &o.item, "item.statement_view");
    tx.commit().await?;
    Ok(Json(v))
}

async fn sign(ctx: Ctx, Id(id): Id, Body(b): Body<Sign>) -> Result<Json<Value>> {
    let session = ctx.session_id.ok_or_else(|| AppError::forbidden("API keys cannot do this."))?;
    if ctx.handover.as_ref().is_some_and(|h| b.expected_version != h.version || b.signer_role != h.role) {
        return Err(handover::refused());
    }
    if !["witness", "officer", "interpreter"].contains(&b.signer_role.as_str()) || !["drawn", "thumbprint"].contains(&b.method.as_str()) {
        return Err(AppError::invalid("Unknown signer role or method."));
    }
    let name = require_text(&b.signer_name, "The signer's name", 120)?;
    let consent = require_text(&b.consent_text, "The text agreed to", 2000)?;
    let image = base64::engine::general_purpose::STANDARD.decode(&b.image_png_base64).unwrap_or_default();
    // Decoding takes a moment, which other requests should not wait for.
    let (image, seen) = tokio::task::spawn_blocking(move || {
        let seen = content::picture::check(&image);
        (image, seen)
    })
    .await
    .map_err(anyhow::Error::from)?;
    seen?;
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Operator, SIGNABLE).await.map_err(|e| outdated(&ctx, e))?;
    let (content, sha, _) = o.seen(&mut tx, b.expected_version).await.map_err(|e| outdated(&ctx, e))?;
    require_confirmed(&mut tx, &o.item, &o.row, &content).await.map_err(|e| outdated(&ctx, e))?;
    require_needed(&mut tx, id, &b.signer_role).await.map_err(|e| outdated(&ctx, e))?;
    let handed_over = ctx.handover.is_some();
    if !handed_over && b.signer_role != "officer" {
        return Err(handover::needed(&b.signer_role));
    }
    require_unsigned(&mut tx, &o, &b.signer_role).await.map_err(|e| outdated(&ctx, e))?;
    records::require_sound(&mut tx, &ctx.state, &o.item).await.map_err(|e| outdated(&ctx, e))?;
    let row = Uuid::new_v4();
    let detail = o.key.seal_json(
        "signatures",
        "detail",
        row,
        &json!({"signer_name": name, "consent_text": consent, "image_png_base64": b.image_png_base64}),
    )?;
    sqlx::query(
        "INSERT INTO signatures (id, statement_id, department_id, item_id, version, content_sha256, signer_role, method, detail_sealed, recorded_by, handed_over)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(row)
    .bind(id)
    .bind(o.row.department_id)
    .bind(o.row.item_id)
    .bind(o.row.version)
    .bind(&sha)
    .bind(&b.signer_role)
    .bind(&b.method)
    .bind(detail)
    .bind(ctx.user_id())
    .bind(handed_over)
    .execute(&mut *tx)
    .await?;
    set_status(&mut tx, id, "signed").await?;
    let detail = json!({"signature_id": row, "signer_role": b.signer_role, "method": b.method, "content_sha256": sha,
        "image_sha256": sha256_hex(&image), "handed_over": handed_over});
    if !handed_over {
        return done(tx, &ctx, o, "statement.signed", detail).await;
    }
    handover::signed(&mut tx, session).await?;
    let v = signing_value(&mut tx, &ctx, &o, true).await?;
    let _ = done(tx, &ctx, o, "statement.signed", detail).await?;
    Ok(Json(v))
}
