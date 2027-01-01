//! A person confirms a part of a statement although nobody knows who said the words behind it. See CONTRACT section 28.

use super::statements::{done, open};
use crate::api::{Api, doc};
use crate::authz::Role;
use crate::content::unnamed::Unnamed;
use crate::content::{seen, statements};
use crate::ctx::Ctx;
use crate::error::{AppError, Result};
use crate::util::{Body, Id};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes(api: &mut Api) {
    api.post(
        "/statements/{id}/confirm-speaker",
        confirm,
        doc("Statements", "Confirm a part whose speaker is not known").body::<Confirm>().ok("Statement").note(
            "One block at a time, in draft and in_review. It makes a new version. 409 speaker_already_clear when the block has no speaker_unknown.",
        ),
    );
}

#[derive(Deserialize, JsonSchema)]
struct Confirm {
    /// The version that the person has read.
    expected_version: i32,
    block_id: String,
    /// The revision of each place that the block cites, as for PUT /statements/{id}.
    seen_segments: seen::Places,
}
async fn confirm(ctx: Ctx, Id(id): Id, Body(b): Body<Confirm>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let o = open(&mut tx, &ctx, id, Role::Operator, &["draft", "in_review"]).await?;
    let (mut content, _, calls) = o.seen(&mut tx, b.expected_version).await?;
    let unnamed = Unnamed::load(&mut tx, &o.item, &o.row).await?;
    let block = content
        .blocks
        .iter_mut()
        .find(|x| x.id == b.block_id)
        .ok_or_else(|| AppError::invalid("The statement has no part with this id."))?;
    if !unnamed.open(block) {
        return Err(AppError::conflict("speaker_already_clear", "The speaker of this part is already clear."));
    }
    let cited = block.segment_ids.iter().copied().collect();
    seen::places(&mut tx, o.item.id, &b.seen_segments, &cited, &cited).await?;
    unnamed.confirm(block, ctx.user_id(), "confirmed");
    let segments = unnamed.segments(block);
    let version = o.row.version + 1;
    let why = Some("Confirmed a part whose speaker is not known");
    statements::add_version(&mut tx, &o.key, &o.row, version, &content, Some(ctx.user_id()), why, &calls).await?;
    let detail = json!({"block_id": b.block_id, "segment_ids": segments, "how": "confirmed", "kept": true});
    done(tx, &ctx, o, "statement.speaker_confirmed", detail).await
}
