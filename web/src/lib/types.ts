// Shapes of the public API. docs/CONTRACT.md sections 6 and 12 to 15 are the source.

export type Role = 'viewer' | 'operator' | 'admin';
export type Scope = 'platform' | 'department' | 'workspace';
export type Classification = 'public' | 'internal' | 'confidential' | 'restricted';
export const CLASSIFICATIONS: readonly Classification[] = ['public', 'internal', 'confidential', 'restricted'];
export type ItemStatus = 'uploaded' | 'processing' | 'needs_review' | 'certified' | 'failed' | 'disposed';
export type ItemKind = 'audio' | 'video' | 'document' | 'image' | 'web';
export type StatementStatus = 'draft' | 'in_review' | 'read_back' | 'signed' | 'locked';

/** total: how many there are, of a list that the server keeps short. A page that shows fewer says so. */
export interface Page<T> { items: T[]; next: string | null; total?: number }
export interface PersonRef { id: string; name: string }

export interface Status {
  setup_required: boolean;
  version: string;
  ai: { configured: boolean; provider_host: string; is_google: boolean; tier: 'paid' | 'free'; enabled: boolean };
  mail: { configured: boolean; working: boolean };
  oidc_enabled: boolean;
  public_url: string;
}
export type MfaMethod = 'email' | 'totp';
export interface Enrolment { totp_uri: string; totp_secret: string }
/** The answer to a correct password, a finished setup or an accepted invitation: one more step is always needed. */
export interface LoginResult { next: 'email_code' | 'totp' | 'enrol_totp'; ticket: string; sent_to?: string; resend_after_s?: number; totp_uri?: string; totp_secret?: string }
export interface StepUpTicket { ticket: string; method: MfaMethod; sent_to?: string; resend_after_s?: number }
export interface StepUpProof { ticket: string; code: string }
export interface MailSettings {
  provider: 'none' | 'postmark' | 'smtp'; source: 'environment' | 'settings' | null; from: string; reply_to: string | null;
  postmark: { token_set: boolean; stream: string }; smtp: { host: string; port: number; username: string; password_set: boolean; security: 'starttls' | 'tls' };
  alert_notices: boolean; last_ok_at: string | null; last_error: string | null;
  /** False after a change made here, until a second system administrator approves it. */
  confirmed: boolean; changed_by: PersonRef | null; changed_at: string | null; may_confirm?: boolean;
}
export interface SignInSettings { local_login: 'all' | 'marked_only'; require_totp_for_platform_admins: boolean; platform_admins: number; platform_admins_with_totp: number }
export interface Egress { items: { kind: 'ai' | 'mail' | 'webhook' | 'web_import' | 'sign_in'; host: string; enabled: boolean; departments: string[] }[] }

export interface MyGrant { scope: Scope; department_id: string | null; workspace_id: string | null; role: Role }
export interface BreakGlass {
  id: string; department_id: string; department_name: string; user: PersonRef; reason: string;
  started_at: string; expires_at: string; ended_at: string | null;
}
export interface Me {
  user: { id: string; email: string; display_name: string; mfa_method: MfaMethod };
  grants: MyGrant[];
  break_glass: BreakGlass[];
  /** Departments that are closed to me until one of their admins confirms that a reset of my account was really mine. */
  suspended: { department_id: string; department: string; reason: ResetReason; since: string }[];
  admin_proposals: AdminProposal[];
  text_ai?: TextDestination[];
  organisation: string;
  session_id: string;
  sso: boolean;
}
/** The device is in a witness's or interpreter's hands: the session can do nothing but show one text and take one signature. */
export interface Handover { statement_id: string; version: number; role: 'witness' | 'interpreter'; ends_at: string; ends_with: 'password' | 'sso' }
export type ResetReason = 'password_reset' | 'mfa_reset';
export interface AccessRestoration {
  id: string; user: { id: string; display_name: string; email: string }; department_id: string; department: string; reason: ResetReason; reset_by: PersonRef; reset_at: string; may_approve: boolean;
}
export interface Session { id: string; created_at: string; last_seen_at: string; ip: string; user_agent: string; current: boolean }

