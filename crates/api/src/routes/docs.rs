//! The documentation, inside the program: it works without a network and always fits the version. For whoever is signed in.
//! See CONTRACT section 41, also for what is left out and why.

use crate::api::{Api, doc};
use crate::ctx::Ctx;
use crate::error::{AppError, Result};
use axum::Json;
use axum::extract::Path;
use serde_json::{Value, json};

struct Text {
    id: &'static str,
    title: &'static str,
    audience: &'static str,
    text: &'static str,
}
const TEXTS: [Text; 4] = [
    Text {
        id: "pilot",
        title: "Guide for the pilot",
        audience: "For officers and those who look after them",
        text: include_str!("../../../../docs/PILOT.md"),
    },
    Text {
        id: "operation",
        title: "Installation and operation",
        audience: "For those who run the server",
        text: include_str!("../../../../docs/OPERATIONS.md"),
    },
    Text {
        id: "developers",
        title: "Guide for developers",
        audience: "For those who change Echoes",
        text: include_str!("../../../../docs/DEVELOPMENT.md"),
    },
    Text {
        id: "contract",
        title: "Contract of the API",
        audience: "For those who connect other systems, and for developers",
        text: include_str!("../../../../docs/CONTRACT.md"),
    },
];

pub fn routes(api: &mut Api) {
    const T: &str = "Documentation";
    api.get("/docs", list, doc(T, "The documents of this version").ok("{items: [{id: string, title: string, audience: string}]}"));
    api.get(
        "/docs/{id}",
        read,
        doc(T, "One document").ok("{id: string, title: string, audience: string, text: string}").note("text is Markdown, in English."),
    );
}

async fn list(_: Ctx) -> Json<Value> {
    let items: Vec<Value> = TEXTS.iter().map(|t| json!({"id": t.id, "title": t.title, "audience": t.audience})).collect();
    Json(json!({"items": items}))
}
async fn read(_: Ctx, Path(id): Path<String>) -> Result<Json<Value>> {
    let t = TEXTS.iter().find(|t| t.id == id).ok_or_else(AppError::not_found)?;
    Ok(Json(json!({"id": t.id, "title": t.title, "audience": t.audience, "text": t.text})))
}
