//! Reading and writing sealed content, and the JSON the API returns for it. Everything here expects
//! that the caller has already been allowed in by `authz`.

pub mod capture;
pub mod certificates;
pub mod machine;
pub mod made_from;
pub mod picture;
pub mod readings;
pub mod renditions;
pub mod returns;
pub mod search;
pub mod seen;
pub mod segments;
pub mod signers;
pub mod signoff;
pub mod statements;
pub mod traces;
pub mod unnamed;
pub mod warnings;

use crate::authz::{Access, ItemRow, Role};
use crate::crypto::{DataKey, place};
use crate::error::{AppError, Result};
use crate::state::AppState;
use crate::util::{People, error_value, text, text_opt};
use crate::{jobs, keys};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use signoff::Work;
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;

/// The key of one item. Seals values bound to that item, a table, a column and a row.
#[derive(Clone)]
pub struct ItemKey {
    pub item: Uuid,
    pub key: DataKey,
}
impl ItemKey {
    pub async fn load(conn: &mut PgConnection, state: &AppState, row: &ItemRow) -> Result<Self> {
        Self::by_id(conn, state, row.department_id, row.id).await
    }
    pub async fn by_id(conn: &mut PgConnection, state: &AppState, department: Uuid, item: Uuid) -> Result<Self> {
        Ok(Self { item, key: keys::item(conn, state, department, item).await? })
    }
    pub fn seal(&self, table: &str, column: &str, row: impl ToString, text: &str) -> Result<Vec<u8>> {
        self.key.seal_str(place(table, column, &row.to_string(), Some(self.item)), text)
    }
    pub fn open(&self, table: &str, column: &str, row: impl ToString, sealed: &Option<Vec<u8>>) -> Result<Option<String>> {
        self.key.open_opt(place(table, column, &row.to_string(), Some(self.item)), sealed.as_deref())
    }
    pub fn seal_json(&self, table: &str, column: &str, row: impl ToString, value: &impl Serialize) -> Result<Vec<u8>> {
        self.key.seal_json(place(table, column, &row.to_string(), Some(self.item)), value)
    }
    pub fn open_json<T: DeserializeOwned>(&self, table: &str, column: &str, row: impl ToString, sealed: &[u8]) -> Result<T> {
        self.key.open_json(place(table, column, &row.to_string(), Some(self.item)), sealed)
    }
}

const RECORDS: &str = "echoes:v1:records";
impl ItemKey {
    /// A hash of a text for the audit log. It is keyed, because a name or a short answer could be guessed from a plain one,
    /// and it means nothing any more once the item's key is destroyed.
    pub fn digest(&self, text: &str) -> String {
        self.key.derive("echoes:v1:audit").mac(text.as_bytes())
    }
    /// For the marks of the item's records. A pack gives this key away, so it is good for nothing else.
    pub fn record_mac(&self, text: &str) -> String {
        self.key.derive(RECORDS).mac(text.as_bytes())
    }
    pub fn record_key(&self) -> String {
        self.key.derive(RECORDS).hex()
    }
}

/// Unwraps item keys of several departments, reading each department key once.
pub struct Keyring<'a> {
    state: &'a AppState,
    departments: HashMap<Uuid, DataKey>,
}
impl<'a> Keyring<'a> {
    pub fn new(state: &'a AppState) -> Self {
        Self { state, departments: HashMap::new() }
    }
    pub async fn department(&mut self, conn: &mut PgConnection, id: Uuid) -> Result<DataKey> {
        if let Some(key) = self.departments.get(&id) {
            return Ok(key.clone());
        }
        let key = keys::department(conn, self.state, id).await?;
        self.departments.insert(id, key.clone());
        Ok(key)
    }
    /// None when the item has been disposed of.
    pub async fn item(&mut self, conn: &mut PgConnection, row: &ItemRow) -> Result<Option<ItemKey>> {
        let Some(wrapped) = &row.wrapped_key else {
            return Ok(None);
        };
        let parent = self.department(conn, row.department_id).await?;
        Ok(Some(ItemKey { item: row.id, key: keys::unwrap_item(&parent, row.id, wrapped)? }))
    }
}