export interface User {
  id: string; /** Null for whoever gives no access where this person has it. */ email: string | null; display_name: string; disabled: boolean; mfa_method: MfaMethod; local_allowed: boolean; sso: boolean;
  invited: boolean; created_at: string; last_sign_in_at: string | null;
  /** Who was shown the invitation link, until this person has changed their password themselves. */
  invite_seen_by?: PersonRef | null;
  /** Nobody has shown yet that this address belongs to the person. */
  email_unverified?: boolean;
}
export interface DepartmentSettings {
  ai_enabled: boolean; mask_before_ai?: boolean; describe_pictures?: boolean; picture_language?: "en" | "ms"; max_ai_classification: Classification; max_local_ai_classification?: Classification; second_opinion: boolean; retention_days: number | null;
  allow_self_certify: boolean; daily_cost_cap_usd: number | null; url_import_hosts: string[];
  /** The level already chosen when someone adds a file. Null, or missing from an older server: nothing is chosen. */
  default_classification?: Classification | null;
}
export interface Department {
  id: string; name: string; settings: DepartmentSettings; my_role: Role | null; created_at: string;
  /** "empty" has neither admin nor items; "orphaned" has items but nobody to give access to them. */
  admin_state: 'ok' | 'empty' | 'orphaned'; proposal: AdminProposal | null;
}
export interface AdminProposal {
  id: string; department_id: string; department: string; user: { id: string; display_name: string; email: string | null }; proposed_by: PersonRef; proposed_at: string;
  /** Null when a second system administrator has to approve it. */
  takes_effect_at: string | null;
  /** What it waits for: a second system administrator, a command on the server, or only time. */
  needs: 'second_admin' | 'server' | 'wait'; may_approve: boolean; may_object: boolean;
}
export interface Workspace {
  id: string; department_id: string; name: string; kind: 'project' | 'case'; reference: string | null;
  sealed: boolean; closed: boolean; item_count: number; my_role: Role; created_at: string;
}
export interface Grant {
  id: string; user: { id: string; display_name: string; /** Null for whoever gives no access here. */ email: string | null; /** Nobody has shown yet that this address belongs to the person. Null where the address is not told. */ email_unverified: boolean | null; /** An account of another system. */ service: boolean; invite_seen_by?: PersonRef | null }; scope: Scope; scope_id: string | null; role: Role;
  source: 'manual' | 'oidc'; rule: string | null; created_at: string; pending?: false;
}
/** Access offered to an address that the department does not know. Nobody is told whether an account has it: it becomes a grant at their next sign-in. */
export interface Offer extends Omit<Grant, 'user' | 'pending'> {
  user: { id: null; display_name: null; email: string; /** Whether the address has an account is not told. */ email_unverified: null; service: false; invite_seen_by: PersonRef | null }; pending: true; expires_at: string;
  /** The person signed in, but somebody else had seen the invitation link of the account: whoever may give this access confirms it first. */
  waits: 'invitation_seen' | null;
}
export interface OidcRule { id: string; group: string; scope: Scope; scope_id: string | null; role: Role; state: 'active' | 'pending' }
/** source: where the value in use comes from. A value saved in Settings wins over the environment. */
export type TextPurpose = 'translate' | 'summary' | 'extract' | 'statement_draft';
export interface TextDestination { name: string; local: boolean; confirmed: boolean; purposes: TextPurpose[] }
export interface Endpoint extends TextDestination { url: string; model: string; api_key?: string; has_key?: boolean; usd_per_million: number | null }
export interface AiSettings { endpoints?: Endpoint[]; configured: boolean; source: 'environment' | 'settings' | null; last4: string | null; tier: 'paid' | 'free'; enabled: boolean; webhooks_enabled: boolean; webhook_hosts: string[] }
export interface AiTest { ok: boolean; latency_ms: number; message: string }

