//! What a file was made from, part by part, so that Echoes can tell later which of it has changed since. Only digests are
//! kept, keyed with the key of the item. Nothing is made again because of them.

use super::{ItemKey, capture, certificates, renditions, speakers, statements, title, warnings};
use crate::authz::{ItemRow, Role};
use crate::crypto::{canonical, place};
use crate::error::{AppError, Result};
use crate::jobs::{JobRow, contexts};
use crate::state::AppState;
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;

pub const TRANSCRIPT: &str = "transcript";
pub const CORRECTIONS: &str = "corrections";
pub const SPEAKERS: &str = "speakers";
/// Who speaks which part, without their names: a model is not told those.
const TURNS: &str = "turns";

/// One part. The subject is the rendition, the statement or the language that it is about, or empty for all of the item.
type Part = (&'static str, String);

fn whole(names: &[&'static str]) -> Vec<Part> {
    names.iter().map(|n| (*n, String::new())).collect()
}

/// The parts of an item as they are now. Each is read once, however many files are compared with it.
pub struct Now<'a> {
    state: &'a AppState,
    item: ItemRow,
    /// None once the item has been disposed of.
    key: Option<ItemKey>,
    read: HashMap<Part, Value>,
}
impl<'a> Now<'a> {
    pub async fn new(conn: &mut PgConnection, state: &'a AppState, item: &ItemRow) -> Result<Self> {
        let key = match item.wrapped_key.is_some() {
            true => Some(ItemKey::load(conn, state, item).await?),
            false => None,
        };
        Ok(Self { state, item: item.clone(), key, read: HashMap::new() })
    }

    async fn parts(&self, conn: &mut PgConnection, job: &JobRow) -> Result<Vec<Part>> {
        let given = |name: &str| job.params[name].as_str().map(str::to_owned);
        if matches!(job.kind.as_str(), "translate" | "summary" | "extraction") {
            return Ok(vec![(TRANSCRIPT, String::new()), (SPEAKERS, TURNS.into())]);
        }
        if job.kind == "translate_file" {
            let language: Option<String> =
                sqlx::query_scalar("SELECT language FROM renditions WHERE id = $1").bind(job.target_id).fetch_optional(conn).await?;
            let language = language.unwrap_or_default();
            let mut parts = whole(&[TRANSCRIPT, "notices"]);
            parts.extend([(SPEAKERS, TURNS.into()), ("translation", language.clone()), (CORRECTIONS, language)]);
            return Ok(parts);
        }
        Ok(match job.params["format"].as_str().unwrap_or("") {
            "disposal_certificate" => whole(&["disposal"]),
            "section90a_pdf" => whole(&[TRANSCRIPT, "particulars", "notices", "certification", "evidence"]),
            "evidence_pack" => {
                let mut parts = whole(&[TRANSCRIPT, SPEAKERS, "particulars", "notices", "certification"]);
                parts.extend(whole(&["translation", CORRECTIONS, "statement", "evidence"]));
                if sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT FROM picture_sets WHERE item_id=$1)")
                    .bind(self.item.id)
                    .fetch_one(&mut *conn)
                    .await?
                {
                    parts.push(("pictures", String::new()));
                }
                parts
            }
            "statement_pdf" => {
                let mut parts = whole(&["particulars", "notices"]);
                if let Some(s) = given("statement_id") {
                    // Only the places that it cites.
                    parts.extend([("statement", s.clone()), (TRANSCRIPT, s)]);
                }
                parts
            }
            _ => {
                let mut parts = whole(&[TRANSCRIPT, SPEAKERS, "particulars", "notices", "certification"]);
                parts.extend(given("rendition_id").map(|r| (CORRECTIONS, r)));
                parts
            }
        })
    }

    async fn part(&mut self, conn: &mut PgConnection, part: Part) -> Value {
        if let Some(v) = self.read.get(&part) {
            return v.clone();
        }
        // What cannot be read is null, which counts as changed. A damaged record must not stop a pack.
        let found = match self.value(conn, part.0, &part.1).await {
            Ok(v) => self.digest(part.0, v),
            Err(e) => {
                tracing::warn!(item = %self.item.id, part = part.0, cause = ?e.source, "could not read what a file was made from");
                Value::Null
            }
        };
        self.read.insert(part, found.clone());
        found
    }
    fn digest(&self, name: &str, mut v: Value) -> Value {
        without_names(&mut v);
        match &self.key {
            Some(key) => key.digest(&format!("made-from:{name}:{}", canonical(&v))).into(),
            // Of a disposed item only the state of its files is compared.
            None => v,
        }
    }

    async fn value(&self, conn: &mut PgConnection, name: &str, subject: &str) -> Result<Value> {
        let item = &self.item;
        if name == "disposal" {
            return Ok(crate::blob::removed(conn, self.state, item.department_id, item.id).await?.into());
        }
        let key = self.key.as_ref().ok_or_else(AppError::not_found)?;
        Ok(match name {
            TRANSCRIPT if subject.is_empty() => json!([item.generation, item.words_version]),
            TRANSCRIPT => self.cited(conn, key, subject).await?,
            SPEAKERS if subject == TURNS => json!([item.speakers_version]),
            SPEAKERS => json!([item.speakers_version, speakers(conn, key).await?]),
            "particulars" => self.particulars(conn, key).await?,
            "notices" => warnings::of(conn, key, None).await?.into(),
            "certification" => {
                let c = certificates::current(conn, key).await?;
                json!([item.certified_at.map(crate::util::text), c["id"], c["note"], c["open_marks"]])
            }
            "translation" => {
                let ids: Vec<Uuid> = sqlx::query_scalar(
                    "SELECT id FROM renditions WHERE item_id = $1 AND status = 'done' AND kind = 'translation' AND ($2 = '' OR language = $2)
                     ORDER BY created_at DESC, id LIMIT CASE WHEN $2 = '' THEN NULL ELSE 1 END",
                )
                .bind(item.id)
                .bind(subject)
                .fetch_all(conn)
                .await?;
                json!(ids)
            }
            CORRECTIONS => match subject.parse::<Uuid>() {
                Ok(rendition) => renditions::corrected(conn, key, Some(rendition)).await?,
                Err(_) if subject.is_empty() => renditions::corrected(conn, key, None).await?,
                Err(_) => {
                    let lines = renditions::latest_lines(conn, key, item, subject).await?;
                    lines
                        .iter()
                        .filter(|l| l["edited"] == true)
                        .map(|l| json!([l["segment_id"], l["text"], l["source_revision"]]))
                        .collect()
                }
            },
            "statement" => {
                let rows: Vec<statements::StatementRow> =
                    sqlx::query_as("SELECT * FROM statements WHERE item_id = $1 AND ($2 = '' OR id::text = $2) ORDER BY created_at, id")
                        .bind(item.id)
                        .bind(subject)
                        .fetch_all(&mut *conn)
                        .await?;
                let mut all = vec![];
                for s in &rows {
                    all.push(statement(&statements::value(&mut *conn, self.state, key, item, Role::Viewer, s, None).await?));
                }
                all.into()
            }
            "pictures" => {
                sqlx::query_scalar(
                    "SELECT jsonb_build_array(s.id, (SELECT count(*) FROM picture_revisions r
                    JOIN pictures p ON r.picture_id=p.id WHERE p.set_id=s.id))
                 FROM picture_sets s WHERE item_id=$1 ORDER BY finished_at DESC LIMIT 1",
                )
                .bind(item.id)
                .fetch_one(conn)
                .await?
            }
            "evidence" => contexts::calls(conn, item.id).await?,
            other => return Err(anyhow::anyhow!("no part of a file is called {other}").into()),
        })
    }
    /// Where the parts of the recording stand that a statement names, as its paper prints them.
    async fn cited(&self, conn: &mut PgConnection, key: &ItemKey, statement: &str) -> Result<Value> {
        let id: Uuid = statement.parse().map_err(|_| AppError::not_found())?;
        let s = statements::row(&mut *conn, id, false).await?;
        let content = statements::content(&mut *conn, key, id, s.version).await?.0;
        let ids: Vec<Uuid> = content.blocks.iter().flat_map(|b| b.segment_ids.iter().copied()).collect();
        type Place = (Uuid, Option<i64>, Option<i64>, Option<String>, bool);
        let places: Vec<Place> = sqlx::query_as(
            "SELECT id, start_ms, end_ms, locator, coalesce(before = ANY($3), false) FROM
               (SELECT *, lag(id) OVER (ORDER BY idx, id) AS before FROM segments WHERE item_id = $1 AND generation = $2 AND merged_into IS NULL) s
             WHERE id = ANY($3) ORDER BY idx, id",
        )
        .bind(self.item.id)
        .bind(self.item.generation)
        .bind(ids)
        .fetch_all(conn)
        .await?;
        Ok(json!(places))
    }
    async fn particulars(&self, conn: &mut PgConnection, key: &ItemKey) -> Result<Value> {
        let item = &self.item;
        let (workspace, department): (Vec<u8>, String) =
            sqlx::query_as("SELECT w.name_sealed, d.name FROM workspaces w JOIN departments d ON d.id = w.department_id WHERE w.id = $1")
                .bind(item.workspace_id)
                .fetch_one(&mut *conn)
                .await?;
        let parent = crate::keys::department(&mut *conn, self.state, item.department_id).await?;
        let workspace = parent.open_str(place("workspaces", "name", &item.workspace_id.to_string(), None), &workspace)?;
        let organisation = crate::auth::organisation(&mut *conn).await?;
        let capture = capture::of(conn, self.state, item.id).await?;
        Ok(json!([title(Some(key), item)?, super::filename(key, item)?, item.classification, workspace, department, organisation, capture]))
    }

    /// Notes with a job what its file is made from. The caller holds the item.
    pub async fn note(&mut self, conn: &mut PgConnection, job: &JobRow) -> Result<()> {
        let mut found = Map::new();
        for part in self.parts(&mut *conn, job).await? {
            let name = part.0.to_owned();
            found.insert(name, self.part(&mut *conn, part).await);
        }
        sqlx::query("UPDATE jobs SET made_from = $2 WHERE id = $1").bind(job.id).bind(Value::Object(found)).execute(conn).await?;
        Ok(())
    }

    /// The parts that are no longer what the file of this job was made from. None for a file from before they were noted.
    pub async fn differs(&mut self, conn: &mut PgConnection, job: &JobRow) -> Result<Option<Vec<&'static str>>> {
        let Some(noted) = &job.made_from else { return Ok(None) };
        let mut out = vec![];
        for part in self.parts(&mut *conn, job).await? {
            let name = part.0;
            let now = self.part(&mut *conn, part).await;
            if now.is_null() || noted[name] != now {
                out.push(name);
            }
        }
        Ok(Some(out))
    }
}

/// People count by their ids: an account that gets another name makes no paper old.
fn without_names(v: &mut Value) {
    match v {
        Value::Object(o) if o.len() == 2 && o.contains_key("id") && o.contains_key("name") => *v = o["id"].take(),
        Value::Object(o) => o.values_mut().for_each(without_names),
        Value::Array(list) => list.iter_mut().for_each(without_names),
        _ => {}
    }
}

/// What the paper of a statement prints of it. Named one by one, so that a new field of the API does not make every paper old.
fn statement(v: &Value) -> Value {
    let status = ["id", "status", "version", "content_sha256", "language", "template", "supplementary_to", "locked_at", "lock_valid"];
    let acts = ["readback", "signatures", "sent_back", "returned_reason"];
    let traces =
        ["interpreter_dropped", "marks_removed", "speaker_named", "signed_without_handover", "other_unlocked", "other_unlocked_at_lock"];
    let unknown: Vec<&Value> = v["blocks"].as_array().into_iter().flatten().map(|b| &b["speaker_unknown"]).collect();
    json!([status.map(|f| &v[f]), acts.map(|f| &v[f]), traces.map(|f| &v[f]), unknown])
}
