//! Department terms and their translations. They are added to prompts by the API.

use crate::api::{Api, doc};
use crate::authz::{Classification, Role};
use crate::crypto::place;
use crate::ctx::Ctx;
use crate::error::{AppError, Result};
use crate::keys;
use crate::util::{Body, Id, Page, Q, check_language, require_text};
use axum::Json;
use axum::http::StatusCode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Glossary";
    api.get(
        "/glossary",
        list,
        doc(T, "Terms of a department, for people with a role in it").query::<ListQuery>().ok("{items: [GlossaryTerm], next: string?}"),
    );
    api.post(
        "/glossary",
        add,
        doc(T, "Add a term")
            .body::<NewTerm>()
            .ok("GlossaryTerm")
            .note("A term goes with a request to a model only when an item of the same classification could be sent."),
    );
    api.delete("/glossary/{id}", remove, doc(T, "Remove a term"));
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    department_id: Uuid,
    cursor: Option<String>,
    limit: Option<i64>,
}
async fn list(ctx: Ctx, Q(q): Q<ListQuery>) -> Result<Json<Value>> {
    ctx.access.require_department(q.department_id, Role::Viewer)?;
    let page = Page::new(q.cursor.as_deref(), q.limit)?;
    let mut tx = ctx.tx().await?;
    let key = keys::department(&mut tx, &ctx.state, q.department_id).await?;
    type Row = (Uuid, OffsetDateTime, String, Vec<u8>, Vec<u8>, Option<Vec<u8>>, String);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, created_at, language, term_sealed, translations_sealed, note_sealed, classification FROM glossary_terms
         WHERE department_id = $1 AND (created_at, id) < ($2, $3) ORDER BY created_at DESC, id DESC LIMIT $4",
    )
    .bind(q.department_id)
    .bind(page.before)
    .bind(page.before_id)
    .bind(page.limit)
    .fetch_all(&mut *tx)
    .await?;
    let next = page.next(&rows.iter().map(|r| (r.1, r.0)).collect::<Vec<_>>());
    let items = rows
        .into_iter()
        .map(|(id, _, language, term, translations, note, classification)| {
            let row = id.to_string();
            Ok(json!({"id": id, "department_id": q.department_id, "language": language, "classification": classification, "term": key.open_str(place("glossary_terms", "term", &row, None), &term)?,
                "translations": key.open_json::<Value>(place("glossary_terms", "translations", &row, None), &translations)?,
                "note": key.open_opt(place("glossary_terms", "note", &row, None), note.as_deref())?}))
        })
        .collect::<Result<Vec<_>>>()?;
    if ctx.state.first_view(ctx.user_id(), format!("glossary.viewed:{}", q.department_id)) {
        tx.audit(Some(q.department_id), "glossary.viewed", ("department", q.department_id), json!({}));
    }
    tx.commit().await?;
    Ok(Json(json!({"items": items, "next": next})))
}

#[derive(Deserialize, JsonSchema)]
struct NewTerm {
    department_id: Uuid,
    term: String,
    language: String,
    #[serde(default)]
    translations: BTreeMap<String, String>,
    note: Option<String>,
    /// "internal" when left out.
    classification: Option<Classification>,
}
async fn add(ctx: Ctx, Body(b): Body<NewTerm>) -> Result<Json<Value>> {
    ctx.access.require_department(b.department_id, Role::Operator)?;
    let term = require_text(&b.term, "The term", 200)?;
    let language = check_language(&b.language)?;
    let mut translations = BTreeMap::new();
    for (code, text) in b.translations.iter().filter(|(_, t)| !t.trim().is_empty()).take(20) {
        translations.insert(check_language(code)?, require_text(text, "A translation", 200)?);
    }
    let note = b.note.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(|n| require_text(n, "The note", 500)).transpose()?;
    let classification = b.classification.unwrap_or(Classification::Internal);
    let mut tx = ctx.tx().await?;
    let key = keys::department(&mut tx, &ctx.state, b.department_id).await?;
    let id = Uuid::new_v4();
    let row = id.to_string();
    sqlx::query(
        "INSERT INTO glossary_terms (id, department_id, language, term_sealed, translations_sealed, note_sealed, created_by, classification) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(id)
    .bind(b.department_id)
    .bind(&language)
    .bind(key.seal_str(place("glossary_terms", "term", &row, None), &term)?)
    .bind(key.seal_json(place("glossary_terms", "translations", &row, None), &translations)?)
    .bind(note.as_ref().map(|n| key.seal_str(place("glossary_terms", "note", &row, None), n)).transpose()?)
    .bind(ctx.user_id())
    .bind(classification.as_str())
    .execute(&mut *tx)
    .await?;
    tx.audit(
        Some(b.department_id),
        "glossary.added",
        ("glossary_term", id),
        json!({"language": language, "classification": classification}),
    );
    tx.commit().await?;
    Ok(Json(
        json!({"id": id, "department_id": b.department_id, "term": term, "language": language, "translations": translations, "note": note, "classification": classification}),
    ))
}

async fn remove(ctx: Ctx, Id(id): Id) -> Result<StatusCode> {
    let mut tx = ctx.tx().await?;
    let department: Option<Uuid> =
        sqlx::query_scalar("SELECT department_id FROM glossary_terms WHERE id = $1").bind(id).fetch_optional(&mut *tx).await?;
    let department = department.ok_or_else(AppError::not_found)?;
    ctx.access.require_department(department, Role::Operator)?;
    sqlx::query("DELETE FROM glossary_terms WHERE id = $1").bind(id).execute(&mut *tx).await?;
    tx.audit(Some(department), "glossary.removed", ("glossary_term", id), json!({}));
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