/** Something that went wrong with a source without stopping the work. params holds numbers and page or track indexes, never content. */
export interface SourceWarning {
  id: string; code: string; serious: boolean; params: Record<string, unknown>; acknowledged_by: PersonRef | null; acknowledged_at: string | null; note: string | null;
}
export interface SourceWarningCount { code: string; serious: boolean; count: number }
export interface ItemSummary {
  id: string; workspace_id: string; department_id: string; title: string; kind: ItemKind; status: ItemStatus;
  stage: string | null; progress: number | null; error: { code: string; message: string } | null;
  classification: Classification; duration_ms: number | null; size: number; language_hints: string[]; languages_detected: string[];
  restricted: boolean; legal_hold: boolean; retention_until: string | null; created_by: PersonRef; created_at: string;
  certified_at: string | null; certified_by: PersonRef | null; open_warnings: number; /** The batch it came with. */ batch_id?: string | null;
}
/** Files that belong together (section 40 of the contract). The state of each is that of its item. */
export type FileState = 'missing' | 'received' | 'working' | 'ready' | 'failed' | 'stopped' | 'disposed';
export interface Batch {
  id: string; workspace_id: string; department_id: string; name: string; urgent: boolean; created_by: PersonRef; created_at: string; finished_at: string | null; stopped_at: string | null;
  files: number; size: number; counts: Record<FileState, number>; /** So many of the failed ones did not arrive whole and need the file again. */ send_again: number; cost_usd: number; estimate_usd: number | null; waits: { reason: 'cost_cap' | 'provider'; until: string } | null; /** I made it. */ can_send: boolean; my_role: Role;
}
/** The documentation that the server has with it. */
export interface DocSummary { id: string; title: string; audience: string }
export interface DocText extends DocSummary { /** Markdown, in English. */ text: string }
export interface BatchFile {
  id: string; n: number; state: FileState; item_id: string | null; /** For named people only, and I am not one of them. */ hidden: boolean; filename: string | null; title: string | null; reference: string | null;
  size: number; kind: ItemKind; classification: Classification; language_hints: string[]; sha256: string | null; error: { code: string; message: string } | null; stage: string | null; progress: number | null; /** Trying again needs the file. */ send_again: boolean;
}
export interface BatchDone { changed: number; send_again: number; not_allowed: number; batch: Batch }
export type SpeakerRole = 'officer' | 'witness' | 'interpreter' | 'other';
/** revision rises with another name or role and with every new pass. Whoever refers to a speaker names the one he saw. */
export interface Speaker { label: string; name: string | null; role: SpeakerRole | null; revision: number }
/** Of a file that is made once and kept. outdated: something it was made from has changed since; null when that was not recorded. differs names the parts. */
export interface Outdated { outdated: boolean | null; differs: string[] }
export interface RenditionSummary extends Partial<Outdated> { id: string; kind: RenditionKind; language: string; status: WorkStatus; /** Made from an earlier pass of the transcript, or it is not known from which. It can be read, and is not given out. Always stale as well. */ earlier: boolean; stale: boolean; created_at: string; warnings?: SourceWarning[] }
export interface StatementSummary { id: string; status: StatementStatus; language: string; template_name: string; version: number; created_at: string; supplementary_to: string | null; /** Of the present version; missing from an older server. */ signatures_done?: number; signatures_needed?: number; /** How many versions were sent back. */ sent_back?: number }
export interface ItemOptions { diarize: boolean; second_opinion: boolean; translate_to: string[] }
export interface Item extends ItemSummary {
  filename: string; mime: string; sha256: string; options: ItemOptions; speakers: Speaker[]; renditions: RenditionSummary[];
  statements: StatementSummary[]; acl: { id: string; display_name: string }[]; my_role: Role; last_edited_by: PersonRef | null;
  allow_self_certify: boolean; /** The newest ones. */ jobs: Job[]; jobs_total?: number; warnings: SourceWarning[];
  /** Rises with every change to the text, the speakers or their names. Certifying names the version that was read. */
  transcript_version: number;
  /** I changed something since it was last certified, so somebody else has to certify it. */
  worked_on_by_me: boolean;
  /** Who can certify it now. null for those who may not read who has access; missing from an older server. */
  certifiers?: PersonRef[] | null;
  /** null when the sender said nothing about it, or the item was disposed of. */
  capture?: Capture | null;
  /** Another value as soon as anything in the item has changed. Only to be sent back. */
  state: string;
  certification?: { id: string; note: string | null; open_marks: number | null; self_certified: boolean } | null;
  /** Only of an item that was disposed of. */
  disposal?: Disposal | null;
}
export type EndReason = 'microphone_lost' | 'recorder_stopped' | 'recorder_error' | 'storage_failed' | 'crashed' | 'device_asleep' | 'power_lost' | 'unknown';
export type MissingReason = 'microphone_muted' | 'storing_behind' | 'device_asleep' | 'crashed' | 'unknown';
/** Counted from the beginning without the pauses, as if nothing were missing. */
export interface Missing { start_ms: number; end_ms: number; reason: MissingReason }
/** What the recording device says about a recording. Nobody else has measured it. */
export interface SentCapture { started_at: string; ended_at: string; ended_by: 'person' | 'itself'; reason?: EndReason; missing: Missing[]; /** All pauses together, 0 when there was none; left out when nobody counted them. */ paused_ms?: number }
/** The same as the server gives it back. at_ms: the place in the file, and so in the transcript. */
export interface Capture { reported_by: 'device'; started_at: string; ended_at: string; ended_by: 'person' | 'itself'; reason: EndReason | null; missing: (Missing & { at_ms: number })[]; missing_ms: number; paused_ms?: number | null }
/** A word no time was found for has null times. */
export interface Word { t: string; s: number | null; e: number | null; d?: boolean; /** What another source has here; '' when it has nothing. */ alt?: string | null; alt_from?: string | null; /** The other reading of the word before covers this one too. */ alt_span?: boolean }
export interface OtherReading { at: number; count: number; text: string; disputed: boolean; alt: string | null; alt_from: string | null }
export interface Segment {
  id: string; idx: number; start_ms: number | null; end_ms: number | null; speaker: string | null; language: string | null;
  text: string; words: Word[]; locator: string | null; revision: number; edited: boolean; /** disagreement, no_timing, new_speaker_label, low_audio, second_request, text_layer_only, second_model_only, hidden_in_file, compare_with_original; a newer server may send others. */ flags: string[];
  /** Who made the present revision; null when that was the machine. Missing from an older server. */
  last_edit?: { by: PersonRef; at: string } | null;
}
/** open_marks: words in dispute that nobody has settled. */
export interface SegmentList { items: Segment[]; transcript_version: number; open_marks: number }
export interface UploadState { state?: 'receiving'; id: string; received: number[]; size: number; part_size: number; expires_at: string }
/** The answer for an upload that became an item, for seven days after. */
export interface UploadDone { state: 'complete'; item_id: string }
export interface Waveform { peaks: number[]; step_ms: number }
export interface ModelCallRef { id: string; model: string; purpose: string; host: string; at: string; prompt_id: string | null; prompt_version: string | null }
export interface Revision {
  rev: number; text: string; speaker: string | null; source: 'machine' | 'human'; author: PersonRef | null; at: string;
  reason: string | null; model_call: ModelCallRef | null; other_readings?: OtherReading[];
}
export interface Lineage {
  source: { item_id: string; sha256: string; start_ms: number | null; end_ms: number | null; locator: string | null };
  revisions: Revision[];
  certified: { by: PersonRef; at: string; note: string | null; open_marks?: number } | null;
}
/** segment_id is null when only the title matched. */
export interface SearchHit { item_id: string; title: string; segment_id: string | null; start_ms: number | null; snippet: string; similar?: boolean }

