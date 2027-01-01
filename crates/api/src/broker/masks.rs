//! Only the codes used in this particular request can be put back.
use super::*;
use crate::content::{self, ItemKey};
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;
use std::time::Duration;

static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[A-Z]+_[0-9]+[A-Z]*\]").unwrap());
const KINDS: [&str; 7] = ["name", "mykad", "passport", "phone", "email", "account", "plate"];
fn unavailable() -> AppError {
    let mut e =
        AppError::new(StatusCode::SERVICE_UNAVAILABLE, "protection_unavailable", "Text protection is unavailable. Echoes will try again.");
    e.retry_after = Some(15);
    e
}
#[derive(Deserialize)]
struct Reply {
    version: String,
    texts: Vec<Line>,
}
#[derive(Deserialize)]
struct Line {
    id: usize,
    spans: Vec<Span>,
}
#[derive(Deserialize)]
struct Span {
    start: usize,
    end: usize,
    kind: String,
    score: f64,
    rule: String,
}

async fn find(state: &AppState, texts: &[String]) -> Result<Reply> {
    let token = state.cfg.pii_secret.as_deref().filter(|s| !s.is_empty()).ok_or_else(unavailable)?;
    request(&state.cfg.pii_url, token, texts, Duration::from_secs(50)).await
}

async fn request(url: &str, token: &str, texts: &[String], timeout: Duration) -> Result<Reply> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| unavailable())?;
    let lines: Vec<_> = texts.iter().enumerate().map(|(id, text)| json!({"id":id,"text":text,"language":null})).collect();
    let res = client
        .post(format!("{url}/find"))
        .bearer_auth(token.trim())
        .json(&json!({"texts":lines}))
        .send()
        .await
        .map_err(|_| unavailable())?;
    if res.status() != StatusCode::OK {
        return Err(unavailable());
    }
    let reply: Reply = res.json().await.map_err(|_| unavailable())?;
    if reply.version != "0.5.0/443d26d654e0324125a96bebd8e796c14ff2efe6" || reply.texts.len() != texts.len() {
        return Err(unavailable());
    }
    Ok(reply)
}

