//! Pictures are independent evidence. Only a completed run publishes a set.
use super::{Once, files, items::viewed, remember, replayed};
use crate::api::{Api, doc};
use crate::authz::{self, ItemRow, Role};
use crate::content::ItemKey;
use crate::ctx::Ctx;
use crate::db::{LiveEvent, Tx};
use crate::error::{AppError, Result};
use crate::jobs::{self, JobRow, NewJob};
use crate::state::AppState;
use crate::util::{Body, Id, People, require_text, text};
use crate::{blob, records, settings};
use axum::{Json, http::HeaderMap, response::Response};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

pub fn routes(api: &mut Api) {
    const T: &str = "Pictures";
    api.get(
        "/items/{id}/pictures",
        list,
        doc(T, "Latest finished picture set and reviews")
            .key("transcripts:read")
            .ok("{set_id: uuid?, tiny: int, items: [Picture], enabled: bool, running: bool, unreviewed: int}"),
    );
    api.get("/pictures/{id}/image", image, doc(T, "Clean PNG or JPEG").key("transcripts:read").file("image/png, image/jpeg"));
    api.post("/items/{id}/describe-pictures", run, doc(T, "Describe pictures in this item").idempotent().ok("{job_id: uuid}"));
    api.post("/pictures/{id}/describe", single, doc(T, "Describe one openable picture").idempotent().ok("{job_id: uuid}"));
    api.patch("/pictures/{id}", review, doc(T, "Confirm, correct or reject a description").body::<Review>().ok("{revision: int}"));
}

pub(crate) async fn running(tx: &mut Tx, item: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM jobs WHERE item_id=$1 AND kind='describe_pictures' AND status IN ('queued','running'))",
    )
    .bind(item)
    .fetch_one(&mut **tx)
    .await?)
}
async fn enqueue(tx: &mut Tx, row: &ItemRow, by: Option<Uuid>, asked: bool, params: Value) -> Result<Uuid> {
    let id = jobs::enqueue(
        tx,
        NewJob {
            asked,
            department: Some(row.department_id),
            item: Some(row.id),
            target: None,
            kind: "describe_pictures",
            params,
            requested_by: by,
        },
    )
    .await?;
    tx.audit(Some(row.department_id), "pictures.requested", ("item", row.id), json!({"job_id":id}));
    Ok(id)
}
pub async fn automatic(tx: &mut Tx, row: &ItemRow, by: Option<Uuid>) -> Result<()> {
    // Each successful ingest gets its own set. A previous run may still be finishing.
    enqueue(tx, row, by, false, json!({})).await?;
    Ok(())
}
async fn owner(tx: &mut Tx, id: Uuid) -> Result<Uuid> {
    sqlx::query_scalar("SELECT item_id FROM pictures WHERE id=$1").bind(id).fetch_optional(&mut **tx).await?.ok_or_else(AppError::not_found)
}
async fn run(ctx: Ctx, Id(id): Id, headers: HeaderMap) -> Result<Json<Value>> {
    request(ctx, id, headers, false).await
}
async fn single(ctx: Ctx, Id(id): Id, headers: HeaderMap) -> Result<Json<Value>> {
    request(ctx, id, headers, true).await
}
async fn request(ctx: Ctx, id: Uuid, headers: HeaderMap, one: bool) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let item = if one { owner(&mut tx, id).await? } else { id };
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, item, Role::Operator).await?;
    row.require_live()?;
    if matches!(row.kind.as_str(), "audio" | "video") || row.generation == 0 {
        return Err(AppError::invalid("Choose a processed document or image."));
    }
    let once = Once::new(&headers, "pictures", &(one, id))?;
    if let Some(job) = replayed(&mut tx, &ctx, &once).await? {
        return Ok(Json(json!({"job_id":job})));
    }
    if running(&mut tx, item).await? {
        return Err(AppError::conflict("pictures_running", "Pictures are already being described."));
    }
    // Keep the selected copy tied to the bytes that the person saw.
    let mut params = json!({});
    if one {
        let (idx, hash, sealed): (i32, Option<String>, Vec<u8>) = sqlx::query_as(
            "SELECT p.idx,b.sha256,p.detail_sealed FROM pictures p LEFT JOIN blobs b ON p.blob_id=b.id AND b.item_id=p.item_id
             WHERE p.id=$1 AND b.deleted_at IS NULL AND p.set_id=(
                SELECT id FROM picture_sets WHERE item_id=$2 ORDER BY finished_at DESC LIMIT 1)",
        )
        .bind(id)
        .bind(item)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(AppError::not_found)?;
        let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
        let detail: Value = key.open_json("pictures", "detail", id, &sealed)?;
        if hash.is_none() && !matches!(detail["reason"].as_str(), Some("page_scan" | "over_limit")) {
            return Err(AppError::not_found());
        }
        params = json!({"index":idx,"picture":id,"clean_sha256":hash,"source_sha256":row.sha256});
    }
    let job = enqueue(&mut tx, &row, Some(ctx.user_id()), true, params).await?;
    remember(&mut tx, &ctx, &once, job).await?;
    tx.commit().await?;
    Ok(Json(json!({"job_id":job})))
}