export type RenditionKind = 'translation' | 'summary' | 'extraction' | 'translated_file';
export type WorkStatus = 'queued' | 'running' | 'done' | 'failed' | 'cancelled';
export interface Rendition extends RenditionSummary {
  model: string | null;
  error?: { code: string; message: string } | null;
  segments?: { segment_id: string; text: string; edited: boolean; revision: number; /** Which wording of the passage it was made from. */ source_revision?: number; /** Made from an earlier wording of the passage. */ stale?: boolean }[];
  /** The passages where the correction of a person was not taken over from the translation before, because the original has changed since. */
  corrections_left?: string[];
  /** The passages whose translation has other numbers than the original. A line that a person corrected since is left out. */
  numbers_differ?: string[];
  /** How many points or facts were left out because they named no place in the source. */
  discarded?: number;
  /** How many places the machine named that do not exist, also in entries that were kept. */
  invented?: number;
  points?: { text: string; segment_ids: string[] }[];
  entities?: { type: string; text: string; segment_ids: string[] }[];
  gaps?: { question: string; why: string }[];
  file?: { name: string; size: number; sha256: string } | null;
}

export interface LineRevision { rev: number; text: string; source: 'machine' | 'human'; author: PersonRef | null; at: string }

export interface HeaderField { key: string; label: string; required: boolean }
export interface Template {
  id: string; name: string; language: string; style: 'qa' | 'narrative'; header_fields: HeaderField[]; opening: string; closing: string;
  built_in: boolean; department_id: string | null;
}
export interface Block {
  id: string; type: 'qa' | 'para'; question?: string; answer?: string; text?: string; segment_ids: string[]; origin: 'ai' | 'human';
  /** It rests on words of the recording that belong to no known voice, and nobody has settled whose they are. The server works it out for each answer. */
  speaker_unknown?: true;
  speaker_confirmed?: { by: PersonRef; at: string; how: 'confirmed' | 'rewritten' | 'readback' };
}
export type ReadbackMethod = 'officer_read' | 'interpreter' | 'self_read';
export interface Readback {
  language: string; method: ReadbackMethod; interpreter_name: string | null;
  corrections: { block_id: string; before: string; after: string }[]; at: string; by: PersonRef;
}
export type SignerRole = 'witness' | 'officer' | 'interpreter';
export interface Signature { id: string; signer_name: string; signer_role: SignerRole; method: 'drawn' | 'thumbprint'; image_png_base64: string; consent_text: string; signed_at: string; recorded_by?: PersonRef;
  /** Whether the officer had handed the device over. null when that was not recorded yet; missing from an older server. */
  handed_over?: boolean | null }