/// Title for people. Disposed items have none left.
pub fn title(key: Option<&ItemKey>, row: &ItemRow) -> Result<String> {
    Ok(match key {
        Some(k) => k.open("items", "title", row.id, &row.title_sealed)?.unwrap_or_default(),
        None => "Disposed item".into(),
    })
}
pub fn filename(key: &ItemKey, row: &ItemRow) -> Result<String> {
    Ok(key.open("items", "filename", row.id, &row.filename_sealed)?.unwrap_or_default())
}

type Stage = (Uuid, String, Option<String>, f32);
async fn stages(conn: &mut PgConnection, items: &[Uuid]) -> Result<HashMap<Uuid, (String, f32)>> {
    let rows: Vec<Stage> = sqlx::query_as(
        "SELECT DISTINCT ON (item_id) item_id, status, stage, progress FROM jobs
         WHERE item_id = ANY($1) AND kind LIKE 'ingest%' ORDER BY item_id, created_at DESC",
    )
    .bind(items)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, status, stage, progress)| match status.as_str() {
            "queued" => Some((id, ("queued".to_owned(), 0.0))),
            "running" => Some((id, (stage.unwrap_or_else(|| "queued".into()), progress))),
            _ => None,
        })
        .collect())
}

/// Item summaries, in the order given.
pub async fn summaries(conn: &mut PgConnection, state: &AppState, rows: &[ItemRow]) -> Result<Vec<Value>> {
    let people = People::load(&mut *conn, rows.iter().flat_map(|r| [Some(r.created_by), r.certified_by])).await?;
    let stages = stages(&mut *conn, &rows.iter().map(|r| r.id).collect::<Vec<_>>()).await?;
    let open = warnings::open(&mut *conn, &rows.iter().map(|r| r.id).collect::<Vec<_>>()).await?;
    let batches: Vec<(Uuid, Uuid)> = sqlx::query_as("SELECT item_id, batch_id FROM batch_files WHERE item_id = ANY($1)")
        .bind(rows.iter().map(|r| r.id).collect::<Vec<_>>())
        .fetch_all(&mut *conn)
        .await?;
    let batches: HashMap<Uuid, Uuid> = batches.into_iter().collect();
    let mut ring = Keyring::new(state);
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let key = ring.item(&mut *conn, r).await?;
        let working = matches!(r.status.as_str(), "uploaded" | "processing");
        let stage =
            stages.get(&r.id).cloned().or_else(|| (r.status == "uploaded").then(|| ("checking".to_owned(), 0.0))).filter(|_| working);
        out.push(json!({
            "id": r.id, "workspace_id": r.workspace_id, "department_id": r.department_id, "title": title(key.as_ref(), r)?,
            "kind": r.kind, "status": r.status, "stage": stage.as_ref().map(|s| &s.0), "progress": stage.as_ref().map(|s| s.1),
            "error": error_value(&r.error_code, &r.error_message), "classification": r.classification, "duration_ms": r.duration_ms,
            "size": r.size, "language_hints": r.language_hints, "languages_detected": r.languages_detected, "restricted": r.restricted,
            "legal_hold": r.legal_hold, "retention_until": text_opt(r.retention_until), "created_by": people.get(Some(r.created_by)),
            "created_at": text(r.created_at), "certified_at": text_opt(r.certified_at), "certified_by": people.get(r.certified_by),
            "open_warnings": open.get(&r.id).copied().unwrap_or(0), "batch_id": batches.get(&r.id),
        }));
    }
    Ok(out)
}

pub async fn summary(conn: &mut PgConnection, state: &AppState, row: &ItemRow) -> Result<Value> {
    summaries(conn, state, std::slice::from_ref(row)).await?.pop().ok_or_else(AppError::not_found)
}

pub async fn speakers(conn: &mut PgConnection, key: &ItemKey) -> Result<Vec<Value>> {
    let rows: Vec<(String, Option<Vec<u8>>, Option<String>)> =
        sqlx::query_as("SELECT label, name_sealed, role FROM speakers WHERE item_id = $1 ORDER BY label")
            .bind(key.item)
            .fetch_all(conn)
            .await?;
    rows.into_iter()
        .map(|(label, name, role)| {
            let name = key.open("speakers", "name", format!("{}:{label}", key.item), &name)?;
            Ok(json!({"label": label, "name": name, "role": role}))
        })
        .collect()
}