async fn image(ctx: Ctx, Id(id): Id, headers: HeaderMap) -> Result<Response> {
    let mut tx = ctx.tx().await?;
    let item = owner(&mut tx, id).await?;
    let (row, _) = authz::item(&mut tx, &ctx.access, item, Role::Viewer).await?;
    row.require_live()?;
    let blob = sqlx::query_scalar(
        "SELECT p.blob_id FROM pictures p JOIN blobs b ON b.id=p.blob_id AND b.item_id=p.item_id WHERE p.id=$1 AND b.kind='picture'",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(AppError::not_found)?;
    let handle = blob::load(&mut tx, &ctx.state, blob).await?;
    if !matches!(handle.mime.as_str(), "image/png" | "image/jpeg") {
        return Err(AppError::not_found());
    }
    viewed(&mut tx, &ctx, &row, "picture.view");
    tx.commit().await?;
    let mut response = files::send(&ctx.state, &headers, &handle, files::Show::Inline)?;
    response.headers_mut().insert("cache-control", "private, no-store".parse().unwrap());
    response.headers_mut().insert("x-content-type-options", "nosniff".parse().unwrap());
    Ok(response)
}

async fn list(ctx: Ctx, Id(id): Id) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item(&mut tx, &ctx.access, id, Role::Viewer).await?;
    row.require_live()?;
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    let mut value = current(&mut tx, &key, false).await?;
    value["enabled"] = settings::department(&mut tx, row.department_id).await?.describe_pictures.into();
    viewed(&mut tx, &ctx, &row, "pictures.view");
    tx.commit().await?;
    Ok(Json(value))
}