export type SendBackCode = 'signer_refused' | 'signer_unavailable' | 'signature_invalid' | 'text_wrong' | 'speaker_unclear' | 'other';
/** With these it is said whose signature it is about. */
export const aboutSigner = (c: SendBackCode) => c === 'signer_refused' || c === 'signer_unavailable' || c === 'signature_invalid';
/** A version that was read back or signed and then sent back, with what was given on it. */
export interface SentBack { version: number; by: PersonRef; at: string; /** null only from before there were codes. */ code: SendBackCode | null; signer: SignerRole | null; reason: string | null; content_sha256: string; readback: Readback | null; signatures: Signature[] }
export interface Statement {
  id: string; item_id: string; item_title: string; classification: Classification; language: string; my_role: Role;
  status: StatementStatus; template: Template; header: Record<string, string>; blocks: Block[]; version: number;
  readback: Readback | null; signatures: Signature[]; gaps: { question: string; why: string }[]; supplementary_to: string | null;
  drafting: Job | null; locked_at: string | null; sha256: string | null; returned_reason: string | null; worked_on_by_me: boolean;
  /** Who can lock it. null for those who may not read who has access; missing from an older server. */
  lockers?: PersonRef[] | null;
  /** Oldest first; missing from an older server, as are the next four. */
  sent_back?: SentBack[];
  /** Earlier versions that were read back through an interpreter, when the present one was read back without. */
  interpreter_dropped?: number[];
  marks_removed?: MarkRemoved[]; speaker_named?: SpeakerNamed[];
  /** The other statements of the same item that are not locked. */
  other_unlocked?: OtherStatement[];
  /** The same at the moment of the lock. null before it, and for locks from before this was kept. */
  other_unlocked_at_lock?: OtherStatement[] | null;
  /** Signatures of a witness or an interpreter that were not made on a device that was handed over, or nobody knows (null). Versions that were sent back come first. */
  signed_without_handover?: { version: number; signature_id: string; signer_role: SignerRole; signer_name: string; handed_over: false | null }[];
}
export interface OtherStatement { id: string; status: StatementStatus; version: number; template_name: string; language: string }
/** A part whose speaker was not known was taken out, or lost its passage. moved_to: the parts that carry the mark now. */
export interface MarkRemoved { block_id: string; segment_ids: string[]; by: PersonRef; at: string; version: number; how: 'block_removed' | 'link_removed'; moved_to: string[]; confirmed: boolean }
/** Somebody named the speaker of a passage while this statement rested on it. */
export interface SpeakerNamed { segment_id: string; block_ids: string[]; speaker: string; version: number; by: PersonRef; at: string }
/** What a witness or interpreter is shown on the handed-over device: the text, and nothing about where it came from. */
export interface Signing {
  id: string; version: number; classification: Classification; language: string; template: Pick<Template, 'name' | 'header_fields' | 'opening' | 'closing'>; header: Record<string, string>;
  blocks: Pick<Block, 'id' | 'type' | 'question' | 'answer' | 'text'>[]; suggested_name: string | null; signed: boolean;
}
export interface StatementVersion { version: number; at: string; author: PersonRef; reason: string | null; sha256: string; sent_back?: SentBack | null }