fn walk(v: &mut Value, input: bool, f: &mut impl FnMut(&mut String)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => {
            for x in a {
                walk(x, input, f)
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                if input && x.is_string() && matches!(k.as_str(), "language" | "target_language" | "source_language" | "style" | "id") {
                    continue;
                }
                walk(x, input, f);
            }
        }
        _ => {}
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Mask {
    value: String,
    kind: String,
    number: usize,
    letter: String,
}
impl Mask {
    fn code(&self) -> String {
        let kind = if self.kind == "name" { "PERSON".into() } else { self.kind.to_uppercase() };
        format!("[{kind}_{}{}]", self.number, self.letter)
    }
}
fn related(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a == b || a.split_whitespace().any(|s| s == b) || b.split_whitespace().any(|s| s == a)
}

#[derive(Default)]
pub(super) struct Call {
    details: HashMap<String, Mask>,
    sent: HashMap<String, String>,
    lines: HashMap<String, Vec<String>>,
    pub record: Value,
}
fn codes(s: &str) -> Vec<String> {
    let mut v: Vec<_> = CODE.find_iter(s).map(|m| m.as_str().to_owned()).collect();
    v.sort();
    v
}
impl Call {
    pub fn restore(&self, v: &mut Value) -> Result<()> {
        let bad = CODE.find_iter(&v.to_string()).any(|m| !self.sent.contains_key(m.as_str()));

        if bad {
            return Err(invalid_output());
        }
        if let Some(lines) = v.get_mut("segments").and_then(Value::as_array_mut) {
            lines.retain(|l| self.lines.get(l["id"].as_str().unwrap_or("")) == Some(&codes(l["text"].as_str().unwrap_or(""))));
        }
        walk(v, false, &mut |s| *s = CODE.replace_all(s.as_str(), |c: &regex::Captures| self.sent[&c[0]].clone()).into_owned());
        Ok(())
    }
}

pub(super) fn strings(input: &mut Value) -> Vec<String> {
    let mut texts = vec![];
    walk(input, true, &mut |s| texts.push(s.clone()));
    texts
}

pub(crate) struct Findings {
    pub(super) texts: Vec<String>,
    reply: Reply,
}

pub(super) async fn examine(state: &AppState, texts: Vec<String>) -> Result<Findings> {
    if texts.is_empty() {
        find(state, &[String::new()]).await?;
    }
    let mut lines = vec![];
    let mut version = String::new();
    for batch in texts.chunks(64) {
        let reply = find(state, batch).await?;
        version = reply.version;
        let base = lines.len();
        for (i, mut line) in reply.texts.into_iter().enumerate() {
            if i != line.id {
                return Err(unavailable());
            }
            line.id += base;
            lines.push(line);
        }
    }
    let reply = Reply { version, texts: lines };
    Ok(Findings { texts, reply })
}

pub(super) async fn protect(found: &Findings, tx: &mut Tx, state: &AppState, caller: &Caller, input: &mut Value) -> Result<Call> {
    let key = ItemKey::by_id(tx, state, caller.department, caller.item).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(24,hashtext($1::text))").bind(caller.item).execute(&mut **tx).await?;
    let (mut rules, hash) = rules(tx, state, caller.department).await?;
    let edits: Vec<(Uuid, Vec<u8>)> =
        sqlx::query_as("SELECT id,detail_sealed FROM item_masks WHERE item_id=$1 AND author_id IS NOT NULL ORDER BY made_at,id")
            .bind(caller.item)
            .fetch_all(&mut **tx)
            .await?;
    for (id, data) in edits {
        let (word, kind): (String, String) = key.open_json("item_masks", "detail", id, &data)?;
        rules.never.retain(|v| v.to_lowercase() != word.to_lowercase());
        rules.always.retain(|v, _| v.to_lowercase() != word.to_lowercase());
        if kind.is_empty() {
            rules.never.push(word)
        } else {
            rules.always.insert(word, kind);
        }
    }
    let compiled = rules.patterns()?;
    let mut known = BTreeMap::new();
    let mut saved = HashMap::new();
    let rows: Vec<(Uuid, Vec<u8>)> =
        sqlx::query_as("SELECT id,detail_sealed FROM item_masks WHERE item_id=$1 AND author_id IS NULL ORDER BY made_at,id")
            .bind(caller.item)
            .fetch_all(&mut **tx)
            .await?;
    for (id, data) in rows {
        let m: Mask = key.open_json("item_masks", "detail", id, &data)?;
        known.insert(m.value.clone(), m.kind.clone());
        saved.insert((m.value.clone(), m.kind.clone()), m);
    }
    for speaker in content::speakers(tx, &key).await? {
        if let Some(s) = speaker["name"].as_str() {
            known.insert(s.to_owned(), "name".into());
        }
    }
    let reply = &found.reply;
    let mut texts = strings(input);
    if found.texts != texts {
        return Err(changed());
    }
    let mut ranges = vec![];
    for (i, (line, s)) in reply.texts.iter().zip(&texts).enumerate() {
        let mut hits = detected(s, line, i)?;
        apply_rules(&compiled, s, &mut hits);
        for (a, b, k) in &hits {
            known.insert(s[*a..*b].into(), k.clone());
        }
        ranges.push(hits);
    }
    let mut call = Call::default();
    let mut counts: BTreeMap<String, usize> = KINDS.iter().map(|k| (k.to_string(), 0)).collect();
    let mut glossary = HashMap::new();
    for t in input["glossary"].as_array().into_iter().flatten() {
        if let (Some(v), Some(target)) = (t["term"].as_str(), t["translation"].as_str()) {
            glossary.insert(v.to_lowercase(), target.to_string());
        }
    }
    for (value, kind) in known.clone() {
        if kind == "name" {
            for word in
                value.split_whitespace().filter(|w| !matches!(w.to_lowercase().as_str(), "bin" | "binti" | "a/l" | "a/p" | "s/o" | "d/o"))
            {
                known.entry(word.into()).or_insert(kind.clone());
            }
        }
    }
    let full: std::collections::BTreeSet<_> =
        known.iter().filter(|(v, k)| *k == "name" && v.contains(' ')).map(|(v, _)| v.to_lowercase()).collect();
    for (value, kind) in known {
        let han = value.chars().all(|c| ('一'..='鿿').contains(&c));
        if value.chars().count() < if han { 2 } else { 3 } {
            continue;
        }
        let pattern = Regex::new(&format!("(?i){}", regex::escape(&value))).map_err(|_| unavailable())?;
        for (s, hits) in texts.iter().zip(&mut ranges) {
            for m in pattern.find_iter(s) {
                if han || (!s[..m.start()].ends_with(char::is_alphanumeric) && !s[m.end()..].starts_with(char::is_alphanumeric)) {
                    hits.push((m.start(), m.end(), kind.clone()));
                }
            }
        }
    }
    let mut fresh = vec![];
    for (s, mut hits) in texts.iter_mut().zip(ranges) {
        apply_rules(&compiled, s, &mut hits);
        let merged = merge(hits);
        for (a, b, kind) in merged.into_iter().rev() {
            let value = s[a..b].to_string();
            let spelling = (value.clone(), kind.clone());
            if !saved.contains_key(&spelling) {
                let mut numbers = std::collections::BTreeSet::new();
                let mut max = 0;
                let mut letters = HashMap::new();

                for old in saved.values().filter(|o| o.kind == kind) {
                    max = max.max(old.number);
                    *letters.entry(old.number).or_insert(0usize) += 1;
                    if kind == "name"
                        && (old.value.eq_ignore_ascii_case(&value)
                            || (related(&old.value, &value)
                                && full.iter().filter(|v| related(v, &value) || related(v, &old.value)).count() <= 1))
                    {
                        numbers.insert(old.number);
                    }
                }
                let number = if numbers.len() == 1 { numbers.pop_first().unwrap() } else { max + 1 };
                let letter = if kind == "name" {
                    {
                        let n = letters.get(&number).copied().unwrap_or_default();
                        format!("{}{}", "Z".repeat(n / 26), (b'A' + (n % 26) as u8) as char)
                    }
                } else {
                    String::new()
                };
                let new = Mask { value: value.clone(), kind, number, letter };
                fresh.push(new.clone());
                saved.insert(spelling.clone(), new);
            }
            let m = &saved[&spelling];
            let code = m.code();
            call.details.insert(code.clone(), m.clone());
            call.sent.insert(code.clone(), glossary.get(&value.to_lowercase()).cloned().unwrap_or(value));
            if m.kind != "literal" {
                *counts.entry(m.kind.clone()).or_insert(0usize) += 1;
            }
            s.replace_range(a..b, &code);
        }
    }
    let added = !fresh.is_empty();
    for m in fresh {
        let id = Uuid::new_v4();
        let data = key.seal_json("item_masks", "detail", id, &m)?;
        sqlx::query("INSERT INTO item_masks(id,department_id,item_id,lookup,detail_sealed) VALUES($1,$2,$3,$4,$5)")
            .bind(id)
            .bind(caller.department)
            .bind(caller.item)
            .bind(key.key.derive("mask").mac(&serde_json::to_vec(&(&m.kind, &m.value))?))
            .bind(data)
            .execute(&mut **tx)
            .await?;
    }
    if added {
        audit_masks(tx, &caller.department, caller.item).await?;
    }
    let mut iter = texts.into_iter();
    walk(input, true, &mut |s| *s = iter.next().unwrap());
    for line in input["segments"].as_array().into_iter().flatten() {
        if let (Some(id), Some(text)) = (line["id"].as_str(), line["text"].as_str()) {
            call.lines.insert(id.into(), codes(text));
        }
    }
    call.record = json!({"masked":true,"counts":counts,"finder":reply.version,"rules":hash});
    Ok(call)
}

use crate::api::{Api, doc};
use crate::authz::{self, ItemRow, Role};
use crate::ctx::Ctx;
use crate::util::{Body, Id};
use axum::Json;
use schemars::JsonSchema;

pub fn routes(api: &mut Api) {
    api.post(
        "/items/{id}/masks",
        review,
        doc("Items", "Review names and numbers")
            .body::<Review>()
            .ok("{version: string, enabled: bool, values: [{kind: string, value: string, code: string, count: int, number: int}], preview: [string]}"),
    );
    api.post(
        "/departments/{id}/mask-rules",
        configure,
        doc("Departments", "Review or try masking rules")
            .body::<Configure>()
            .ok("{rules: {always: any, never: [string], patterns: any}, preview: string}"),
    );
}

#[derive(Serialize, Deserialize, JsonSchema, Default)]
struct Rules {
    always: BTreeMap<String, String>,
    never: Vec<String>,
    patterns: BTreeMap<String, String>,
}
impl Rules {
    fn compile(&self) -> Result<Compiled> {
        if self.always.len() + self.never.len() > 200
            || self.patterns.len() > 20
            || self.always.keys().chain(&self.never).chain(self.patterns.keys()).any(|s| s.trim().is_empty() || s.len() > 512)
            || self.always.values().chain(self.patterns.values()).any(|k| !KINDS.contains(&k.as_str()))
        {
            return Err(AppError::invalid("Check the words, patterns and kinds."));
        }
        self.patterns()
    }
    fn patterns(&self) -> Result<Compiled> {
        let mut compiled = Compiled::default();
        for (p, k) in &self.patterns {
            let pattern = regex::RegexBuilder::new(p)
                .size_limit(262144)
                .build()
                .map_err(|_| AppError::invalid("Check the pattern or make it shorter."))?;
            compiled.patterns.push((pattern, k.clone()));
        }
        for (v, k) in self.always.iter().map(|(v, k)| (v, Some(k))).chain(self.never.iter().map(|v| (v, None))) {
            let escaped = regex::escape(v);
            let han = v.chars().all(|c| ('一'..='鿿').contains(&c));
            let pattern = Regex::new(&format!("(?i){escaped}")).map_err(|_| unavailable())?;
            compiled.words.push((pattern, han, k.cloned()));
        }
        Ok(compiled)
    }
}
#[derive(Default)]
struct Compiled {
    patterns: Vec<(Regex, String)>,
    words: Vec<(Regex, bool, Option<String>)>,
}
async fn rules(tx: &mut Tx, state: &AppState, d: Uuid) -> Result<(Rules, String)> {
    let data: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT mask_rules_sealed FROM departments WHERE id=$1").bind(d).fetch_one(&mut **tx).await?;
    let key = crate::keys::department(tx, state, d).await?;
    let rules: Rules = match data {
        Some(bytes) => key.open_json(crate::crypto::place("departments", "mask_rules", &d.to_string(), None), &bytes)?,
        None => Rules::default(),
    };
    let hash = key.derive("rules").mac(&serde_json::to_vec(&rules)?);
    Ok((rules, hash))
}
#[derive(Deserialize, JsonSchema)]
struct Configure {
    rules: Option<Rules>,
    sample: Option<String>,
}
async fn configure(ctx: Ctx, Id(d): Id, Body(b): Body<Configure>) -> Result<Json<Value>> {
    ctx.access.require_department(d, Role::Admin)?;
    let mut tx = ctx.tx().await?;
    let r = if let Some(r) = b.rules {
        r.compile()?;
        if b.sample.is_none() {
            let key = crate::keys::department(&mut tx, &ctx.state, d).await?;
            let data = key.seal_json(crate::crypto::place("departments", "mask_rules", &d.to_string(), None), &r)?;
            sqlx::query("UPDATE departments SET mask_rules_sealed=$2 WHERE id=$1").bind(d).bind(data).execute(&mut *tx).await?;
            tx.audit(Some(d),"masks.rules",("department",d),json!({"always":r.always.len(),"never":r.never.len(),"patterns":r.patterns.len(),"fingerprint":key.derive("rules").mac(&serde_json::to_vec(&r)?)}));
        }
        r
    } else {
        rules(&mut tx, &ctx.state, d).await?.0
    };
    tx.commit().await?;
    let mut preview = String::new();
    if let Some(s) = b.sample {
        let reply = find(&ctx.state, std::slice::from_ref(&s)).await?;
        let mut hits = detected(&s, &reply.texts[0], 0)?;
        apply_rules(&r.patterns()?, &s, &mut hits);
        preview = s;
        for (a, b, k) in merge(hits).into_iter().rev() {
            preview.replace_range(a..b, &format!("[{}]", k.to_uppercase()));
        }
    }
    Ok(Json(json!({"rules":r,"preview":preview})))
}

type Hit = (usize, usize, String);
fn apply_rules(r: &Compiled, s: &str, hits: &mut Vec<Hit>) {
    for (pattern, kind) in &r.patterns {
        for m in pattern.find_iter(s).filter(|m| !m.is_empty()) {
            hits.push((m.start(), m.end(), kind.clone()));
        }
    }
    for (pattern, han, kind) in &r.words {
        for m in pattern.find_iter(s) {
            if *han || (!s[..m.start()].ends_with(char::is_alphanumeric) && !s[m.end()..].starts_with(char::is_alphanumeric)) {
                // An exception also wins inside a larger model span. Preserve its neighbours.
                let mut neighbours = vec![];
                hits.retain(|(a, b, k)| {
                    if k == "literal" || *b <= m.start() || *a >= m.end() {
                        return true;
                    }
                    if *a < m.start() {
                        let end = *a + s[*a..m.start()].trim_end().len();
                        if end > *a {
                            neighbours.push((*a, end, k.clone()));
                        }
                    }
                    if *b > m.end() {
                        let start = *b - s[m.end()..*b].trim_start().len();
                        if start < *b {
                            neighbours.push((start, *b, k.clone()));
                        }
                    }
                    false
                });
                hits.extend(neighbours);
                if let Some(k) = kind {
                    hits.push((m.start(), m.end(), k.clone()));
                }
            }
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct Review {
    expected_version: i32,
    rendition_id: Option<Uuid>,
    version: Option<String>,
    value: Option<String>,
    kind: Option<String>,
}
fn changed() -> AppError {
    AppError::conflict("revision_conflict", "The text or masking list changed. Review it again.")
}
async fn review(ctx: Ctx, Id(id): Id, Body(b): Body<Review>) -> Result<Json<Value>> {
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Operator).await?;
    row.require_live()?;
    if row.transcript_version != b.expected_version {
        return Err(changed());
    }
    let found = prepare(tx, &ctx.state, &row, b.rendition_id).await?;
    let mut tx = ctx.tx().await?;
    let (row, _) = authz::item_for_update(&mut tx, &ctx.access, id, Role::Operator).await?;
    row.require_live()?;
    if row.transcript_version != b.expected_version {
        return Err(changed());
    }
    let mut result = reviewed(&found, &mut tx, &ctx.state, &row, b.rendition_id, ctx.user_id()).await?;
    if let Some(value) = b.value {
        if b.version.as_deref() != result["version"].as_str() {
            return Err(changed());
        }
        let kind = b.kind.unwrap_or_default();
        if value.trim().is_empty() || value.len() > 512 || (!kind.is_empty() && !KINDS.contains(&kind.as_str())) {
            return Err(AppError::invalid("Check the value and kind."));
        }
        let key = ItemKey::load(&mut tx, &ctx.state, &row).await?;
        let decision = Uuid::new_v4();
        let sealed = key.seal_json("item_masks", "detail", decision, &(value, kind))?;
        sqlx::query("INSERT INTO item_masks(id,department_id,item_id,lookup,detail_sealed,author_id) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(decision)
            .bind(row.department_id)
            .bind(id)
            .bind(key.digest(&decision.to_string()))
            .bind(sealed)
            .bind(ctx.user_id())
            .execute(&mut *tx)
            .await?;
        audit_masks(&mut tx, &row.department_id, id).await?;
        result = reviewed(&found, &mut tx, &ctx.state, &row, b.rendition_id, ctx.user_id()).await?;
    }
    crate::routes::items::viewed(&mut tx, &ctx, &row, "masks.view");
    tx.commit().await?;
    result.as_object_mut().unwrap().remove("lines");
    Ok(Json(result))
}

pub(crate) async fn prepare_copy(mut tx: Tx, state: &AppState, job: &crate::jobs::JobRow) -> Result<Findings> {
    let row = crate::jobs::contexts::item_row(&mut tx, job.item_id).await?;
    row.require_live()?;
    let rendition = job.params["rendition_id"].as_str().and_then(|s| s.parse().ok());
    prepare(tx, state, &row, rendition).await
}

pub(crate) async fn prepare(mut tx: Tx, state: &AppState, row: &ItemRow, rendition: Option<Uuid>) -> Result<Findings> {
    let mut input = review_input(&mut tx, state, row, rendition).await?;
    tx.commit().await?;
    examine(state, strings(&mut input)).await
}

async fn review_input(tx: &mut Tx, state: &AppState, row: &ItemRow, rendition: Option<Uuid>) -> Result<Value> {
    let key = ItemKey::load(tx, state, row).await?;
    let mut translated = HashMap::new();
    if let Some(id) = rendition {
        let r = content::renditions::row(tx, id).await?;
        if r.item_id != row.id || r.kind != "translation" || r.status != "done" {
            return Err(AppError::not_found());
        }
        content::renditions::require_current(tx, row, &r, false).await?;
        for l in content::renditions::lines(tx, &key, id).await? {
            translated.insert(l["segment_id"].to_string(), l["text"].clone());
        }
    }
    let mut lines = vec![];
    for seg in content::segments::load(tx, &key, row.generation).await? {
        lines.push(
            json!({"text":seg.text,"translation":translated.get(&json!(seg.id).to_string()),"start_ms":seg.start_ms,"end_ms":seg.end_ms}),
        );
    }
    Ok(json!({"segments":lines}))
}

async fn reviewed(found: &Findings, tx: &mut Tx, state: &AppState, row: &ItemRow, rendition: Option<Uuid>, by: Uuid) -> Result<Value> {
    let caller = Caller { token_hash: vec![], department: row.department_id, item: row.id, job: Uuid::nil(), requested_by: None };
    let mut input = review_input(tx, state, row, rendition).await?;
    let original = input.clone();
    let call = protect(found, tx, state, &caller, &mut input).await?;
    let enabled = settings::department(tx, row.department_id).await?.mask_before_ai;
    let mut values = vec![];
    let mut preview = vec![];
    let mut counts = BTreeMap::new();
    walk(&mut input, true, &mut |s| {
        preview.push(s.clone());
        for code in codes(s) {
            *counts.entry(code).or_insert(0usize) += 1;
        }
    });
    for (code, count) in counts {
        let m = &call.details[&code];
        values.push(json!({"value":m.value,"kind":m.kind,"count":count,"number":m.number,"code":code}));
    }
    let key = ItemKey::load(tx, state, row).await?;
    let version = key.digest(&canonical(&json!([
        by,
        original,
        row.transcript_version,
        rendition,
        values,
        call.record,
        fingerprint(tx, row.id).await?
    ])));
    Ok(json!({"enabled":enabled,"version":version,"values":values,"preview":preview,"lines":input["segments"]}))
}

pub(crate) async fn fingerprint(conn: &mut PgConnection, id: Uuid) -> Result<String> {
    let data:String=sqlx::query_scalar("SELECT coalesce(string_agg(jsonb_build_array(id,department_id,lookup,encode(detail_sealed,'hex'),author_id,extract(epoch from made_at))::text,',' ORDER BY id),'') FROM item_masks WHERE item_id=$1").bind(id).fetch_one(conn).await?;
    Ok(sha256_hex(data.as_bytes()))
}
async fn audit_masks(tx: &mut Tx, d: &Uuid, id: Uuid) -> Result<()> {
    let hash = fingerprint(tx, id).await?;
    tx.audit(Some(*d), "masks.changed", ("item", id), json!({"fingerprint":hash}));
    Ok(())
}

fn detected(s: &str, line: &Line, i: usize) -> Result<Vec<Hit>> {
    if line.id != i {
        return Err(unavailable());
    }
    let offsets: Vec<_> = s.char_indices().map(|(p, _)| p).chain([s.len()]).collect();
    let mut hits = vec![];
    for h in &line.spans {
        if h.start >= h.end
            || h.end >= offsets.len()
            || !KINDS.contains(&h.kind.as_str())
            || !(0.0..=1.0).contains(&h.score)
            || h.rule.is_empty()
        {
            return Err(unavailable());
        }
        let (a, b) = (offsets[h.start], offsets[h.end]);

        hits.push((a, b, h.kind.clone()));
    }
    for m in CODE.find_iter(s) {
        hits.push((m.start(), m.end(), "literal".into()));
    }
    Ok(hits)
}
fn merge(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by_key(|(a, b, _)| (*a, std::cmp::Reverse(*b)));
    let mut merged: Vec<(usize, usize, String)> = vec![];
    for (a, b, k) in hits {
        if let Some(last) = merged.last_mut()
            && a < last.1
        {
            last.1 = last.1.max(b);
        } else {
            merged.push((a, b, k));
        }
    }
    merged
}

pub(crate) async fn copy(
    found: &Findings,
    tx: &mut Tx,
    state: &AppState,
    row: &ItemRow,
    params: &Value,
    by: Uuid,
    malay: bool,
) -> Result<Value> {
    let rendition = params["rendition_id"].as_str().and_then(|s| s.parse().ok());
    let review = reviewed(found, tx, state, row, rendition, by).await?;
    if params["mask_version"] != review["version"] {
        return Err(changed());
    }
    let selected = params["kinds"].as_array();
    if selected.is_some_and(|a| a.is_empty() || a.iter().any(|k| !KINDS.contains(&k.as_str().unwrap_or("")))) {
        return Err(AppError::invalid("Choose the kinds to hide."));
    }
    let mut replacements = HashMap::new();
    let mut count = 0;
    for v in review["values"].as_array().unwrap() {
        let kind = v["kind"].as_str().unwrap();
        let hide = kind != "literal" && selected.is_none_or(|a| a.contains(&v["kind"]));
        let replacement = if hide {
            let i = KINDS.iter().position(|k| *k == kind).ok_or_else(unavailable)?;
            let label = if malay {
                ["Nama", "MyKad", "Pasport", "Telefon", "E-mel", "Akaun", "Plat"]
            } else {
                ["Name", "MyKad", "Passport", "Phone", "Email", "Account", "Plate"]
            };
            count += v["count"].as_u64().unwrap();
            format!("[{} {}]", label[i], v["number"])
        } else {
            v["value"].as_str().unwrap().to_owned()
        };
        replacements.insert(v["code"].as_str().unwrap(), replacement);
    }
    let mut lines = review["lines"].clone();
    walk(&mut lines, false, &mut |s| *s = CODE.replace_all(s.as_str(), |c: &regex::Captures| replacements[&c[0]].clone()).into_owned());
    Ok(json!({"format":params["format"],"redacted":true,"hidden":count,"lines":lines}))
}

#[derive(Deserialize)]
pub(crate) struct Health {
    pub queue: u32,
    pub seconds: f64,
    version: String,
}
pub(crate) async fn health(state: &AppState) -> Option<Health> {
    let url = &state.cfg.pii_url;
    let client =
        reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(2)).build().ok()?;
    let response = client.get(format!("{url}/readyz")).send().await.ok()?.error_for_status().ok()?;
    let h: Health = response.json().await.ok()?;
    (h.version == "0.5.0/443d26d654e0324125a96bebd8e796c14ff2efe6").then_some(h)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuse_invented_codes_and_retry_missing_or_doubled_lines() {
        let mut call = Call::default();
        call.sent.insert("[PERSON_1A]".into(), "Ravi".into());
        call.sent.insert("[LITERAL_1]".into(), "[PERSON_1A]".into());
        let source = "😀[PERSON_1A] e\u{301} ⟦1⟧ שלום [LITERAL_1]";
        call.lines.insert("s1".into(), codes(source));
        let answer = |s: &str| json!({"segments":[{"id":"s1","text":s}]});
        assert!(call.restore(&mut answer("[PERSON_4A]")).is_err());
        for s in ["[PERSON_1A]", &format!("{source}[PERSON_1A]")] {
            let mut out = answer(s);
            call.restore(&mut out).unwrap();
            assert_eq!(out["segments"], json!([]));
        }
        let mut out = answer(source);
        call.restore(&mut out).unwrap();
        assert_eq!(out, answer("😀Ravi e\u{301} ⟦1⟧ שלום [PERSON_1A]"));
    }
    #[tokio::test]
    async fn protection_errors_are_passing_faults() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        use axum::{Router, routing::post};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/full/find", post(|| async { StatusCode::SERVICE_UNAVAILABLE }))
            .route("/bad/find", post(|| async { "nonsense" }))
            .route(
                "/slow/find",
                post(|| async {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        for fault in ["bad", "full", "slow", "down"] {
            if fault == "down" {
                server.abort();
            }
            let error = request(&format!("{url}/{fault}"), "test", &["short".into()], Duration::from_millis(150)).await.err().unwrap();
            assert_eq!(error.code, "protection_unavailable");
        }
        let line = Line { id: 0, spans: vec![Span { start: 0, end: 2, kind: "name".into(), score: 0.9, rule: "person".into() }] };
        assert_eq!(detected("😀", &line, 0).unwrap_err().code, "protection_unavailable");
    }

    #[test]
    fn exceptions_keep_whole_words_and_leave_the_rest_protected() {
        let rules = Rules { never: vec!["May".into()], ..Default::default() };
        let mut hits = vec![(0, 9, "name".into()), (10, 14, "name".into())];
        apply_rules(&rules.compile().unwrap(), "May Jones Maya", &mut hits);
        assert_eq!(merge(hits), [(4, 9, "name".into()), (10, 14, "name".into())]);
    }

    #[test]
    fn patterns_are_bounded() {
        let mut rules = Rules::default();
        rules.patterns.insert("(a+)+$".into(), "name".into());
        assert!(!rules.compile().unwrap().patterns[0].0.is_match(&format!("{}!", "a".repeat(20000))));
        rules.patterns.insert("(a{1000}){1000}".into(), "name".into());
        assert!(rules.compile().is_err());
    }
}