#[derive(sqlx::FromRow)]
struct Picture {
    id: Uuid,
    blob_id: Option<Uuid>,
    detail_sealed: Vec<u8>,
    revision: Option<i32>,
    author: Option<Uuid>,
    made_at: Option<OffsetDateTime>,
    rid: Option<Uuid>,
    body: Option<Vec<u8>>,
    first_id: Option<Uuid>,
    machine: Option<Vec<u8>>,
}
#[derive(sqlx::FromRow)]
struct Revision {
    picture_id: Uuid,
    id: Uuid,
    revision: i32,
    author: Option<Uuid>,
    made_at: OffsetDateTime,
    detail_sealed: Vec<u8>,
}
async fn revisions(tx: &mut Tx, set: Option<Uuid>) -> Result<Vec<Revision>> {
    Ok(sqlx::query_as(
        "SELECT r.* FROM picture_revisions r JOIN pictures p ON p.id=r.picture_id WHERE p.set_id=$1 ORDER BY p.idx,r.revision",
    )
    .bind(set)
    .fetch_all(&mut **tx)
    .await?)
}
pub async fn current(tx: &mut Tx, key: &ItemKey, pack: bool) -> Result<Value> {
    let set: Option<(Uuid, i32)> = sqlx::query_as("SELECT id,tiny FROM picture_sets WHERE item_id=$1 ORDER BY finished_at DESC LIMIT 1")
        .bind(key.item)
        .fetch_optional(&mut **tx)
        .await?;
    let rows: Vec<Picture> = sqlx::query_as(
        "SELECT p.*, r.id rid, r.revision, r.author, r.made_at, r.detail_sealed body, m.id first_id, m.detail_sealed machine
         FROM pictures p LEFT JOIN LATERAL (
             SELECT * FROM picture_revisions WHERE picture_id=p.id ORDER BY revision DESC LIMIT 1
         ) r ON true LEFT JOIN picture_revisions m ON m.picture_id=p.id AND m.revision=1
         WHERE p.set_id=$1 AND p.item_id=$2 ORDER BY p.idx",
    )
    .bind(set.map(|s| s.0))
    .bind(key.item)
    .fetch_all(&mut **tx)
    .await?;
    let history = if pack { vec![] } else { revisions(tx, set.map(|s| s.0)).await? };
    let people = People::load(tx, rows.iter().map(|p| p.author).chain(history.iter().map(|r| r.author))).await?;
    let mut history = history.into_iter().peekable();
    let mut items = vec![];
    let mut count = 0;
    for p in rows {
        let mut v: Value = key.open_json("pictures", "detail", p.id, &p.detail_sealed)?;
        v["id"] = json!(p.id);
        v["blob_id"] = json!(p.blob_id);
        if let (Some(id), Some(body)) = (p.rid, p.body) {
            let review: Value = key.open_json("picture_revisions", "detail", id, &body)?;
            v["state"] = review["state"].clone();
            v["revision"] = json!(p.revision);
            if v["state"] == "unreviewed" {
                count += 1;
            }
            if p.author.is_some() {
                v["by"] = people.get(p.author);
                v["at"] = json!(p.made_at.map(text));
            }
            if !pack || v["state"] == "confirmed" || v["state"] == "corrected" {
                v["title"] = review["title"].clone();
                v["description"] = review["description"].clone();
                if review["corrected"] == true {
                    v["machine"] =
                        key.open_json("picture_revisions", "detail", p.first_id.ok_or_else(invalid)?, &p.machine.ok_or_else(invalid)?)?;
                }
            }
        }
        if !pack {
            let mut chain = vec![];
            while let Some(r) = history.next_if(|r| r.picture_id == p.id) {
                // Under READ COMMITTED the second query can also see a review made after the first.
                if Some(r.revision) > p.revision {
                    continue;
                }
                let body: Value = key.open_json("picture_revisions", "detail", r.id, &r.detail_sealed)?;
                chain.push(json!({"state":body["state"],"by":people.get(r.author),"at":text(r.made_at),
                    "reason":body["reason"],"title":body["title"],"description":body["description"]}));
            }
            v["revisions"] = Value::Array(chain);
        }
        items.push(v);
    }
    Ok(json!({"set_id":set.map(|s|s.0),"tiny":set.map_or(0,|s|s.1),"items":items,"running":running(tx,key.item).await?,"unreviewed":count}))
}
async fn append(tx: &mut Tx, key: &ItemKey, department: Uuid, picture: Uuid, n: i32, by: Option<Uuid>, value: Value) -> Result<()> {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO picture_revisions(id,department_id,picture_id,revision,author,detail_sealed) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(id)
        .bind(department)
        .bind(picture)
        .bind(n)
        .bind(by)
        .bind(key.seal_json("picture_revisions", "detail", id, &value)?)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
#[derive(Deserialize, JsonSchema)]
struct Review {
    expected_revision: i32,
    state: String,
    title: Option<String>,
    description: Option<String>,
    reason: Option<String>,
}
async fn review(ctx: Ctx, Id(id): Id, Body(b): Body<Review>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let item = owner(&mut tx, id).await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, item, Role::Operator).await?;
    row.require_live()?;
    let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
    let set = current(&mut tx, &key, false).await?;
    let old = set["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == json!(id) && v["revision"] == b.expected_revision)
        .ok_or_else(|| AppError::conflict("revision_conflict", "The description changed. Read it again."))?;
    if b.reason.as_ref().is_some_and(|s| s.chars().count() > 1500) {
        return Err(AppError::invalid("Give a reason of at most 1500 characters."));
    }
    let mut value = json!({"state":b.state, "reason":b.reason, "title":old["title"],
        "description":old["description"], "corrected":!old["machine"].is_null()});
    match b.state.as_str() {
        "confirmed" => (),
        "corrected" => {
            value["title"] = require_text(&b.title.unwrap_or_default(), "Title", 120)?.into();
            value["description"] = require_text(&b.description.unwrap_or_default(), "Description", 1500)?.into();
            value["corrected"] = true.into();
        }
        "rejected" => {
            require_text(&b.reason.unwrap_or_default(), "Reason", 1500)?;
        }
        _ => return Err(AppError::invalid("Choose confirmed, corrected or rejected.")),
    }
    let n = b.expected_revision + 1;
    append(&mut tx, &key, row.department_id, id, n, Some(ctx.user_id()), value).await?;
    tx.audit(Some(row.department_id), "picture.reviewed", ("item", item), json!({"picture_id":id,"revision":n,"state":b.state}));
    tx.emit(LiveEvent::Item { id: item, by: Some(ctx.user_id()) });
    tx.commit().await?;
    Ok(Json(json!({"revision":n})))
}

fn invalid() -> AppError {
    AppError::bad("invalid_result", "Invalid picture set.")
}
pub async fn save(tx: &mut Tx, state: &AppState, job: &JobRow, result: Value) -> Result<()> {
    let row = records::hold(tx, job.item_id.ok_or_else(invalid)?).await?;
    row.require_live()?;
    let key = ItemKey::load(tx, state, &row).await?;
    let calls = jobs::calls_of(tx, job.id).await?;
    let mut keep = vec![];
    let mut entries = result["pictures"].as_array().ok_or_else(invalid)?.clone();
    let single = job.params["index"].as_u64();
    let mut chains = std::collections::HashMap::<Uuid, Vec<Revision>>::new();
    let mut carried = 0;
    if let Some(index) = single {
        // Use only the inventory here. Copy the sealed history below with its full timestamp precision.
        let mut previous = current(tx, &key, true).await?;
        let set = serde_json::from_value(previous["set_id"].clone())?;
        for r in revisions(tx, set).await? {
            chains.entry(r.picture_id).or_default().push(r);
        }
        let list = previous["items"].as_array_mut().unwrap();
        let target = list.get_mut(index as usize).ok_or_else(invalid)?;
        if target["id"] != job.params["picture"]
            || entries.len() != 1
            || entries[0]["index"] != index
            || entries[0]["places"] != target["places"]
            || entries[0]["blob_id"].is_null()
            || job.params["source_sha256"] != json!(row.sha256)
        {
            return Err(invalid());
        }
        *target = entries.remove(0);
        entries = std::mem::take(list);
    }
    let tiny: i32 = serde_json::from_value(result["tiny"].clone()).map_err(|_| invalid())?;
    sqlx::query("INSERT INTO picture_sets(id,department_id,item_id,tiny) VALUES($1,$2,$3,$4)")
        .bind(job.id)
        .bind(row.department_id)
        .bind(row.id)
        .bind(tiny)
        .execute(&mut **tx)
        .await?;
    for (index, p) in entries.iter().enumerate() {
        let copied = single.is_some_and(|i| i != index as u64);
        let id = Uuid::new_v4();
        let blob: Option<Uuid> = serde_json::from_value(p["blob_id"].clone()).map_err(|_| invalid())?;
        if p["places"].as_array().is_none_or(|a| a.is_empty() || a.iter().any(|v| !v.is_string()))
            || (p["outcome"] != "not_described" && !p["reason"].is_null())
        {
            return Err(invalid());
        }
        let mut detail = json!({"index":index, "places":p["places"], "original_sha256":p["original_sha256"],
            "clean_sha256":null, "width":p["width"], "height":p["height"], "outcome":p["outcome"],
            "reason":p["reason"], "model_call_id":p["model_call_id"]});
        if !copied && let Some(input) = p["input_sha256"].as_str() {
            let failed: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM model_call_log WHERE job_id=$1 AND input_sha256=$2 AND purpose='describe_picture'
                 AND status IN ('refused','error') ORDER BY created_at DESC LIMIT 1",
            )
            .bind(job.id)
            .bind(input)
            .fetch_optional(&mut **tx)
            .await?;
            detail["model_call_id"] = json!(failed);
        }
        if let Some(blob) = blob {
            if matches!(p["reason"].as_str(), Some("page_scan" | "over_limit")) {
                return Err(invalid());
            }
            let handle = blob::load(tx, state, blob).await?;
            if handle.kind != "picture" || !copied && handle.job_id != Some(job.id) {
                return Err(invalid());
            }
            if !copied && !job.params["clean_sha256"].is_null() && job.params["clean_sha256"] != handle.sha256 {
                return Err(invalid());
            }
            detail["clean_sha256"] = handle.sha256.into();
            detail["file"] = format!("pictures/{}.{}", index + 1, if handle.mime == "image/png" { "png" } else { "jpg" }).into();
            if !copied {
                keep.push(blob);
            }
        }
        match p["outcome"].as_str() {
            Some("described" | "decoration" | "text_only") => {
                let call: Uuid = serde_json::from_value(p["model_call_id"].clone()).map_err(|_| invalid())?;
                if blob.is_none() || !copied && !calls.contains_key(&call) {
                    return Err(invalid());
                }
            }
            Some("blank") if blob.is_some() => (),
            Some("not_described")
                if matches!(
                    p["reason"].as_str(),
                    Some("ai_off" | "policy" | "over_limit" | "unreadable_format" | "linked_only" | "repeated" | "page_scan" | "failed")
                ) => {}
            _ => return Err(invalid()),
        }
        sqlx::query("INSERT INTO pictures(id,department_id,item_id,set_id,idx,blob_id,detail_sealed) VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(id)
            .bind(row.department_id)
            .bind(row.id)
            .bind(job.id)
            .bind(index as i32)
            .bind(blob)
            .bind(key.seal_json("pictures", "detail", id, &detail)?)
            .execute(&mut **tx)
            .await?;
        if copied {
            let old: Uuid = serde_json::from_value(p["id"].clone())?;
            for r in chains.remove(&old).unwrap_or_default() {
                let body: Value = key.open_json("picture_revisions", "detail", r.id, &r.detail_sealed)?;
                let rid = Uuid::new_v4();
                sqlx::query("INSERT INTO picture_revisions(id,department_id,picture_id,revision,author,made_at,detail_sealed) VALUES($1,$2,$3,$4,$5,$6,$7)")
                    .bind(rid).bind(row.department_id).bind(id).bind(r.revision).bind(r.author).bind(r.made_at)
                    .bind(key.seal_json("picture_revisions","detail",rid,&body)?).execute(&mut **tx).await?;
                if r.author.is_some() {
                    carried += 1;
                }
            }
        } else if p["outcome"] == "described" {
            let source = p;
            let title = require_text(source["title"].as_str().unwrap_or_default(), "Title", 120)?;
            let description = require_text(source["description"].as_str().unwrap_or_default(), "Description", 1500)?;
            append(tx, &key, row.department_id, id, 1, None, json!({"state":"unreviewed","title":title,"description":description})).await?;
        }
    }
    sqlx::query("DELETE FROM picture_answers WHERE job_id=$1").bind(job.id).execute(&mut **tx).await?;
    jobs::finish(tx, job, None, &keep).await?;
    tx.audit(
        Some(row.department_id),
        "pictures.completed",
        ("item", row.id),
        json!({"job_id":job.id,"count":entries.len(),"reviews_carried":carried,"tiny":tiny}),
    );
    tx.emit(LiveEvent::Item { id: row.id, by: None });
    Ok(())
}