export interface Job extends Partial<Outdated> {
  id: string; item_id: string | null; kind: string; status: WorkStatus; stage: string | null; progress: number;
  error: { code: string; message: string } | null; created_at: string; finished_at: string | null;
  result: { name: string; size: number; sha256: string } | null;
  /** What the check of the audit logs found before an evidence pack was made. Null for other jobs and for packs from before it was recorded. Read it with resultOf. */
  audit_check?: AuditCheck | null;
  /** What the comparison of the records in an evidence pack with the audit log found. Null as above. Read it with resultOf. */
  record_check?: RecordCheck | null;
  /** The provider has asked for patience: the work goes on by itself then. */
  waits_until?: string | null;
}
export interface RecordCheck { seq: number; problems: string[]; not_checked: string[] }
/** The signed certificate of a disposal. Not valid: certificate, item and audit log do not say the same. */
export interface Disposal { certificate: Record<string, unknown> | null; signature: string | null; /** False while a file still waits to be removed. */ files_removed: boolean; valid: boolean; problems: string[] }
export interface ChainCheck { valid: boolean; problem: AuditProblem | 'not_checked' | null; broken_at: number | null }
export interface AuditCheck { checked_at: string; department: ChainCheck; platform: ChainCheck }
export type ExportFormat = 'docx' | 'pdf' | 'txt' | 'json' | 'srt' | 'vtt' | 'evidence_pack' | 'section90a_pdf' | 'disposal_certificate';
export interface GlossaryTerm { id: string; department_id: string; term: string; language: string; translations: Record<string, string>; note: string | null; classification: Classification }

