//! A short language for response shapes, turned into JSON Schema for the OpenAPI document.
//!
//!   {id: uuid, name: string?, items: [Item], kind: "a" | "b", extra?: any}
//!
//! `?` after a type allows null; `?` after a name means the field may be missing; a capitalised
//! word refers to a named shape below, and "A | B" between two of those means either. The test suite checks real responses against these shapes.

use serde_json::{Map, Value, json};

/// Named shapes. They follow web/src/lib/types.ts.
const SHAPES: &[(&str, &str)] = &[
    (
        "Error",
        r#"{error: {code: string, message: string, request_id: string?, count?: int, file?: int, blocks?: [string], signers?: [string]}}"#,
    ),
    (
        "Picture",
        r#"{id: uuid, index: int, places: [string], original_sha256: string?, clean_sha256: string?, width: int?, height: int?, outcome: "described" | "decoration" | "text_only" | "blank" | "not_described", reason: string?, model_call_id: uuid?, blob_id: uuid?, file?: string, state?: "unreviewed" | "confirmed" | "corrected" | "rejected", revision?: int, revisions: [{state: string, by: Person?, at: time, reason: string?, title: string, description: string}], title?: string, description?: string, by?: Person, at?: time, machine?: {title: string, description: string, state: string}}"#,
    ),
    ("Role", r#""viewer" | "operator" | "admin""#),
    ("Scope", r#""platform" | "department" | "workspace""#),
    ("Classification", r#""public" | "internal" | "confidential" | "restricted""#),
    ("WorkStatus", r#""queued" | "running" | "done" | "failed" | "cancelled""#),
    ("StatementStatus", r#""draft" | "in_review" | "read_back" | "signed" | "locked""#),
    ("ChainProblem", r#""entry_changed" | "shortened" | "no_checkpoint" | "checkpoint_missing""#),
    ("Person", r#"{id: uuid, name: string}"#),
    ("Fault", r#"{code: string, message: string}"#),
    (
        "SignInStep",
        r#"{next: "email_code" | "totp" | "enrol_totp", ticket: string, sent_to?: string, resend_after_s?: int, totp_uri?: string, totp_secret?: string, enrol_token?: string}"#,
    ),
    ("MyGrant", r#"{scope: Scope, department_id: uuid?, workspace_id: uuid?, role: Role}"#),
    (
        "BreakGlass",
        r#"{id: uuid, department_id: uuid, department_name: string, user: Person, reason: string, started_at: time, expires_at: time, ended_at: time?}"#,
    ),
    (
        "Me",
        r#"{user: {id: uuid, email: string, display_name: string, mfa_method: "email" | "totp", locale: "en" | "ms"}, text_ai?: [{name:string,local:bool,confirmed:bool,purposes:[string]}], grants: [MyGrant], break_glass: [BreakGlass], organisation: string, session_id: uuid?, sso: bool, totp_required: bool, suspended: [{department_id: uuid, department: string, reason: ResetReason, since: time}], admin_proposals: [AdminProposal]}"#,
    ),
    (
        "HandedOver",
        r#"{handover: {statement_id: uuid, version: int, role: "witness" | "interpreter", ends_at: time, ends_with: "password" | "sso"}}"#,
    ),
    ("ResetReason", r#""password_reset" | "mfa_reset""#),
    (
        "AccessRestoration",
        r#"{id: uuid, user: {id: uuid, display_name: string, email: string}, department_id: uuid, department: string, reason: ResetReason, reset_by: Person, reset_at: time, may_approve: bool}"#,
    ),
    (
        "AdminProposal",
        r#"{id: uuid, department_id: uuid, department: string, user: {id: uuid, display_name: string, email: string?}, proposed_by: Person, proposed_at: time, takes_effect_at: time?, needs: "second_admin" | "server" | "wait", may_approve: bool, may_object: bool}"#,
    ),
    ("Session", r#"{id: uuid, created_at: time, last_seen_at: time, ip: string, user_agent: string, current: bool}"#),
    (
        "User",
        r#"{id: uuid, email: string?, display_name: string, disabled?: bool, mfa_method?: string, local_allowed?: bool, sso?: bool, email_unverified: bool, invited?: bool, created_at?: time, last_sign_in_at?: time?, invite_seen_by: Person?}"#,
    ),
    (
        "DepartmentSettings",
        r#"{ai_enabled: bool, mask_before_ai: bool, describe_pictures: bool, picture_language: "en" | "ms", max_ai_classification: Classification, max_local_ai_classification: Classification, second_opinion: bool, retention_days: int?, allow_self_certify: bool, daily_cost_cap_usd: number?, url_import_hosts: [string], default_classification: Classification?}"#,
    ),
    (
        "Department",
        r#"{id: uuid, name: string, settings: DepartmentSettings, my_role: Role?, created_at: time, admin_state: "ok" | "empty" | "orphaned", proposal: AdminProposal?}"#,
    ),
    (
        "Workspace",
        r#"{id: uuid, department_id: uuid, name: string, kind: "project" | "case", reference: string?, sealed: bool, closed: bool, item_count: int, my_role: Role, created_at: time}"#,
    ),
    (
        "Grant",
        r#"{id: uuid, user: {id: uuid?, display_name: string?, email: string?, email_unverified: bool?, service: bool, invite_seen_by: Person?}, scope: Scope, scope_id: uuid?, role: Role, source: "manual" | "oidc", rule: string?, created_at: time, pending?: bool, waits?: "invitation_seen"?, expires_at?: time}"#,
    ),
    ("OidcRule", r#"{id: uuid, group: string, scope: Scope, scope_id: uuid?, role: Role, state: "active" | "pending"}"#),
    (
        "AiSettings",
        r#"{endpoints?: [{name:string,url:string,model:string,local:bool,confirmed:bool,usd_per_million:number?,purposes:[string],has_key:bool,revision:uuid}], configured: bool, source: string?, last4: string?, tier: "paid" | "free", tier_source: string, enabled: bool, webhooks_enabled: bool, webhook_hosts: [string]}"#,
    ),
    (
        "MailSettings",
        r#"{provider: "none" | "postmark" | "smtp", source: string?, from: string, reply_to: string?, postmark: {token_set: bool, stream: string}, smtp: {host: string, port: int, username: string, password_set: bool, security: string}, alert_notices: bool, last_ok_at: time?, last_error: string?, confirmed: bool, changed_by: Person?, changed_at: time?, may_confirm: bool}"#,
    ),
    (
        "SignInSettings",
        r#"{local_login: "all" | "marked_only", require_totp_for_platform_admins: bool, platform_admins: int, platform_admins_with_totp: int}"#,
    ),
    ("ItemKind", r#""audio" | "video" | "document" | "image" | "web""#),
    ("ItemStatus", r#""uploaded" | "processing" | "needs_review" | "certified" | "failed" | "disposed""#),
    (
        "ItemSummary",
        r#"{id: uuid, workspace_id: uuid, department_id: uuid, title: string, kind: ItemKind, status: ItemStatus, stage: string?, progress: number?, error: Fault?, classification: Classification, duration_ms: int?, size: int, language_hints: [string], languages_detected: [string], restricted: bool, legal_hold: bool, retention_until: time?, created_by: Person, created_at: time, certified_at: time?, certified_by: Person?, open_warnings: int, batch_id: uuid?}"#,
    ),
    ("Warning", r#"{id: uuid, code: string, serious: bool, params: any, acknowledged_by: Person?, acknowledged_at: time?, note: string?}"#),
    (
        "Batch",
        r#"{id: uuid, workspace_id: uuid, department_id: uuid, name: string, urgent: bool, created_by: Person, created_at: time, finished_at: time?, stopped_at: time?, files: int, size: int, counts: BatchCounts, cost_usd: number, estimate_usd: number?, waits: {reason: "cost_cap" | "provider", until: time}?, can_send: bool, my_role: Role}"#,
    ),
    ("BatchCounts", r#"{missing: int, received: int, working: int, ready: int, failed: int, stopped: int, disposed: int}"#),
    (
        "BatchFile",
        r#"{id: uuid, n: int, state: "missing" | "received" | "working" | "ready" | "failed" | "stopped" | "disposed", item_id: uuid?, hidden: bool, filename: string?, title: string?, reference: string?, size: int, kind: ItemKind, classification: Classification, language_hints: [string], sha256: string?, error: Fault?, stage: string?, progress: number?, send_again: bool}"#,
    ),
    ("BatchDone", r#"{changed: int, send_again: int, not_allowed: int, batch: Batch}"#),
    ("UploadDone", r#"{state: "complete", id: uuid, item_id: uuid, item?: ItemSummary}"#),
    ("Upload", r#"{state: "receiving", id: uuid, received: [int], size: int, part_size: int, expires_at: time}"#),
    ("ItemOptions", r#"{diarize: bool, second_opinion: bool, translate_to: [string]}"#),
    ("Speaker", r#"{label: string, name: string?, role: string?, revision: int}"#),
    (
        "RenditionSummary",
        r#"{id: uuid, kind: string, language: string, status: WorkStatus, earlier: bool, stale: bool, outdated: bool?, differs: [string], created_at: time, warnings: [Warning]}"#,
    ),
    (
        "StatementSummary",
        r#"{id: uuid, status: StatementStatus, language: string, template_name: string, version: int, created_at: time, supplementary_to: uuid?, signatures_done: int, signatures_needed: int, sent_back: int}"#,
    ),
    ("SignedWithoutHandover", r#"{version: int, signature_id: uuid, signer_role: string, signer_name: string, handed_over: bool?}"#),
    ("OtherStatement", r#"{id: uuid, status: StatementStatus, version: int, template_name: string, language: string}"#),
    (
        "MarkRemoved",
        r#"{block_id: string, segment_ids: [uuid], by: Person, at: time, version: int, how: "block_removed" | "link_removed", moved_to: [string], confirmed: bool}"#,
    ),
    ("SpeakerNamed", r#"{segment_id: uuid, block_ids: [string], speaker: string, version: int, by: Person, at: time}"#),
    (
        "SentBack",
        r#"{version: int, by: Person?, at: time, code: string?, signer: string?, reason: string?, content_sha256: string, readback: Readback?, signatures: [Signature]}"#,
    ),
    (
        "Capture",
        r#"{reported_by: "device", started_at: time, ended_at: time, ended_by: "person" | "itself", reason: string?, missing: [{start_ms: int, end_ms: int, at_ms: int, reason: string}], missing_ms: int, paused_ms: int?}"#,
    ),
    ("FileInfo", r#"{name: string, size: int, sha256: string}"#),
    (
        "Job",
        r#"{id: uuid, item_id: uuid?, kind: string, status: WorkStatus, stage: string?, progress: number, error: Fault?, created_at: time, finished_at: time?, result: FileInfo?, outdated?: bool?, differs?: [string], audit_check?: AuditCheck, record_check?: RecordCheck, waits_until: time?, discarded: int?, invented: int?}"#,
    ),
    ("ChainCheck", r#"{valid: bool, problem: string?, broken_at: int?}"#),
    ("AuditCheck", r#"{checked_at: time, department: ChainCheck, platform: ChainCheck}"#),
    ("RecordCheck", r#"{seq: int, problems: [string], not_checked: [string]}"#),
    (
        "Item",
        r#"{id: uuid, workspace_id: uuid, department_id: uuid, title: string, kind: ItemKind, status: ItemStatus, stage: string?, progress: number?, error: Fault?, classification: Classification, duration_ms: int?, size: int, language_hints: [string], languages_detected: [string], restricted: bool, legal_hold: bool, retention_until: time?, created_by: Person, created_at: time, certified_at: time?, certified_by: Person?, open_warnings: int, batch_id: uuid?, warnings: [Warning], filename: string, mime: string, sha256: string, options: ItemOptions, speakers: [Speaker], renditions: [RenditionSummary], statements: [StatementSummary], acl: [{id: uuid, display_name: string}], my_role: Role, last_edited_by: Person?, allow_self_certify: bool, transcript_version: int, worked_on_by_me: bool, certifiers: [Person]?, jobs: [Job], jobs_total: int, disposal: any, certification: {id: uuid, note: string?, open_marks: int?, self_certified: bool}?, capture: Capture?, state: string}"#,
    ),
    ("Word", r#"{t: string, s: int?, e: int?, d?: bool, alt?: string, alt_from?: string, alt_span?: bool}"#),
    ("Reading", r#"{at: int, count: int, text: string, disputed: bool, alt: string?, alt_from: string?}"#),
    (
        "Segment",
        r#"{id: uuid, idx: int, start_ms: int?, end_ms: int?, speaker: string?, language: string?, text: string, words: [Word], locator: string?, revision: int, edited: bool, flags: [string], last_edit: {by: Person, at: time}?}"#,
    ),
    ("ModelCallRef", r#"{id: uuid, model: string, purpose: string, host: string, at: time, prompt_id: string?, prompt_version: string?}"#),
    (
        "Revision",
        r#"{rev: int, text: string, speaker: string?, source: "machine" | "human", action: string, author: Person?, at: time, reason: string?, other_readings: [Reading], model_call: ModelCallRef?, second_model_call: ModelCallRef?}"#,
    ),
    (
        "Lineage",
        r#"{source: {item_id: uuid, sha256: string, start_ms: int?, end_ms: int?, locator: string?}, revisions: [Revision], certified: {by: Person, at: time, note: string?, open_marks: int?}?, derived_from: uuid?, renditions: [{rendition_id: uuid, kind: string, language: string, text: string, edited: bool, edited_by: Person?, model_call: ModelCallRef?}]}"#,
    ),
    (
        "Rendition",
        r#"{id: uuid, item_id: uuid, kind: string, language: string, status: WorkStatus, earlier: bool, stale: bool, outdated: bool?, differs: [string], created_at: time, model: string?, error: Fault?, model_calls: [ModelCallRef], segments?: [{segment_id: uuid, text: string, edited: bool, revision: int, source_revision: int, stale: bool}], corrections_left?: [uuid], points?: [{text: string, segment_ids: [uuid]}], entities?: [{type: string, text: string, segment_ids: [uuid]}], gaps?: [{question: string, why: string}], discarded?: int, invented?: int, numbers_differ?: [uuid], not_written?: [uuid], file?: FileInfo?, warnings?: [Warning]}"#,
    ),
    (
        "Template",
        r#"{id: uuid, name: string, language: string, style: "qa" | "narrative", header_fields: [{key: string, label: string, required: bool}], opening: string, closing: string, built_in: bool, department_id: uuid?}"#,
    ),
    (
        "Block",
        r#"{id: string, type: "qa" | "para", question?: string, answer?: string, text?: string, segment_ids: [uuid], origin: "ai" | "human", speaker_unknown?: bool, speaker_confirmed?: {by: Person, at: time, how: "confirmed" | "rewritten" | "readback"}}"#,
    ),
    (
        "Readback",
        r#"{language: string, method: string, interpreter_name: string?, corrections: [{block_id: string, before: string, after: string}], confirmed: bool, at: time, by: Person}"#,
    ),
    (
        "Signature",
        r#"{id: uuid, signer_name: string, signer_role: string, method: string, image_png_base64: string, consent_text: string, signed_at: time, recorded_by: Person, handed_over: bool?}"#,
    ),
    (
        "Statement",
        r#"{id: uuid, item_id: uuid, item_title: string, classification: Classification, language: string, my_role: Role, status: StatementStatus, template: Template, header: any, blocks: [Block], version: int, readback: Readback?, interpreter_dropped: [int], marks_removed: [MarkRemoved], speaker_named: [SpeakerNamed], signed_without_handover: [SignedWithoutHandover], other_unlocked: [OtherStatement], other_unlocked_at_lock: [OtherStatement]?, signatures: [Signature], sent_back: [SentBack], gaps: [{question: string, why: string}], supplementary_to: uuid?, drafting: Job?, locked_at: time?, sha256: string?, returned_reason: string?, last_edited_by: Person?, worked_on_by_me: bool, lockers: [Person]?, lock_valid: bool?, model_calls: [ModelCallRef]}"#,
    ),
    (
        "Signing",
        r#"{id: uuid, version: int, classification: Classification, language: string, template: {name: string, header_fields: [{key: string, label: string, required: bool}], opening: string, closing: string}, header: any, blocks: [{id: string, type: "qa" | "para", question?: string, answer?: string, text?: string}], suggested_name: string?, signed: bool}"#,
    ),
    (
        "StatementVersion",
        r#"{version: int, at: time, author: Person?, reason: string?, sha256: string, source: string, sent_back: SentBack?}"#,
    ),
    (
        "GlossaryTerm",
        r#"{id: uuid, department_id: uuid, term: string, language: string, translations: any, note: string?, classification: Classification}"#,
    ),
    (
        "AuditEntry",
        r#"{seq: int, at: time, department_id: uuid?, actor: Person?, actor_kind: "user" | "service" | "server" | "system", actor_name: string?, action: string, object_type: string?, object_id: string?, detail: any, request_id: string?, entry_hash: string, prev_hash: string, body_hash: string}"#,
    ),
    (
        "ModelCall",
        r#"{masking: {masked: bool, finder?: string, rules?: string, counts?: any}?, id: uuid, at: time, purpose: string, provider: string, host: string, model: string, prompt_id: string?, prompt_version: string?, prompt_sha256: string?, input_sha256: string?, request_sha256: string?, output_sha256: string?, input_tokens: int?, output_tokens: int?, audio_ms: int?, cost_usd: number?, cost_estimated: bool, latency_ms: int?, attempts: int, status: "ok" | "error" | "refused" | "sent", error_code: string?, policy_decision: string, policy_reason: string?, job_id: uuid?, item_id: uuid?, user: Person?}"#,
    ),
    ("Prompt", r#"{id: string, purpose: string, version: string, sha256: string, text: string, model: string}"#),
    ("SystemEvent", r#"{id: uuid, at: time, level: string, component: string, event: string, ids: any, message: string}"#),
    (
        "Alert",
        r#"{id: uuid, kind: string, severity: string, message: string, department_id: uuid?, raised_at: time, resolved_at: time?, acknowledged_at: time?, acknowledged_by: Person?, note: string?, can_acknowledge: bool, emergency: {break_glass_id: uuid, started_at: time, ended_at: time?, minutes: int, items_opened: int}?}"#,
    ),
    (
        "ApiKey",
        r#"{id: uuid, name: string, prefix: string, scopes: [string], allowed_cidrs: [string], created_at: time, expires_at: time, last_used_at: time?, revoked_at: time?}"#,
    ),
    (
        "ServiceAccount",
        r#"{id: uuid, name: string, description: string, disabled: bool, created_at: time, keys: [ApiKey], grants: [Grant]}"#,
    ),
    (
        "Webhook",
        r#"{id: uuid, department_id: uuid, url: string, events: [string], created_at: time, last_delivery: {ok: bool, at: time}?}"#,
    ),
    ("WebhookDelivery", r#"{id: uuid, event: string, at: time, attempt: int, status_code: int?, ok: bool, error: string?}"#),
    ("WarningCount", r#"{code: string, serious: bool, count: int, open: int}"#),
    ("Spread", r#"{median_s: number?, p90_s: number?}"#),
    (
        "ReportRun",
        r#"{id: uuid, kind: string, format: string, scope_name: string, from: time, to: time, status: WorkStatus, error: Fault?, run_by: Person?, schedule_id: uuid?, job_id: uuid?, created_at: time, size: int?, sha256: string?}"#,
    ),
    (
        "ReportSchedule",
        r#"{id: uuid, kind: string, params: any, scope_name: string, cadence: string, format: string, next_run_at: time, last_run_at: time?, last_error: string?, created_by: Person}"#,
    ),
    (
        "WorkDashboard",
        r#"{from: time, to: time, definitions: any, items_by_status: [{status: string, count: int}], items_by_kind: [{kind: string, count: int}], audio_hours: [{day: string, language: string, hours: number}], turnaround: {upload_to_draft: Spread, draft_to_certified: Spread}, backlog: [{bucket: string, count: int}], corrections_per_100_words: [{language: string, value: number, words: int}], disagree_rate: number?, cost: {today_usd: number, period_usd: number, daily_cap_usd: number?}, statements_by_status: [{status: string, count: int}], retention_due_30_days: int, reviewers: [{user: Person, waiting: int, certified: int}], reviewers_total: int, source_warnings: [WarningCount]}"#,
    ),
    (
        "PlatformDashboard",
        r#"{from: time, to: time, definitions: any, departments: int, active_users: int, items_by_day: [{day: string, count: int}], audio_hours_by_day: [{day: string, hours: number}], queue: {depth: int, oldest_wait_s: number?}, jobs: [{kind: string, ok: int, failed: int, median_s: number?, p90_s: number?}], ai: [{model: string, department_id: uuid?, department: string, calls: int, input_tokens: int, output_tokens: int, cost_usd: number}], storage_bytes: int, chains: {valid: int, broken: int, unchecked: int}, open_break_glass: int, failed_sign_ins: int, source_warnings: [WarningCount]}"#,
    ),
    (
        "Governance",
        r#"{from: time, to: time, models: [{model: string, host: string, purposes: [string], calls: int, cost_usd: number, last_used_at: time?}], departments: [{id: uuid, name: string, settings: DepartmentSettings, calls: int, refused: int, cost_usd: number, cost_today_usd: number, admins: [{id: uuid, name: string, platform_admin: bool}]}], review: {needs_review: int, certified: int, segments: int, segments_edited: int, words: int, words_disagreed: int}, break_glass: [BreakGlass], chains: [{department_id: uuid?, name: string, valid: bool?, entries: int, checked_at: time?}], signing_key: SigningKey, retention: {overdue: int, due_30_days: int, on_hold: int, items: [{id: uuid, retention_until: time, legal_hold: bool}]}}"#,
    ),
    (
        "SystemHealth",
        r#"{pii: {queue: int, seconds: number}?, api: {ok: bool, message: string?, version: string, uptime_s: int}, database: {ok: bool, message: string?}, storage: {ok: bool, message: string?, free_bytes: int, total_bytes: int}, workers: [{id: string, ok: bool, last_seen_at: time, current_job: string?, sandbox: {complete: bool, message: string?}?}], endpoints: [{name:string,ok:bool,last_call_at:time?}], google: {ok: bool, message: string?, last_call_at: time?}, backup: {ok: bool, message: string?, last_at: time?}, chain: {ok: bool, message: string?, last_verified_at: time?}, heads: {ok: bool, message: string?, folder: bool, mail: bool, last_saved_at: time?, last_compared_at: time?}, search: {missing: int, failures: int, damaged: int}, queue: {depth: int, oldest_wait_s: number?}, untrusted_proxy: {address: string}?}"#,
    ),
    ("SigningKey", r#"{fingerprint: string, public_key: string, since: time}"#),
    ("ReportType", r#"{kind: string, scopes: [Scope], formats: [string]}"#),
    ("StepUpTicket", r#"{ticket: string, method: "email" | "totp", sent_to?: string, resend_after_s?: int}"#),
    ("Egress", r#"{items: [{kind: string, host: string, enabled: bool, departments: [string]}]}"#),
];

pub fn components() -> Value {
    Value::Object(SHAPES.iter().map(|(name, text)| (name.to_string(), parse(text))).collect())
}

/// Panics on a malformed shape. Shapes are constants, and all of them are parsed at start.
pub fn parse(text: &str) -> Value {
    let mut p = Parser { rest: text };
    let schema = p.union();
    assert!(p.rest.trim().is_empty(), "shape has trailing text: {}", p.rest);
    schema
}

struct Parser<'a> {
    rest: &'a str,
}
impl<'a> Parser<'a> {
    fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }
    fn word(&mut self) -> &'a str {
        self.rest = self.rest.trim_start();
        let end = self.rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word
    }
    fn union(&mut self) -> Value {
        let mut values = vec![self.single()];
        while self.eat("|") {
            values.push(self.single());
        }
        let schema = if values.len() == 1 {
            values.remove(0)
        } else if values.iter().all(|v| v["const"].is_string()) {
            let consts: Vec<Value> = values.iter().map(|v| v["const"].clone()).collect();
            json!({"type": "string", "enum": consts})
        } else {
            json!({"oneOf": values})
        };
        if self.eat("?") { json!({"anyOf": [schema, {"type": "null"}]}) } else { schema }
    }
    fn single(&mut self) -> Value {
        if self.eat("\"") {
            let (text, rest) = self.rest.split_once('"').expect("unterminated literal in a shape");
            self.rest = rest;
            return json!({"const": text});
        }
        if self.eat("[") {
            let inner = self.union();
            assert!(self.eat("]"), "missing ] in a shape");
            return json!({"type": "array", "items": inner});
        }
        if self.eat("{") {
            let (mut props, mut required) = (Map::new(), vec![]);
            while !self.eat("}") {
                let name = self.word().to_owned();
                assert!(!name.is_empty(), "field name expected in a shape at: {}", self.rest);
                let optional = self.eat("?");
                assert!(self.eat(":"), "missing : after {name}");
                props.insert(name.clone(), self.union());
                if !optional {
                    required.push(name);
                }
                self.eat(",");
            }
            return json!({"type": "object", "properties": props, "required": required});
        }
        match self.word() {
            "uuid" => json!({"type": "string", "format": "uuid"}),
            "time" => json!({"type": "string", "format": "date-time"}),
            "string" => json!({"type": "string"}),
            "int" => json!({"type": "integer"}),
            "number" => json!({"type": "number"}),
            "bool" => json!({"type": "boolean"}),
            "file" => json!({"type": "string", "format": "binary"}),
            "any" => json!({}),
            name => {
                assert!(SHAPES.iter().any(|(n, _)| *n == name), "unknown shape {name}");
                json!({"$ref": format!("#/components/schemas/{name}")})
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_shape_parses() {
        assert!(components().as_object().unwrap().len() > 40);
        let s = parse(r#"{a?: [int], b: "x" | "y", c: string?}"#);
        assert_eq!(s["required"], json!(["b", "c"]));
        assert_eq!(s["properties"]["b"]["enum"], json!(["x", "y"]));
        assert_eq!(s["properties"]["c"]["anyOf"][1]["type"], "null");
    }
}