/// The speakers as a page gets them, each with the number that a request about him has to name.
fn numbered(mut speakers: Vec<Value>, numbers: &HashMap<String, i32>) -> Vec<Value> {
    for s in &mut speakers {
        s["revision"] = json!(s["label"].as_str().and_then(|l| numbers.get(l)));
    }
    speakers
}

/// Everything GET /items/{id} returns.
pub async fn detail(conn: &mut PgConnection, state: &AppState, row: &ItemRow, role: Role, access: &Access) -> Result<Value> {
    let mut v = summary(&mut *conn, state, row).await?;
    let settings = crate::settings::department(&mut *conn, row.department_id).await?;
    let people = People::load(&mut *conn, [row.last_edited_by]).await?;
    let acl: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT u.id, u.display_name FROM item_acl a JOIN users u ON u.id = a.user_id WHERE a.item_id = $1 ORDER BY u.display_name",
    )
    .bind(row.id)
    .fetch_all(&mut *conn)
    .await?;
    let worked = certificates::worked_on(&mut *conn, row, access.user_id).await?;
    let certifiers = signoff::shown(&mut *conn, access, role, row, Work::Transcript, row.status == "needs_review").await?;
    let disposal = match crate::records::disposal(&mut *conn, state, row).await? {
        Some((certificate, signature, problems)) => {
            let removed = crate::blob::removed(&mut *conn, state, row.department_id, row.id).await?;
            json!({"certificate": certificate, "signature": signature, "files_removed": removed, "valid": problems.is_empty(), "problems": problems})
        }
        None => Value::Null,
    };
    let mut now = made_from::Now::new(&mut *conn, state, row).await?;
    let (filename, speakers, renditions, statements, warnings, certificate, capture) = if row.wrapped_key.is_some() {
        let key = ItemKey::load(&mut *conn, state, row).await?;
        let mut warnings = warnings::by_subject(&mut *conn, &key).await?;
        (
            filename(&key, row)?,
            numbered(speakers(&mut *conn, &key).await?, &seen::speakers(&mut *conn, row.id).await?),
            renditions::summaries(&mut *conn, row, &mut now, &mut warnings).await?,
            statements::summaries(&mut *conn, &key).await?,
            warnings.remove(&None).unwrap_or_default(),
            certificates::current(&mut *conn, &key).await?,
            capture::of(&mut *conn, state, row.id).await?,
        )
    } else {
        Default::default()
    };
    let certification = certificate.is_object().then(
        || json!({"id": certificate["id"], "note": certificate["note"], "open_marks": certificate["open_marks"], "self_certified": certificate["self_certified"]}),
    );
    let state_now = seen::state(&mut *conn, row.id).await?;
    let (jobs, jobs_total) = jobs::for_item(conn, state, &mut now, row.id).await?;
    let extra = json!({
        "filename": filename, "mime": row.mime, "sha256": row.sha256, "options": row.options, "speakers": speakers, "renditions": renditions,
        "statements": statements, "acl": acl.into_iter().map(|(id, n)| json!({"id": id, "display_name": n})).collect::<Vec<_>>(),
        "my_role": role, "last_edited_by": people.get(row.last_edited_by), "allow_self_certify": settings.allow_self_certify,
        "transcript_version": row.transcript_version, "worked_on_by_me": worked, "certifiers": certifiers,
        "jobs": jobs, "jobs_total": jobs_total, "disposal": disposal, "warnings": warnings, "certification": certification,
        "capture": capture, "state": state_now,
    });
    if let (Some(a), Value::Object(b)) = (v.as_object_mut(), extra) {
        a.extend(b);
    }
    Ok(v)
}

/// A model call as shown next to what it produced.
pub async fn model_calls(conn: &mut PgConnection, ids: &[Uuid]) -> Result<HashMap<Uuid, Value>> {
    type Row = (Uuid, String, String, String, time::OffsetDateTime, Option<String>, Option<String>);
    let rows: Vec<Row> =
        sqlx::query_as("SELECT id, model, purpose, host, created_at, prompt_id, prompt_version FROM model_call_log WHERE id = ANY($1)")
            .bind(ids)
            .fetch_all(conn)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, model, purpose, host, at, prompt, version)| {
            (id, json!({"id": id, "model": model, "purpose": purpose, "host": host, "at": text(at), "prompt_id": prompt, "prompt_version": version}))
        })
        .collect())
}