export interface AuditEntry {
  seq: number; at: string; department_id: string | null; actor: PersonRef | null; actor_kind: 'user' | 'service' | 'server' | 'system'; /** The name, also of someone who worked on the server itself: "server operator (root)". */ actor_name?: string | null;
  action: string; object_type: string | null; object_id: string | null; detail: Record<string, unknown>;
  request_id: string | null; entry_hash: string; prev_hash: string;
}
export interface AuditVerify { valid: boolean; entries: number; broken_at: number | null; checkpoints: number; last_checkpoint_at: string | null; problem: AuditProblem | null }
export type AuditProblem = 'entry_changed' | 'shortened' | 'no_checkpoint' | 'checkpoint_missing';
export interface ModelCall {
  masking?: { masked:boolean; counts?:Record<string,number>; finder?:string; rules?:string } | null;
  id: string; at: string; purpose: string; provider: string; host: string; model: string; prompt_id: string | null; prompt_version: string | null;
  prompt_sha256: string | null; /** Null, like the item, the job, the other fingerprints and the person, for platform roles. */ input_sha256: string | null; output_sha256: string | null; input_tokens: number | null; output_tokens: number | null;
  audio_ms: number | null; cost_usd: number | null; latency_ms: number | null;
  /** "sent" means that no outcome was ever recorded. */
  status: 'ok' | 'error' | 'refused' | 'sent'; request_sha256: string | null;
  policy_decision: 'allowed' | 'denied'; policy_reason: string | null; job_id: string | null; item_id: string | null; user: PersonRef | null;
}
export interface SigningKey { fingerprint: string; public_key: string; since: string }
export interface PromptEntry { id: string; purpose: string; version: string; sha256: string; text: string; model: string }
export interface Governance {
  models: { model: string; host: string; purposes: string[]; calls: number; cost_usd: number; last_used_at: string | null }[];
  departments: { id: string; name: string; settings: DepartmentSettings; calls: number; refused: number; cost_usd: number; cost_today_usd: number; admins: { id: string; name: string; platform_admin: boolean }[] }[];
  review: { needs_review: number; certified: number; segments: number; segments_edited: number; words: number; words_disagreed: number };
  break_glass: BreakGlass[];
  chains: { department_id: string | null; name: string; valid: boolean | null; entries: number; checked_at: string | null }[];
  retention: { overdue: number; due_30_days: number; on_hold: number; items: { id: string; retention_until: string; legal_hold: boolean }[] };
}
export interface SystemEvent { id: string; at: string; level: 'info' | 'warn' | 'error'; component: string; event: string; ids: Record<string, string>; message: string }
export interface HealthPart { ok: boolean; message: string | null }
export interface SystemHealth {
  pii?: {queue:number; seconds:number} | null;
  search?: { missing: number; failures: number; damaged: number };
  api: HealthPart & { version: string; uptime_s: number };
  database: HealthPart;
  storage: HealthPart & { free_bytes: number; total_bytes: number };
  workers: { id: string; ok: boolean; last_seen_at: string; current_job: string | null; sandbox: { complete: boolean; message: string | null } | null }[];
  endpoints?: { name: string; ok: boolean; last_call_at: string | null }[];
  google: HealthPart & { last_call_at: string | null };
  backup: HealthPart & { last_at: string | null };
  chain: HealthPart & { last_verified_at: string | null };
  queue: { depth: number; oldest_wait_s: number | null };
  untrusted_proxy: { address: string } | null;
  /** The signed ends of the audit logs, saved outside the database once a day: to a folder, by mail, or nowhere. Not ok when that failed for two days, or when a log does not match them. */
  heads: HealthPart & { folder: boolean; mail: boolean; last_saved_at: string | null; last_compared_at: string | null };
}
export interface Alert {
  id: string; kind: string; severity: 'warning' | 'critical'; message: string; department_id: string | null; raised_at: string; resolved_at: string | null;
  acknowledged_at: string | null; acknowledged_by: PersonRef | null; note: string | null; can_acknowledge: boolean;
  /** How the emergency access was used; only for alerts of that kind. */
  emergency?: { break_glass_id: string; started_at: string; ended_at: string | null; minutes: number; items_opened: number } | null;
}
/** Open ones first, the serious before the others. The two numbers count all that are open, on every page. */
export interface AlertPage extends Page<Alert> { open?: number; unacknowledged?: number }
export interface FileCheck { sha256: string; size: number; /** What was looked through; missing from an older server, which knew no reports. */ searched?: string[]; matches: { type: 'item' | 'export' | 'rendition' | 'translated_file' | 'report'; item_id: string | null; report_id?: string | null; title: string; name: string; at: string }[]; total?: number }

export type KeyScope = 'items:read' | 'items:write' | 'transcripts:read' | 'renditions:write' | 'exports:read' | 'reports:read' | 'audit:read';
export const KEY_SCOPES: readonly KeyScope[] = ['items:read', 'items:write', 'transcripts:read', 'renditions:write', 'exports:read', 'reports:read', 'audit:read'];
export interface ApiKey { id: string; name: string; prefix: string; scopes: KeyScope[]; allowed_cidrs: string[]; created_at: string; expires_at: string; last_used_at: string | null; revoked_at: string | null }
export interface ServiceAccount { id: string; name: string; description: string; disabled: boolean; created_at: string; keys: ApiKey[]; grants: Grant[] }
export type WebhookEvent = 'item.needs_review' | 'item.certified' | 'item.failed' | 'statement.locked' | 'export.ready' | 'batch.finished';
export const WEBHOOK_EVENTS: readonly WebhookEvent[] = ['item.needs_review', 'item.certified', 'item.failed', 'statement.locked', 'export.ready', 'batch.finished'];
export interface Webhook { id: string; department_id: string; url: string; events: WebhookEvent[]; created_at: string; last_delivery: { ok: boolean; at: string } | null }
export interface WebhookDelivery { id: string; event: WebhookEvent | 'test'; at: string; attempt: number; status_code: number | null; ok: boolean; error: string | null }

export interface DayCount { day: string; count: number }
export interface Spread { median_s: number | null; p90_s: number | null }
export interface PlatformDashboard {
  from: string; to: string; definitions: Record<string, string>;
  departments: number; active_users: number; items_by_day: DayCount[]; audio_hours_by_day: { day: string; hours: number }[];
  queue: { depth: number; oldest_wait_s: number | null };
  jobs: { kind: string; ok: number; failed: number; median_s: number | null; p90_s: number | null }[];
  ai: { model: string; department_id: string | null; department: string; calls: number; input_tokens: number; output_tokens: number; cost_usd: number }[];
  storage_bytes: number; chains: { valid: number; broken: number; unchecked: number }; open_break_glass: number; failed_sign_ins: number; source_warnings: SourceWarningCount[];
}
export interface WorkDashboard {
  from: string; to: string; definitions: Record<string, string>;
  items_by_status: { status: ItemStatus; count: number }[]; items_by_kind: { kind: ItemKind; count: number }[];
  audio_hours: { day: string; language: string; hours: number }[];
  turnaround: { upload_to_draft: Spread; draft_to_certified: Spread };
  backlog: { bucket: '0-1d' | '1-3d' | '3-7d' | '7d+'; count: number }[];
  corrections_per_100_words: { language: string; value: number; words: number }[];
  disagree_rate: number | null;
  cost: { today_usd: number; period_usd: number; daily_cap_usd: number | null };
  statements_by_status: { status: StatementStatus; count: number }[];
  retention_due_30_days: number; source_warnings: SourceWarningCount[];
  reviewers: { user: PersonRef; waiting: number; certified: number }[];
  /** How many there are: at most 50 are listed. 0 for people who may not see who did how much. */
  reviewers_total: number;
}
export type ReportKind = 'usage_and_cost' | 'turnaround_and_backlog' | 'transcription_quality' | 'ai_register_and_use' | 'access_review'
  | 'audit_activity' | 'retention_and_disposal' | 'evidence_status' | 'security_events';
export type ReportFormat = 'pdf' | 'xlsx' | 'csv' | 'json';
export interface ReportType { kind: ReportKind; scopes: Scope[]; formats: ReportFormat[] }
export interface ReportRun {
  id: string; kind: ReportKind; format: ReportFormat; scope_name: string; from: string; to: string; status: WorkStatus; error: { code: string; message: string } | null;
  run_by: PersonRef | null; schedule_id: string | null; created_at: string; size: number | null; sha256: string | null;
}
export interface ReportParams { department_id?: string; workspace_id?: string }
export interface ReportSchedule { id: string; kind: ReportKind; params: ReportParams; scope_name: string; cadence: 'weekly' | 'monthly'; format: ReportFormat; next_run_at: string; created_by: PersonRef; last_run_at?: string | null; last_error?: string | null }

/** Server-sent events on GET /events. */
export type LiveEvent =
  | { type: 'job'; job: Job }
  | { type: 'item'; item_id: string; workspace_id: string; status: ItemStatus; stage: string | null; progress: number | null; by?: string | null; batch_id?: string | null }
  | { type: 'statement'; statement_id: string; item_id: string; status: StatementStatus }
  | { type: 'alert'; alert_id: string };

export interface Picture {
  revisions: { state: string; by: PersonRef | null; at: string; reason: string | null; title: string; description: string }[];
  id: string; places: string[]; blob_id: string | null; outcome: string; reason: string | null;
  revision?: number; state?: 'unreviewed' | 'confirmed' | 'corrected' | 'rejected'; by?: PersonRef;
  title?: string; description?: string;
}
export interface PictureSet {
  set_id: string | null; items: Picture[]; tiny: number; enabled: boolean; running: boolean; unreviewed: number;
}
