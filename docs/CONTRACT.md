# Echoes prototype: build contract

This is the shared contract between the API (Rust), the worker (Python) and the web app (TypeScript).
If you need to change it, change this file in the same edit as the code, and keep the change small.

## 0. Ground rules

- Product name: **Echoes**. Maker: **Ordinexis**.
- Everything is used from a browser. No runtime CDN, font, analytics or telemetry calls. All libraries
  are installed at build time from lock files and served by us.
- AI uses Google's Gemini API by default or configured text endpoints, called **only** from the API process (the "model
  broker"). The worker and the database have no internet route.
- Docker Compose is the primary deployment. The same three programs also run on bare metal under systemd,
  so nothing may assume a container: all paths, ports and secrets come from environment variables.
- Never log or audit content (transcript text, titles, file names, prompts, model output). Log ids,
  counts and SHA-256 values.
- No placeholder features. A button that exists must work. If something is not built, leave it out.
- Source of truth for Google behaviour: https://ai.google.dev/gemini-api/docs/transcribe.md.txt and
  https://ai.google.dev/api/interactions-api.md.txt

## 1. Processes and configuration

| Process | Path | Listens |
|---|---|---|
| api | crates/api | ECHOES_BIND (public, default 0.0.0.0:8400; serves /api/v1 and the web build), ECHOES_INTERNAL_BIND (worker API, default 127.0.0.1:8401) |
| worker | workers/ | nothing; polls the internal API |
| postgres | image postgres:18.7-alpine | private network only |

Environment: DATABASE_URL (role echoes_app), DATABASE_OWNER_URL (role echoes_owner, migrations only),
ECHOES_MASTER_KEY (base64, 32 bytes) or ECHOES_MASTER_KEY_FILE, ECHOES_WORKER_SECRET (or _FILE),
ECHOES_DATA_DIR, ECHOES_WEB_DIR, ECHOES_PUBLIC_URL, ECHOES_MAX_UPLOAD_MB (default 2048),
GEMINI_API_KEY (optional; can be entered in the UI), GOOGLE_API_BASE (default
https://generativelanguage.googleapis.com), ECHOES_MODEL_TRANSCRIBE (gemini-transcribe-1),
ECHOES_MODEL_TEXT (gemini-helium), OIDC_ISSUER, OIDC_CLIENT_ID, OIDC_CLIENT_SECRET, OIDC_MFA_ACR/AMR rule,
ECHOES_SETUP_TOKEN (first-run). Worker: ECHOES_INTERNAL_URL, ECHOES_WORKER_SECRET, ECHOES_WORK_DIR.

Deployment hooks:
- Every secret variable also accepts NAME_FILE (path to a file holding the value; trailing newline trimmed), including DATABASE_URL and DATABASE_OWNER_URL.
- ECHOES_TRUSTED_PROXIES: comma-separated CIDRs. X-Forwarded-For and X-Forwarded-Proto are honoured only from these addresses.
- The API applies migrations at start with DATABASE_OWNER_URL, then drops that connection.
- "echoes-api healthcheck" exits 0 or 1 (images have no curl). "echoes-api verify-audit" walks every chain and exits non-zero if one is broken.
- Backups write ECHOES_DATA_DIR/last_backup.json {"at": RFC 3339, "ok": bool, "bytes": n}; health and alerts read it.
- Blobs live under ECHOES_DATA_DIR/blobs.
- The worker writes its own liveness file ECHOES_WORK_DIR/alive (from 0.3.0 on alive-ID, section 40) after each loop, for container and systemd checks.

The API refuses to start with a missing or malformed master key, or when the app role can bypass RLS.

## 2. Access model

- Scopes: platform, department, workspace (a workspace has kind "project" or "case"). Roles in each scope:
  viewer < operator < admin. A grant is (user, scope, scope id, role).
- A department grant applies to all its workspaces, except workspaces flagged "sealed", which need a
  direct workspace grant. A workspace grant gives access only to that workspace.
- Platform grants give **no** content access. A platform admin can open break-glass: reason (min 20 chars),
  department, max 60 minutes, fresh TOTP. It gives department viewer for that time, is audited on both the
  platform and the department chain, and shows a banner to the user and a notice to department admins.
- Items can be "restricted": then only users on the item's access list, plus workspace admins, can open it.
- Items a user cannot open return 404, not 403.
- Certifying, locking, legal hold and disposal need workspace admin (or department admin).
- Maker-checker: the person who last edited a transcript or statement may not be its certifier unless the
  department setting allow_self_certify is on. When it is on and used, the audit entry says so.
- The audit log of a department (/audit, /audit/export, /audit/verify, /audit/heads, /audit/checkpoint, /model-calls) and what is
  drawn from it is for admins of that department. Viewers and operators, and break-glass, read the shared items and not who did
  what with them. Platform viewers and above read the platform's log, and model calls without what leads to an item (section 27).

## 3. Security

- Local sign-in: email + password (argon2id, min 12 chars) + TOTP. TOTP is mandatory; no session has content access
  before MFA. TOTP steps cannot be replayed. Lockout with backoff. Sign-in rate limits.
- OIDC (Authentik): code flow + PKCE, state, nonce, JWKS signature, issuer and audience checks. The id_token must
  show MFA by the configured rule, otherwise Echoes asks for its own TOTP. Group claims map to grants through
  oidc_group_rules; grants from OIDC are re-synchronised at each sign-in.
- Sessions: opaque random token in cookie echoes_session (HttpOnly, SameSite=Lax, Secure when public URL is https),
  only its SHA-256 stored. Idle 30 min, absolute 12 h. Listed and revocable by the user and by platform admins.
- CSRF: every non-GET request to /api/v1 needs header "X-Echoes: 1", and Origin must match when present. Exceptions: API keys, and the logout notice of the sign-in service (section 26).
- Headers: strict CSP (self only; blob: for media and images), nosniff, frame-ancestors none, no-referrer,
  Permissions-Policy microphone=(self).
- Encryption: master key -> department key -> item key. AES-256-GCM with associated data naming table, column, row and
  item, so ciphertext cannot be moved. Sealed: titles, file names, segment and revision text, words, speaker names,
  rendition content, statement content, signatures, glossary terms, workspace names, connector secrets, Gemini key, TOTP secrets.
- Blobs: encrypted in 1 MiB chunks (nonce per chunk; associated data = blob id, chunk index, last-chunk flag) so Range
  requests work and truncation is detected. The plaintext SHA-256 is computed during upload.
- RLS: ENABLE and FORCE on every table holding department data. Policy compares department_id with the transaction
  setting app.departments (comma-separated uuids). Every request runs in one transaction with that set locally.
- Append-only (trigger raises on UPDATE/DELETE, and privileges revoked): audit_log, segment_revisions, model_calls,
  statement_versions, signatures, audit_checkpoints. Disposal removes content by destroying the item key and
  blobs and nulling mutable sealed columns; the append-only rows stay but become unreadable.

## 4. Data model (tables)

users, sessions, invites, departments(wrapped_dek, settings), workspaces, grants, oidc_group_rules, break_glass,
blobs, items(wrapped_key, classification, status, legal_hold, restricted, retention_until, disposed_at), item_acl,
speakers, segments, segment_revisions, renditions, rendition_segments, templates, statements, statement_versions,
readbacks, signatures, glossary_terms, jobs, model_calls, audit_log, audit_checkpoints, system_events, settings.

Classification: public < internal < confidential < restricted.
Item status: uploaded -> processing -> needs_review -> certified; failed; disposed. Statement status:
draft -> in_review -> read_back -> signed -> locked (locked is final; a correction creates a new supplementary statement).

Every segment keeps its first machine text for ever as revision 1. An edit adds a revision with author, time, optional
reason. Every machine revision names the model_call that made it.

## 5. Audit, evidence and governance

- audit_log: per-department chain plus one platform chain. body_hash = SHA-256 over (department, actor,
  action, object type, object id, canonical detail, unix ms, request id); entry_hash = SHA-256 over (seq, prev_hash, body_hash). Fields are joined
  with a newline, empty when absent. Two levels, so that an extract for one item can prove its place in the chain while showing only the body_hash of
  other entries. actor is "user:<id>", "service:<id>", "worker" or "system". Written in the same transaction as the change. Repeated views of the
  same part of an item by the same person are audited once per 5 minutes.
  Reads of content are audited too: item.view, blob.download, export.download, search.
- Every hour, and on demand, a checkpoint signs each chain head with the installation's Ed25519 key.
- verify walks a chain, recomputes every hash and checks every checkpoint signature.
- model_calls: purpose, provider, host, model, prompt id + version + SHA-256, input SHA-256, output SHA-256, tokens, audio ms,
  estimated cost, latency, status, policy decision and reason, job, item, user who asked. Refused calls are recorded too.
- Policy gate before every call, in this order: AI on for the installation; key present; AI on for the department;
  item classification <= department max_ai_classification (default internal); when the declared key tier is "free",
  nothing above public (Google uses free-tier content to improve its products); daily department cost cap.
- Every Google call sends "store": false (Interactions keeps requests 55 days otherwise). Audio and images are sent
  inline as base64, never through the Files API.
- Prompts live in the API as a versioned registry shown read-only in the UI. The worker names a purpose and sends data; it
  cannot send a prompt. Prompts tell the model that the material is data, not instructions.
- system_events: structured operational log (level, component, event, ids, message without content), viewable by platform roles.
- Lineage: for any segment, translation line, summary point or statement answer the UI can show: source file
  hash -> audio time range or document position -> model call -> machine text -> each human revision -> certified by.
- Evidence pack (ZIP): original file; transcript (PDF/A, DOCX, JSON); full revision history; statement PDF if any; model calls;
  audit extract for the item with chain proof; Section 90A particulars sheet (facts filled in, declaration left blank for the
  responsible officer, marked as needing legal review); manifest.json (path, size, sha256 for all files);
  manifest.sig (Ed25519) and public key; VERIFY.html that checks the pack offline in a browser, and verify.py.
- Retention: department default days; legal hold always wins. Disposal needs admin + reason and produces a disposal certificate.
- Governance page: AI register (models, purposes, prompt versions), policy per department, usage and cost, human-review rates,
  open break-glass, chain status, items past retention, disagreement rate.

## 6. Public API (/api/v1)

JSON. Times are RFC 3339 strings, ids are UUID strings, media times are integer ms. Lists return {"items":[...],"next":cursor|null}
with ?cursor=&limit=. Errors: {"error":{"code":"snake_case","message":"plain sentence","request_id":"..."}}.

Setup and session
- GET  /status -> {setup_required, version, ai:{configured, provider_host, is_google, tier, enabled}, oidc_enabled, public_url}
- POST /setup {setup_token, organisation, email, display_name, password} -> {totp_uri, totp_secret, enrol_token}
- POST /auth/login {email,password} -> {next:"totp"|"enrol_totp", ticket, totp_uri?, totp_secret?}
- POST /auth/totp {ticket, code} -> sets cookie, {me}
- POST /auth/invite/accept {token, password} -> {ticket, totp_uri, totp_secret} (then /auth/totp)
- GET  /auth/oidc/start , GET /auth/oidc/callback , POST /auth/oidc/backchannel-logout (from the provider, section 26)
- POST /auth/logout ; GET /me -> {user:{id,email,display_name}, grants:[{scope,department_id,workspace_id,role}], break_glass:[...], organisation, session_id}
- GET /me/sessions ; DELETE /me/sessions/{id} ; POST /me/password {current,new}

Administration
- GET/POST /users ; PATCH /users/{id} {display_name?,disabled?} ; POST /users/{id}/invite -> {invite_url} (shown once; no e-mail) ;
  POST /users/{id}/reset-mfa ; DELETE /users/{id}/sessions
- GET/POST /departments ; PATCH /departments/{id} {name?, settings?}
  settings: {ai_enabled, max_ai_classification, second_opinion, retention_days, allow_self_certify, daily_cost_cap_usd, url_import_hosts:[...]}
- GET/POST /workspaces?department_id= ; PATCH /workspaces/{id} {name?, reference?, sealed?, closed?}
- GET /grants?scope=&id= ; POST /grants {email|user_id, scope, scope_id, role} ; DELETE /grants/{id}
- GET/POST/DELETE /oidc-rules
- POST /break-glass {department_id, reason, minutes, totp} ; POST /break-glass/{id}/end ; GET /break-glass
- GET/PATCH /settings/ai {gemini_api_key?, tier:"paid"|"free", enabled} (key is write-only; GET says only configured + last 4) ;
  POST /settings/ai/test -> {ok, latency_ms, message}

Items
- GET  /items?workspace_id=&kind=&status=&q=&classification= (q matches decrypted titles) ; item summary:
  {id, workspace_id, department_id, title, kind, status, stage, progress, error, classification, duration_ms, size, language_hints,
   languages_detected, restricted, legal_hold, retention_until, created_by:{id,name}, created_at, certified_at, certified_by}
- POST /items (multipart: file, then fields workspace_id,title?,classification,language_hints (comma), source upload|recording,
  client_sha256?, options JSON {diarize, second_opinion, translate_to:[...]}, capture? JSON as in section 29) -> item. Fields must come before the file part.
  If client_sha256 is sent and differs, reject with hash_mismatch.
- POST /items/url {workspace_id,url,classification}: only hosts the department allows; https; private address ranges blocked after DNS
  resolution with the connection pinned to the checked address; redirects re-checked; 20 MB limit.
- GET /items/{id} -> summary + {filename, mime, sha256, options, speakers:[{label,name,role}], renditions:[...], statements:[...], acl, my_role, jobs:[...],
  certifiers:[{id,name}]|null} (who can certify it now, section 27)
- PATCH /items/{id} {title?, classification?, restricted?, legal_hold?, retention_until?, reason?}
- PUT /items/{id}/acl {user_ids:[...]} ; PUT /items/{id}/speakers [{label,name,role,expected_revision}] (section 39) role: officer|witness|interpreter|other
- POST /items/{id}/reprocess {options} ; POST /items/{id}/certify {note?} ; POST /items/{id}/reopen {reason} ; POST /items/{id}/dispose {reason}
- GET /items/{id}/media (playback version, Range) ; GET /items/{id}/original (download) ; GET /items/{id}/waveform -> {peaks:[0..1], step_ms}
- GET /items/{id}/segments -> {items:[{id, idx, start_ms, end_ms, speaker, language, text, words:[{t,s,e,d?}], locator, revision, edited, flags:[...], last_edit:{by:{id,name}, at}|null}]}  (last_edit: section 29)
  words: t text, s start ms, e end ms, d = true when the second model, or the neighbouring part of a long recording, disagreed. flags: disagreement, no_timing, new_speaker_label, low_audio.
- PATCH /segments/{id} {text?, speaker?, reason?, expected_revision} -> segment (409 revision_conflict when stale)
- POST /segments/{id}/split {at_char, at_ms, expected_revision} ; POST /segments/{id}/merge-next {expected_revision, next_id, expected_next_revision} (section 39)
- GET /segments/{id}/lineage -> {source:{item_id,sha256,start_ms,end_ms,locator}, revisions:[{rev,text,speaker,source,author,at,reason,model_call}], certified}
- GET /search?q=&department_id= : decrypts and scans what the caller may open, bounded; returns {items:[{item_id,title,segment_id,start_ms,snippet}], truncated}

Renditions
- POST /items/{id}/renditions {kind: translation|summary|extraction|translated_file, language} -> rendition (queued)
- GET /renditions/{id} -> {id,kind,language,status,stale,created_at,model, segments:[{segment_id,text,edited}] | points:[{text,segment_ids}] |
  {entities:[{type,text,segment_ids}],gaps:[{question,why}]} | file:{name,size,sha256}}
- PATCH /renditions/{id}/segments/{segment_id} {text} ; GET /renditions/{id}/file
- stale = a source segment changed after the rendition was made.

Statements
- GET /templates ; POST/PATCH /templates (department admin). Built in: Witness statement (Q&A), Narrative statement, Interview record; each in English and Malay.
  template = {id,name,language,style:"qa"|"narrative", header_fields:[{key,label,required}], opening, closing}
- POST /items/{id}/statements {template_id, language, ai_draft:bool} ; GET /statements/{id} ->
  {id,item_id,status,template,header:{...},blocks:[{id,type:"qa"|"para",question?,answer?,text?,segment_ids:[],origin:"ai"|"human",speaker_unknown?,speaker_confirmed?}],version,readback?,signatures:[...],gaps:[...],supplementary_to?,lockers:[{id,name}]|null}
- PUT /statements/{id} {header,blocks,expected_version} (draft, in_review) ; POST /statements/{id}/submit ; POST /statements/{id}/return {reason?, code?, signer?, expected_version, expected_signatures} (sections 30, 39)
- POST /statements/{id}/confirm-speaker {expected_version, block_id} (draft, in_review; operator): section 28
- POST /statements/{id}/readback {language, method:"officer_read"|"interpreter"|"self_read", interpreter_name?, corrections:[{block_id,before,after}], confirmed:true}
- POST /statements/{id}/sign {signer_name, signer_role:"witness"|"officer"|"interpreter", method:"drawn"|"thumbprint", image_png_base64, consent_text} (who may sign where: section 32)
- POST /statements/{id}/lock (needs the signatures of witness and officer, and of the interpreter when read back through one: section 29) ; GET /statements/{id}/versions ; POST /statements/{id}/supplementary

Exports, jobs, oversight
- POST /items/{id}/exports {format: docx|pdf|txt|json|srt|vtt|evidence_pack, rendition_id?, statement_id?} -> job ; GET /exports/{job_id}/file
- GET /jobs/{id} ; POST /jobs/{id}/cancel ; POST /jobs/{id}/retry ; GET /events (server-sent events: job and item changes the user may see)
- GET/POST/DELETE /glossary?department_id= {term, language, translations:{lang:text}, note}
- GET /audit?department_id=&platform=&action=&actor=&object_id=&from=&to= ; GET /audit/export (CSV or JSON) ; GET /audit/verify?department_id= ->
  {valid, entries, broken_at, checkpoints, last_checkpoint_at} ; POST /audit/checkpoint. A department's: its admins only
- GET /model-calls?department_id=&item_id=&purpose= ; GET /governance/overview?department_id= ; GET /governance/prompts
- GET /system/events (platform) ; GET /system/health (platform) ; GET /healthz , GET /readyz (no auth, no detail)
- POST /verify-file (multipart file; streams, computes SHA-256, says whether it matches an item or export the caller may see)

## 7. Worker API (internal port, never public)

- POST /internal/jobs/claim, Authorization: Bearer ECHOES_WORKER_SECRET, {worker_id, kinds:[...], capabilities?:{landlock:bool}} -> 204 or {job:{id,kind,params,attempt}, token, context}
  The token is random, single job, expires with the lease (120 s, extended by heartbeat). All calls below use it.
- context for each kind carries the plaintext the job needs (segments, statement, template, glossary) so the worker never sees keys or the database.
- POST /internal/job/heartbeat {progress 0..1, stage} -> {cancelled}
- GET /internal/job/blobs/{id} (only blobs of this job) ; POST /internal/job/blobs?kind=playback|export|translated_file&name=&mime= (raw body) -> {id, sha256, size}
- POST /internal/job/transcribe (multipart: meta JSON {start_ms, duration_ms, language_hints, diarize, pass:"primary"|"second"}, audio flac) ->
  {model_call_id, model, words:[{text,start_ms,end_ms,speaker,language}], text}. Times are relative to the chunk.
- POST /internal/job/generate {purpose, input} -> {model_call_id, model, output}. Purposes and shapes:
  translate {target_language, source_language?, before:[text], segments:[{id,text}]} -> {segments:[{id,text}]}
  summary {language, segments:[{id,speaker,text}]} -> {points:[{text,segment_ids}]}
  extract {language, segments} -> {entities:[{type,text,segment_ids}], gaps:[{question,why}]}
  statement_draft {language, style, segments} -> {blocks:[{type,question?,answer?,text?,segment_ids}]} (the worker adds gaps:[{question,why}] to the job result, see section 25)
  ocr {mime, image_base64} -> {blocks:[{text}], language}
- POST /internal/job/result {...by kind} ; POST /internal/job/fail {code, message, retryable}
- Policy refusals return 403 {"error":{"code":"policy_denied","message":...}}: fail the job with that message, not retryable.

Job kinds: ingest_media, ingest_document, ingest_web, translate, summary, extraction, statement_draft, translate_file, export, report.

ingest_media result: {duration_ms, playback_blob_id, peaks, step_ms, languages:[...], segments:[{start_ms,end_ms,speaker,language,text,words:[{t,s,e,d?,alt?,alt_from?,alt_span?}],flags,model_call_id,second_model_call_id?}]}
ingest_document / ingest_web result: {title?, segments:[{text,locator,language?,words?,flags,model_call_id?}]}
translate result: {segments:[{segment_id,text,model_call_id}]} ; summary/extraction/statement_draft: output + model_call_id(s)
translate_file and export results: {blob_id}. For evidence_pack the worker renders the PDF and DOCX members as blobs; the API assembles, signs and stores the ZIP.

### 7.1 Job context and details (added by the worker; both sides follow this)

Claim: `{job:{id,kind,params,attempt}, token, context}`. The worker reads everything it needs from **context**; params is only informational.
The job kind **report** is part of the list above. Unknown optional fields are ignored by both sides. A field marked ? may be missing or null.

Shared objects
- item: {id, title, filename, mime, kind, classification, sha256, size, duration_ms?, created_at, certified_at?, certified_by?, languages (all that were found in the item, also those of no whole passage)}
- segment: {id, idx, start_ms?, end_ms?, speaker?, language?, text, words?, locator?, revision, edited, flags} (as in GET /items/{id}/segments)
- export contexts also carry: locale "en"|"ms" (fixed labels), timezone (IANA name, default Asia/Kuala_Lumpur), organisation, department, workspace?, generated_at, generated_by (display name), app_version.

| kind | context |
|---|---|
| ingest_media | {item, source_blob_id, language_hints:[..], options:{diarize, second_opinion}} |
| ingest_document | {item, source_blob_id} |
| ingest_web | {item, source_blob_id, url, content_type?} |
| translate | {target_language, source_language?, segments} |
| summary, extraction | {language, segments} |
| statement_draft | {language, style:"qa"\|"narrative", segments} |
| translate_file | {item, source_blob_id, target_language, source_language?, segments?, translations?:[{segment_id,text,...}] (section 36, What people corrected), warnings: those of the item as in exports} |
| export | {format, item, segments, speakers:[{label,name,role}], warnings, certification?, rendition?, statement?, statements?, disposal?, evidence?} + the export fields above |
| report | {format:"pdf"\|"xlsx", report} |

- translate_file: segments let human corrections of the source count; translations (from a translation rendition in the same language) are used as they are, so
  a human-corrected line is never translated again. Both are matched by segment locator.
- export format: docx, pdf, txt, json, srt, vtt, statement_pdf (needs statement), section90a_pdf, disposal_certificate (needs disposal), evidence_pack.
  With rendition set, docx/pdf/txt/json/srt/vtt show that rendition (a translation is set beside the source; summary and extraction cite times or positions).
  rendition = the flat object of GET /renditions/{id} (section 16). Stages sent are the codes of section 16. statement = the object of GET /statements/{id} plus locked_at?, content_sha256?, and signatures
  [{signer_name, signer_role, method, consent_text, signed_at, image_png_base64}].
  statement.readback must carry confirmed:true for the PDF to say that the witness confirmed the statement. Without it the PDF says that the record does not say so.
- certification (export): {open_marks:int|null, note:string|null}, left out while the item is not certified. open_marks is how many words were still in dispute when it was certified (section 20), null for certificates
  from before they were counted. Above zero, the first page of the export says so with the number and the note, and the words keep their mark (d in segment.words).
- warnings (export): [{code, serious, params, acknowledged_by?:{name}, acknowledged_at?, note?}] of the item. PDF, DOCX and TXT print the serious ones on the first page; JSON carries all.
- evidence_pack: statements:[statement], evidence:{model_calls:int, revisions:int, checkpoint_at?, model_names:[..], hosts:[string|null]}. model_names and hosts are those recorded with the calls that model_calls counts, each once; null is a call without a recorded host, printed as "not recorded". What the settings name today is not in it. Result
  {members:[{path, blob_id, sha256}]} with transcript.pdf, transcript.docx, transcript.json, section-90a-particulars.pdf and statement-N.pdf. Everything else in the pack is added by the API.
- disposal: {reason, disposed_at, disposed_by, retention_until?, segments:int, blobs:int, renditions:int, statements:int, key_destroyed:bool, audit_seq?, audit_hash?}. item.title is not printed on the certificate.
- report: {kind, title, period:{from,to}, scope, run_by, run_at, organisation, locale, timezone, definitions:[{term,meaning}], summary?:[{label,value,type}], notes?:[text],
  sections:[{title, note?, columns:[{key,label,type}], rows:[{key:value}]}]}. type: text, int, number, percent (0..1), usd, duration_ms, bytes, date, datetime, bool. csv and json are written by the API.

Results
- ingest_media / ingest_document / ingest_web / translate_file carry warnings:[{code, serious, params?}] (section 15; [] when there are none). What the worker sends:
  - media_incomplete: expected_ms is left out when the file does not say how long it should be (a cut Ogg file). media_damaged: gaps are [start_ms,end_ms]; start = end means that a piece is missing there and later times
    may come too early (MP3 and raw AAC hold no times); gaps is left out when the decoder complained but no place is known. In other formats lost sound becomes silence, so times stay true.
  - PDF text that can be trusted is never replaced: ocr only adds what the file does not have as text. Larger pictures on a page (4% of it or more) are cut out and read by themselves, so the model does not see the
    typed text; a scan that a copier made searchable is read and compared with its hidden text (section 24). A block that nearly repeats a paragraph of the page is kept and flagged disagreement. The whole page is read only when it has no text at all or its few words
    stand beside letters drawn as lines, and when its text layer is doubtful (Tamil or another joined script that two PDF readers read differently). Only then ocr takes the place of the text, except of paragraphs
    in which nothing is doubtful. When the model refuses (AI off), the text of the file is kept and page_images_not_read or text_layer_unreliable is sent. The job fails only when nothing at all could be read.
  - A hyphen at the end of a line stays unless the document has the joined word elsewhere (re-sign, anti-rasuah), and always after prefixes such as re-, co-, pre- and anti-.
  - What people filled in on a PDF form (text, choices, ticked boxes, chosen radio buttons) is a segment of its own, "Label: value" when the field has a label, page2/field3@box; a ticked box is ☑. The words of stamps,
    boxed remarks and other annotations are page2/note1@box; a stamp is also read as a picture. Left out: empty fields, and what shows neither on the screen nor on paper. form_not_read (no params): the form is of
    the XFA kind, which only Adobe Reader draws, or some of its fields could not be read. Files attached to a PDF are not opened: embedded_content_skipped {count}.
  - Pictures inside DOCX, PPTX and XLSX files are read by ocr when they are large enough to hold text (at least 150 x 50 and 30,000 pixels), each once however often it is shown. Not read (AI off, a format that cannot
    be opened, a picture that is only linked, more than 100; PDF more than 200): pictures_not_read {count, slides? | sheets?} for Office, page_images_not_read {pages} for PDF. translate_file never changes such pictures,
    so for Office files it always sends this when there are any. Pictures that are only in headers and footers, or on every slide or PDF page, are logos: repeated_pictures_not_read {count}, informational.
    Text that slides show from their layout or master is not read either: layout_text_not_read {count}, informational.
  - Charts, SmartArt and text boxes on sheets are read on ingest (a series as "Name: category value; ..."). What cannot be read, and files of other programs inside a slide or sheet, count in embedded_content_skipped.
    A translated file keeps their text in the original language: chart_text_skipped, drawing_text_skipped, informational.
  - XLSX numbers keep all their digits, and the words of their format ("RM 1,234.50"). formula_results_missing also counts formulas for which a program such as XlsxWriter or pandas stored 0 as a placeholder; those
    cells are still sent as 0.
  - Web pages give their main text; main_text_only (informational) says that the page holds other text too.
  - Overlapping parts of a long recording: words that only one part heard are kept. join_uncertain.at_ms names the places where the parts have no word in common or one part heard three or more words that the other did not;
    words may be there twice. One or two words heard differently are marked d (flag disagreement). quiet_part_skipped {ranges} (informational): too quiet to be sent to a model.
    part_without_words {ranges} (informational): the model returned no words for a part that has sound but does not sound like speech.
    playback_blob_id is null when playback_missing is raised.
  - media_incomplete is also sent when a WAV header covers less than the sound in the file; expected_ms is then the length of all the sound. Tags and filling behind an MP3, and MP3 files joined together, are no damage.
  - length_not_stated (informational, no params): nothing looks wrong, but the file does not say how long it should be (MP3 without a length header, raw AAC, some browser recordings), so a cut end cannot be ruled out.
  - Words that a speaker seems to say more than 2 s before his own earlier words have an impossible time. It is replaced and their segment carries no_timing.
- translate: a segment with nothing to translate (numbers, codes, addresses) is returned unchanged with model_call_id null.
- summary, extraction, statement_draft: {...output, model_call_ids:[..], rejected:int}; rejected counts points thrown away because no cited segment existed.
- ingest_media speaker is "Speaker 1", "Speaker 2".. in order of appearance, "Channel 1"/"Channel 2" for split stereo, null when diarize is off. language is the short code (en, ms, zh, ta).
- With flag no_timing, each word has s and e equal to the start and end of its segment; clients must not present them as word times.

transcribe and generate
- transcribe answers also carry **timing**: "word" (each entry is one word) or "segment" (Tamil route and gemini-helium: each entry is one utterance with approximate times). Empty words is valid: nobody spoke.
- pass "second" always means "the other model than the primary would use" for the same hints. The worker compares; the API only calls.
- generate ids are short and valid for one call only ("s1", "s2"..), never database ids. The API must not check them against the database; it checks only the JSON shape.
- translate text may hold formatting markers ⟦1⟧…⟦/1⟧ and ⟦2/⟧. The prompt must tell the model to keep every marker once, around the matching words. The API adds the department glossary to the prompt; the worker does not send it.
- ocr accepts image/png and image/jpeg, longest side at most 3000 px.

Errors on the internal port ({"error":{code,message}}): 401 or 410 = lease lost, the worker drops the job quietly; 403 policy_denied = final; 429 and 503 with optional Retry-After = the worker waits and
tries again (at most 6 times); 502 model_output_invalid or model_error = tried again twice (translate: not repeated as it is, but cut into batches of 10 and then 1, so one line that the model drops costs little); other 4xx = final. The API may retry Google itself, but must answer within 300 s. Request body limits: transcribe 40 MB, generate 20 MB, blobs
as ECHOES_MAX_UPLOAD_MB. Heartbeats come every 10 s. fail.message is a plain sentence without content that may be shown to the user.
The API does not rely on that: it keeps only codes and sentences that stand in crates/api/assets/failures.txt (section 34, last table).

Locators are strings, stable for an unchanged file: `body/p12`, `body/t2/r3/c1/p1`, `header1/p1`, `footnotes/n1/p1`; `slide3/shape5/p1`, `slide3/shape5/r2/c1/p1`, `slide3/notes/p2`; `Sheet1!B7`;
text read from a picture: `body/p12/picture1/p1`, `slide3/picture1/p2`, `Sheet1!picture1/p1`, `page2/picture1/p1`; form fields and notes: `page2/field3@box`, `page2/note1@box`;
charts, diagrams and boxes: `slide3/chart1/p1`, `body/p12/diagram1/p2`, `Sheet1!chart1/p1`, `Sheet1!box1/p1`;
`page2/p4@72,90,520,130` (box in points from the top left; OCR pages have no box); `page1/t1/r5@72,90,520,130` for the fifth row of the first table on a page of a PDF (section 36); `p7` for text, HTML and web pages; `r3/c2` for the second cell of the third row of a CSV file; `cue5` for subtitles (which also give start_ms and end_ms in the segment).

More on worker behaviour
- PDF files, images and web pages get a bilingual PDF from translate_file; every other type is translated in place. Blob names sent by the worker are neutral (transcript.pdf, translated.docx); the API
  names the download for people.
- fail codes to know: `cancelled` after a heartbeat said so (the API keeps the state cancelled), `worker_stopped` (retryable) when the worker is shut down with a job in hand.
- A Tamil, Thai, Hindi or similar PDF page whose file does not name all of its letters is read as a picture (purpose ocr), because its text layer would silently give wrong words. AI being off for
  the department therefore also stops such pages.
- At start the worker checks its sandbox, ffmpeg and fonts and logs worker.checked. Text in charts, SmartArt and comments of Office files is not translated.

Worker settings beyond section 1: ECHOES_WORKER_KINDS (comma list, default all; run a second worker with the short kinds so that exports do not wait behind long recordings), ECHOES_TRANSCRIBE_PARALLEL (default 2),
ECHOES_SHUTDOWN_GRACE_S (default 25), ECHOES_LOG_LEVEL.

## 8. Speech pipeline rules

- ffmpeg/ffprobe on untrusted input: no network protocols, limits on time and memory. Extract audio to 16 kHz mono FLAC. If a stereo file has
  genuinely separate speakers per channel, process each channel separately and name speakers by channel.
- Chunk at silence, 8 minutes target, 12 maximum (diarization is limited to 15 minutes), 15 s overlap. Join speaker labels across chunks by matching
  who speaks in the overlap; if there is no safe match, make a new label and flag it new_speaker_label. Never guess silently.
- Engine choice (made by the API): gemini-transcribe-1, unless language hints include Tamil (ta). Tamil is **not** in that model's published list, so those go to
  gemini-helium with a structured-output transcription prompt; its times are approximate, so flag no_timing on words and use segment-level times.
- Gemini Transcribe returns no confidence value. Do not invent one. When second_opinion is on, run the other model over the same chunk, align word by word
  after normalising case and punctuation, and mark differences d=true. The UI calls this "models disagree", never "confidence".
- Verbatim mode always. Do not tidy, translate or censor speech.
- Segments break on speaker change, a pause over 1.2 s, or 30 s / 60 words.

## 9. Document pipeline rules

- DOCX, PPTX, XLSX: extract by paragraph/cell/shape with a stable locator; translate in place on a copy, keeping run formatting, tables, headers, notes. Formulas,
  numbers and code-like cells are never translated. PDF: text by paragraph with page + box; translated output is a side-by-side bilingual PDF. Images and scanned pages go through ocr.
- Guard against zip bombs, XML entities and macros (reject macro-enabled files). TXT, MD, HTML, SRT, VTT accepted.
- PDF output must shape Tamil, Chinese and Malay correctly with bundled Noto fonts, and be PDF/A.

## 10. Web app

- React + TypeScript + Vite, built to static files. No UI kit from a CDN. Fonts self-hosted. Installable (manifest + service worker that caches the shell only, never content).
- English and Bahasa Malaysia interface, switchable. Light and dark. Works from 360 px wide. WCAG 2.2 AA.
- Must show, at all times: whether content is being sent to Google (and refuse to pretend otherwise when GOOGLE_API_BASE is a test stub), break-glass state, classification of the open item.
- Machine text, human-edited text and certified text must be visibly different.
- Pages: setup, sign in, home (my work), workspace, upload/record, item (player + transcript + tabs: translation, summary, facts, statements, evidence), statement editor and signing, search,
  glossary, governance, audit log, AI use, people and access, departments, settings, system log, my account.
- Recording in the browser: MediaRecorder, level meter, chunks kept in IndexedDB encrypted with a non-exportable WebCrypto key;
  SHA-256 computed before upload; upload resumes when back online; local copy removed after the server confirms the hash.
- What a crash costs: a piece is stored every second (strict durability), so a dead page, browser or device loses the piece being recorded and the moment it takes to store one: about one second, at most two while the device can still store. A device that is full or blocks
  storage keeps the rest only in memory; the page says so at once and shows how much is safely kept. A lost network costs nothing. What was kept is offered again on the first page and where one records, and is sent as an ordinary recording. It cannot be continued in the same
  file: the rest of the interview is a second recording. Nothing is uploaded before the recording is stopped, so until then it exists only on that device: a lost, wiped or broken device, a cleared browser or a closed private window loses all of it.
- The time shown, and the length said and kept after stopping, is the length of the stored sound, read from the recording itself (web/src/lib/sound.ts), never the time on the clock. When the stored sound falls more than 3 seconds behind, an alarm stands on every page, also over dialogs and
  over the sign-in: no sound is being stored, since when, "Stop and start again". Echoes does not start the recorder again by itself. A page that was hidden, busy or asleep is given time to catch up first; what is really missing is kept with the recording as a gap (length and place) and shown.
  A microphone that is switched off, or that gives nothing but silence for eight seconds, is said on every page too. There is no sound with an alarm, because a witness is in the room and the microphone would record it; the device vibrates once where it can.
- A recording that ends by itself (microphone unplugged, a call, permission withdrawn, an error) keeps the reason and the time. A notice stays on every page, also after a reload, until somebody has acknowledged it or continues with a new recording. Gaps, muted stretches and
  this reason go with the recording as capture (section 29), and the item shows them as what the device reported. A crash counts as ending by itself (crashed) at the moment the last piece was stored. When the server refuses capture (400), the recording is never sent without it: it stays on the
  device, the officer is told, and it can be sent again. A stretch whose cause the page cannot know (it was not running then) is unknown, never guessed.
- Recording starts only when the browser grants the hold on the recording (Web Locks), so that no other tab can send or delete it while it runs; without it the microphone is given back and the page says why. While the microphone does not answer the page says so at once, and after 5 seconds what to
  check, with Cancel; a microphone that opens after that is closed again. When a recording cannot be closed, the error stays with a button to try again.
- Memory does not grow with the length of a recording. Sending reads slices, and the browser holds about the size of the recording once until it tidies up. Limits are tested in web/tests/browser/endurance.ts, the crash also in web/tests/real (step crash).

## 11. Test stand-in for Google

tools/google-stub: a small Python server that implements the documented wire shapes of POST /v1beta/interactions for the two models (word_info annotations, structured output, usage, error
shapes 400/403/429/500) with deterministic output. It is used through GOOGLE_API_BASE so the real client code is exercised. Every text it returns starts with or contains "[stub]". It is never part of the production compose file.

Details (added by the worker author)
- Run: `cd tools/google-stub && uv run python -m google_stub --port 8499`; needs ffmpeg. The document tests of web and API may start it too.
- Tones from 2400 Hz are a voice that only the general model hears. A recording with such a tone between two voices gives passages without a speaker, so tests need not change the database, which the audit log would show.
- It refuses what Echoes must never send: no `"store": false`, uri instead of inline data, stream, background, tools, previous_interaction_id, smart mode, more than 15 minutes with
  speaker labels, Tamil as a language code of gemini-transcribe-1, response_format or a text part sent to gemini-transcribe-1. Any field that is not in Google's reference is refused with
  parameter_unknown. Note that generation_config has **no temperature** field in the Interactions reference.
- The data of a prompt must stand in one text part as a JSON object (the `input` of /internal/job/generate, as it is), and the answer's shape comes from response_format.schema.
  Structured transcription is recognised by an array whose items have a text, a start and an end property (names holding "ms" are milliseconds, other numbers seconds).
- Faults on demand: POST /_stub/faults {fault, times, retry_after, delay_ms, model}, or the words `stub:429` (once per text) or `stub:429!` (always) inside any text. Faults: 429, quota, 500, 503, 403, slow,
  malformed, garbage, missing, invented, incomplete, blocked. GET /_stub/requests lists requests without content.
- Sound becomes words by pitch, so the same sound always gives the same words; the second model always mishears one word ("invoice"), so that "models disagree" can be shown.
- A heartbeat answer {cancelled:true} makes the worker stop and send fail {code:"cancelled"}; the API may answer that with 410.

## 12. Integration API, dashboards, monitoring and reporting

Integration API (for case-management and other systems)
- Service accounts: GET/POST /service-accounts {name, description} ; POST /service-accounts/{id}/keys {name, expires_days (max 365), scopes:[...], allowed_cidrs?:[...]} ->
  {key} shown once ("ech_" + prefix + secret; only its SHA-256 stored) ; DELETE /service-accounts/{id}/keys/{key_id} ; PATCH /service-accounts/{id} {disabled}
- A service account is a principal with ordinary grants, so section 2 applies unchanged. Key scopes narrow it further: items:read, items:write, transcripts:read,
  renditions:write, exports:read, reports:read, audit:read. Keys are sent as Authorization: Bearer and need no CSRF header. They can never: certify, sign, lock, dispose, place or
  lift legal hold, manage people, keys or settings, open break-glass. Every call is audited with the key id. Per-key rate limit with 429 and Retry-After.
- POST accepts Idempotency-Key (kept 24 h) for items, renditions and exports.
- GET /openapi.json: OpenAPI 3.1 for the whole public API, generated from the route definitions (utoipa or equal) so it cannot drift; a test fails if a route is missing from it.
- Webhooks: GET/POST/DELETE /webhooks {department_id, url, events:[item.needs_review,item.certified,item.failed,statement.locked,export.ready]} ; GET /webhooks/{id}/deliveries ;
  POST /webhooks/{id}/test. Off for the installation by default; only to hosts a platform admin has allowed (settings.webhook_hosts), private addresses allowed only when that exact host is
  listed; payload holds ids and status only, never content; HMAC-SHA256 signature with timestamp; retries with backoff; deliveries audited.

Dashboards (same visibility rules as everything else; counts and money only, never titles or content)
- GET /dashboards/platform?from=&to= (platform viewer+): departments, active users, items and audio hours by day, queue depth and oldest wait, job success and duration by kind, AI calls, tokens and
  cost by model and department, storage used, chain status, open break-glass, failed sign-ins, component health.
- GET /dashboards/department?department_id=&from=&to= (department viewer+): items by status and kind, audio hours by day and language, turnaround (upload to draft, draft to certified: median and p90),
  backlog awaiting review by age, corrections per 100 words by language (a real accuracy signal from human edits), models-disagree rate, cost against cap, statements by status, retention due in 30 days, workload by reviewer.
- GET /dashboards/workspace?workspace_id= (workspace viewer+): the same measures narrowed to the workspace.
- Every number has a definition (returned in "definitions") shown in the UI next to it.

Monitoring
- /metrics in Prometheus text format on the **internal** port, protected by ECHOES_METRICS_TOKEN: request counts and latency by route and status, jobs by kind and state, queue age, model calls by outcome, tokens, cost,
  database pool, storage free, chain verification result, worker heartbeats.
- GET /system/health (platform): api, database, storage free space, each worker (last seen, current job kind), Google reachability from the last real call, last backup time, last chain verification, version.
- Alerts evaluated every minute and stored: queue stalled, worker missing, storage below 10%, cost over 80% and 100% of cap, chain verification failed, repeated sign-in failures, backup older than 26 h, break-glass opened.
  GET /alerts ; POST /alerts/{id}/acknowledge {note}. Shown as a bell in the UI to the roles that can act on them.
- Optional compose profile "monitoring" (Prometheus + Grafana, pinned images, provisioned dashboard) for sites that want it; the built-in pages do not depend on it.

Reports
- GET /reports -> catalogue ; POST /reports/{kind}/run {department_id?|workspace_id?, from, to, format: pdf|xlsx|csv|json} -> job ; GET /reports/runs ; GET /reports/runs/{id}/file
- Kinds: usage_and_cost, turnaround_and_backlog, transcription_quality, ai_register_and_use, access_review (who has access to what, from where, last used), audit_activity, retention_and_disposal, evidence_status, security_events.
- Schedules: GET/POST/DELETE /reports/schedules {kind, params, cadence: weekly|monthly, format}. Finished reports are kept encrypted in the app and listed; nothing is e-mailed.
- PDF and XLSX are rendered by the worker (job kind "report"; the context carries the rows). Each report states period, scope, who ran it, when, its definitions, and its SHA-256 is recorded in the audit log.
- Downloading a report or running one is audited.

Web pages added: Dashboard (platform, department, workspace views), Monitoring and alerts, Reports and schedules, Integrations (service accounts, keys, webhooks, readable API reference rendered from openapi.json with our own code, no external assets).

## 16. Response shapes the web app reads (was numbered 15; it stays at this place in the file)

Added by the web app author, because sections 6 and 12 name these endpoints without giving their full shapes. **The exact, complete definitions are
the TypeScript types in web/src/lib/types.ts**; the API returns those fields. Extra fields are harmless. Decisions that are not obvious from the types:

- Lists always use {"items":[...],"next":cursor|null}, also /me/sessions, /users, /departments, /workspaces, /grants, /oidc-rules, /break-glass, /templates, /glossary,
  /audit, /model-calls, /governance/prompts, /system/events, /alerts, /service-accounts, /webhooks, deliveries, /reports, /reports/runs, /reports/schedules, statement versions.
- GET /items without workspace_id returns every item the caller may open, newest first. Home uses it with status=needs_review, processing or failed.
- GET /me returns 401 {"error":{"code":"unauthenticated"}} when signed out. Me also has sso: bool.
- Item detail also has last_edited_by {id,name}|null and allow_self_certify, so the page can say in advance who may certify. my_role is the effective role in the
  workspace (viewer|operator|admin). acl is [{id, display_name}]. error is {code,message}|null everywhere.
- Department has my_role (null when seen only through a platform grant); Workspace has my_role and item_count. A department viewer may read its department's settings.
- GET /grants?scope=department&id= is readable by department operators and workspace admins of that department (names only, section 34), because item access lists are
  picked from it. scope=platform has scope_id null. Grant has source "manual"|"oidc"; OIDC grants cannot be deleted by hand.
- PATCH /segments/{id} with new text: the API keeps the time of every word that survived the edit, drops d on changed words, and spreads new words evenly over the gap.
  After a split, merge or edit, d stays only on words still unresolved. A human can settle a marked word without changing it by PATCH {accept_words: true, expected_revision}:
  adds a revision with the same text, clears d and the disagreement flag, and sets edited to true (a person has vouched for it).
- POST /segments/{id}/split returns {items:[first, second]}; merge-next returns the merged segment (409 speaker_unknown when only one of the two has a speaker, 409 speakers_differ when they have different ones, section 28). Clients then reload segments.
- Editing, split, merge, speakers and rendition edits return 409 item_certified while the item is certified; reopen first.
- Rendition is flat: segments, points, entities and gaps, or file, sit at the top level, plus error. status is queued|running|done|failed|cancelled (same words as jobs).
- POST /items/{id}/statements returns the Statement at once. With ai_draft the blocks are empty and drafting holds the job until it ends; the web app reloads on the "statement" event.
- Statement also has item_title, classification, language, my_role, drafting, locked_at, sha256, returned_reason. PUT, submit, return, readback, sign and lock all return the Statement.
- Read-back is accepted in status in_review. Its corrections are applied by the API to answer (qa) or text (para) as a new version, then status becomes read_back. The first signature
  moves it to signed; more signatures are allowed until lock. POST /return works from in_review, read_back and signed and goes back to draft: section 30.
- Job is {id,item_id,kind,status,stage,progress 0..1,error,created_at,finished_at,result:{name,size,sha256}|null}. stage is a short code
  (queued, checking, probing, extracting_audio, transcribing, second_check, aligning, reading, translating, summarising, drafting, rendering, packing); the web app translates it and shows unknown codes as "Working".
- GET /events sends named events "job", "item", "statement" and "alert" whose data is LiveEvent in types.ts, a comment every 20 s, and no content.
  Send "item" also when a person changed something on an item (text, speakers, title, certify, reopen, hold), with by = that user's id (null for the system): others who have it open then
  see the change at once, and the person who made it is spared a reload. Without "by" everyone reloads.
- GET /settings/ai and PATCH also carry webhooks_enabled and webhook_hosts (section 12), as platform settings.
- POST /oidc-rules {group, scope, scope_id, role}. POST /grants for a service account sends user_id = the service account id.
- /audit entries carry actor {id,name}|null and actor_kind user|service|system. from and to are RFC 3339 or YYYY-MM-DD (whole days, Asia/Kuala_Lumpur).
- Dashboards, governance, health, alerts, reports: see PlatformDashboard, WorkDashboard, Governance, SystemHealth, Alert, ReportRun. The keys of "definitions" are the top-level field names; the
  web app has its own wording in both languages for the known ones and shows the API's text for any other.
- Uploads (details for section 14): the web app hashes the whole file first and always sends client_sha256. GET /uploads/{id} answers 404 once expired or completed. While stage is "checking", item.sha256 may be empty; the copy of a recording
  on the device is deleted only after GET /items/{id} shows the same sha256 and the stage has moved on. POST /uploads/{id}/complete may be repeated and then returns the same item. Events carry an id: line; after a gap the API may send "event: reset" when
  it can no longer replay, and the web app then reads everything on screen again.
- POST /verify-file also accepts JSON {sha256, size}. The web app always uses this: the browser works out the SHA-256 itself, so the file never leaves the person's device and the 100 MB limit does not matter. The multipart form stays for other clients.
- Alert.kind is one of queue_stalled, worker_missing, storage_low, cost_80, cost_100, chain_broken, sign_in_failures, backup_old, break_glass_opened. The web app shows "message" in English and its own sentence for the kind in Malay;
  an unknown kind shows "message". A failed job's error.code works the same way (codes as raised by the workers, plus policy_denied).
- POST /verify-file returns {sha256,size,matches:[{type:"item"|"export",item_id,title,name,at}],total}. Section 38 adds reports and searched. matches holds the 50 oldest, total and the audit entry file.checked count all.
- Sign-in (details for section 13): /auth/login, /setup and /auth/invite/accept all answer {next, ticket, sent_to?, resend_after_s?, totp_uri?, totp_secret?}; then POST /auth/code {ticket, code} sets the cookie. next "enrol_totp"
  carries totp_uri and totp_secret. POST /auth/code/resend -> {sent_to, resend_after_s}. When mail is down, /auth/login (after a correct password), resend and step-up answer 503 mail_unavailable. A used-up or old ticket answers 410 ticket_expired.
- Links put the token after the #, so it never reaches a server log or a Referer: invite_url = PUBLIC_URL/invite#TOKEN, reset_url = PUBLIC_URL/reset#TOKEN. POST /users/{id}/invite -> {invite_url, mailed}.
  After OIDC, if Echoes must ask for its own code, the callback redirects to PUBLIC_URL/#next=...&ticket=...&sent_to=... (same names as above). A failed OIDC sign-in redirects to PUBLIC_URL/?signin_error=CODE.
- POST /auth/step-up -> {ticket, method:"email"|"totp", sent_to?, resend_after_s?}. step_up is sent in the body of: POST /break-glass, PUT /me/mfa, PATCH /settings/mail, PATCH /settings/ai (when endpoints or gemini_api_key is present),
  POST /service-accounts/{id}/keys, POST /items/{id}/dispose. A wrong code answers 400 invalid_code and the same ticket can be tried again (5 times).
- PUT /me/mfa answers 400 invalid_totp when the authenticator code is wrong and invalid_code when the step_up code is wrong, because the page asks for both.
- status also has mail:{configured, working}. me.user and User have mfa_method "email"|"totp"; User also has local_allowed (PATCH /users/{id} {local_allowed}). mfa_enrolled is dropped.
- GET/PATCH /settings/sign-in {local_login:"all"|"marked_only", require_totp_for_platform_admins}, GET also gives platform_admins and platform_admins_with_totp (counts).
- GET /settings/mail -> MailSettings in types.ts. source "environment"|"settings"|null says which values are in use (a value saved in Settings wins, section 14); GET /settings/ai has the same field for the key. PATCH takes {provider, from, reply_to, postmark_token?, postmark_stream?, smtp_host?, smtp_port?, smtp_username?, smtp_password?, smtp_security?, step_up}.
- GET /settings/egress -> {items:[{kind:"ai"|"mail"|"webhook"|"web_import", host, enabled, departments:[name]}]}.
- Error codes the web app reacts to: unauthenticated, forbidden, not_found, revision_conflict, version_conflict, hash_mismatch, policy_denied, self_certify, item_certified, rate_limited, invalid_code, locked_out,
  setup_token_invalid. For every other code it shows message as it comes, so messages must be plain sentences.
- CSP the web build needs, and nothing more: default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; worker-src 'self'; manifest-src 'self';
  base-uri 'none'; form-action 'self'; frame-ancestors 'none'. Signature images arrive as base64 and are shown through blob: URLs.
- Static files: /assets/* may be cached for ever (names carry a hash); index.html and sw.js must be no-cache. Any other path that is not /api/ returns index.html.

## 13. Local sign-in, email and cloud hosting (takes precedence over sections 1, 3 and 6 where they differ)

The first deployments are cloud hosted, reached over the internet, usually without Authentik.

- Second factor for local accounts: **emailed code** (default) or authenticator app (TOTP). Each user has mfa_method "email" | "totp" and can move to TOTP under My account; the department or
  platform can not lower a user from totp to email, only an admin MFA reset can. Setting require_totp_for_platform_admins (default off; shown as a recommendation).
- When OIDC is configured, local sign-in is limited to accounts marked local_allowed (setting local_login: "all" | "marked_only", default marked_only once OIDC is on, all otherwise).
- Emailed code: 6 digits from a CSPRNG, valid 10 minutes, single use, 5 wrong tries end the ticket, bound to the sign-in ticket, stored only as a keyed hash. Resend after 60 s, at most 5 an hour per account and a
  per-address limit. The answer to /auth/login is the same shape and timing for unknown accounts; no code is sent for a wrong password.
- POST /auth/login -> {next:"email_code"|"totp"|"enrol_totp", ticket, sent_to?: masked address} ; POST /auth/code {ticket, code} (either method; /auth/totp stays as an alias) ; POST /auth/code/resend {ticket}
- Step-up: actions that ask for a fresh second factor (break-glass, changing MFA, mail or AI key settings, creating API keys, disposal) call POST /auth/step-up -> {ticket, method} then send {step_up:{ticket, code}}.
  This replaces the "totp" field of POST /break-glass.
- Password reset: POST /auth/reset/request {email} always answers 202. A link is mailed only to users whose second factor is TOTP. Users on emailed codes would otherwise be protected by their mailbox alone, so an
  admin issues their reset: POST /users/{id}/reset-password -> {reset_url} shown once. POST /auth/reset/complete {token, password} revokes all sessions and never skips the second factor.
- PUT /me/mfa {method, step_up, ...} ; for totp: POST /me/mfa/totp/begin -> {totp_uri,totp_secret}, then PUT with {method:"totp", code, step_up}.
- Mail transport: MAIL_PROVIDER = none | postmark | smtp, by environment or by a platform admin in Settings (secrets sealed, write-only).
  Postmark: POST https://api.postmarkapp.com/email with X-Postmark-Server-Token, MessageStream (default "outbound"), TrackOpens false, TrackLinks "None"; POSTMARK_SERVER_TOKEN, POSTMARK_API_BASE (tests only).
  SMTP: host, port, username, password, security "starttls" | "tls" (plain only for a loopback host). SMTP_HOST, SMTP_PORT, SMTP_USERNAME, SMTP_PASSWORD, SMTP_SECURITY. Both: MAIL_FROM, MAIL_REPLY_TO. All secrets accept _FILE.
  GET/PATCH /settings/mail ; POST /settings/mail/test {to} -> {ok, message}.
- First run: if mail is not configured by environment, the first administrator enrols TOTP. If it is, setup may use the emailed code. Email MFA cannot be chosen while no mail transport works; if mail stops working, users on
  emailed codes are told so plainly and an administrator with TOTP can still get in. Warn in Settings when no active platform admin has TOTP.
- Messages sent: sign-in code, invitation, admin or self password reset, security notice (new device, password changed, MFA changed, API key created), and optional alert notices to admins. In the user's language (en, ms), plain text plus simple HTML,
  no remote images. Never titles, names of cases or people other than the recipient, or any content. Mail is queued in a table with retries (a code is dropped once expired); message kind, recipient user id, provider message id and
  outcome are audited, never the code or the link.
- Outbound hosts include Google, configured text AI endpoints, the configured mail host, and allowed webhook and web-import hosts. The UI's "what leaves this server" panel in Settings lists exactly these, from GET /settings/egress.
- Cloud: X-Robots-Tag noindex and robots.txt disallow all; sign-in limits per address and per account; the setup page closes for good after first use; /healthz and /readyz reveal nothing.

## 14. Large uploads and running behind Cloudflare Tunnel (takes precedence over section 6 where it differs)

A site may run behind Cloudflare Tunnel. Cloudflare rejects request bodies over 100 MB on Free and Pro plans and drops a request with no response for about 100 seconds. So:

- The web app always uploads in parts. POST /uploads {workspace_id, filename, size, title?, classification, language_hints:[...], source, client_sha256?, options, capture?} -> {id, part_size (16 MiB), received:[]}. capture: section 29.
  PUT /uploads/{id}/parts/{n} (raw body, n from 0, header X-Part-Sha256) -> {received:[...]} ; a repeated identical part is accepted, a different one gives 409.
  GET /uploads/{id} -> {received, size, part_size, expires_at} (to resume) ; POST /uploads/{id}/complete -> 202 {item} ; DELETE /uploads/{id}.
  Parts are sealed on disk as they arrive. Joining, hashing and checking client_sha256 happen after complete returns: the item starts as "uploaded" with stage "checking"; a mismatch ends in failed with
  hash_mismatch. Unfinished uploads expire after 48 h and are purged. Only the user who started an upload can continue it. Declared size is enforced against ECHOES_MAX_UPLOAD_MB before any part is taken.
- POST /items (single multipart) stays for small files and simple integrations, documented as limited to 90 MB when behind a proxy that limits bodies. API keys may use both.
- No request may stay silent for over 30 s: anything slower becomes a job. Server-sent events send a comment line at least every 20 s and the client reconnects with Last-Event-ID.
- Responses with content carry Cache-Control: private, no-store. Hashed web assets are immutable. No page depends on scripts injected by the proxy, and the CSP blocks them.
- GEMINI_KEY_TIER = paid | free sets the declared tier from the environment. POSTMARK_MESSAGE_STREAM sets the stream. An empty value counts as not set. Values set in Settings win over the environment, and Settings says which is in use.

## 15. Warnings about the source (all three parts)

Something may go wrong with a source without stopping the job. The reviewer must see it; it must never sit only in a log.

- Every ingest_* and translate_file result may carry warnings: [{code, serious: bool, params?: {numbers or page/track indexes only, never content}}]. Plain strings are not used.
- Serious codes: media_incomplete {expected_ms, decoded_ms}, media_damaged {gaps}, text_layer_unreliable {pages}, page_images_not_read {pages}, formula_results_missing {cells}, formulas_not_judged {count, places} (section 36), embedded_content_skipped {count}, text_layer_from_scan {pages}, speech_without_words {ranges:[[start_ms,end_ms]]}, faint_words_unsure {ranges:[[start_ms,end_ms]]},
  encoding_guessed {charset}, recording_interrupted (section 29), earlier_interruption_reported and recording_length_differs (section 31; these three come from the API, never from a worker), other_audio_tracks {tracks}, second_model_heard_more {ranges:[[start_ms,end_ms]]}, join_uncertain {at_ms:[...]},
  form_not_read, pictures_not_read {count, slides?:[..], sheets?:[..]} (slides and sheets count from 1), tracked_changes {count}, hidden_content {places:["sheet3", "sheet3/rows4-9", "sheet3/columns2", "slide7"]} (all from 1; names of sheets are content).
  Others are informational: table_headers_kept, formatting_simplified, chart_text_skipped, external_template_removed, comments_skipped, length_not_stated, drawing_text_skipped,
  repeated_pictures_not_read {count}, main_text_only, quiet_part_skipped {ranges:[[start_ms,end_ms]]}, part_without_words {ranges:[[start_ms,end_ms]]}, sound_without_words {ranges:[[start_ms,end_ms]]}, playback_missing, layout_text_not_read {count}, and similar.
- API: stored per item and per translated file, returned as warnings:[{id, code, serious, params, acknowledged_by?, acknowledged_at?, note?}] in GET /items/{id}; count of open serious warnings in item summaries.
  POST /items/{id}/warnings/{warning_id}/acknowledge {note} (operator+; audited). Certify answers 409 warnings_open while a serious one is open. Reprocessing replaces warnings; old ones stay in the audit log by code and params.
  Exports and the evidence pack receive them in their context and the pack holds warnings.json. Dashboards count them by code.
  Details: the warnings in GET /items/{id}, open_warnings, export contexts and the block on certifying are about the item itself. Those of a translated file are in GET /renditions/{id} and in the item's list of
  renditions; they are acknowledged through the same path, do not block certifying, and are in warnings.json with their rendition_id. The API keeps only numbers, booleans and lists of numbers in params (and a short
  charset name) and adds shortened:true when it left something out. The serious codes above, hidden_content and tracked_changes are serious even if the worker says otherwise. An unreadable warning becomes code "unknown", serious. A bare code string is
  still taken, as informational. At most 100 per source, serious ones first. The note is sealed with the item's key and never enters the audit log. A second acknowledgement answers 409 already_acknowledged. API keys cannot acknowledge.
  Dashboards (department, workspace, platform): source_warnings:[{code, serious, count, open}] over items added in the period, translated files included. Health: workers[].sandbox is {complete, message} or null when the worker did not say.
- Web: a plain-language notice at the top of the item for each open serious warning, saying what happened and what to do (for example "This recording appears to be damaged. 1 min 14 s of 2 min 0 s could be read."), with a link to
  the place where there is one, and Acknowledge with a note. Informational ones sit in the details panel. English and Malay.
- Worker: PDF, DOCX and TXT transcript exports list serious warnings on the first page and mark new_speaker_label, low_audio, edited and models-disagree in the text with a legend.
- The claim request also carries capabilities:{landlock:bool}. GET /system/health shows per worker whether file sandboxing is complete, with a plain explanation when it is not; it is a notice, not a failure.
- Exact shapes the web app reads (added by the web app author; types SourceWarning, SystemHealth and SourceWarningCount in web/src/lib/types.ts):
  - ItemSummary.open_warnings: number of open serious warnings of the source. Item.warnings: [{id, code, serious, params:{}, acknowledged_by:{id,name}|null, acknowledged_at|null, note|null}], serious ones first.
  - Warnings of a translated file sit on its rendition summary (renditions[].warnings, same shape, absent or [] when none). They are acknowledged through the same path, /items/{item_id}/warnings/{warning_id}/acknowledge,
    but do not count in open_warnings and do not block certification, because certification is about the text of the original.
  - Acknowledge takes {note} (at least 3 characters) and returns the updated warning; it also sends the "item" event with "by". 409 item_certified does not apply to it.
  - params: page and track numbers count from 1, as in locators (page2/p4). gaps and ranges are [[start_ms,end_ms],...]; a plain number is read as a count. at_ms is a list of times. cells, count and tracks may be a number or a list.
    charset is the name of the character set, the one text value allowed. An unknown code is shown with a general sentence, so a new code never disappears.
  - GET /system/health workers[] has sandbox: {complete: bool, message: string|null} | null (null until the worker has said). message is a plain English sentence; the web app has its own in Malay. An incomplete sandbox leaves the worker's ok true.
  - Work and platform dashboards have source_warnings: [{code, serious, count}] for warnings raised in the period.

## 17. Decisions made while building the API

Where sections above are silent or could be read in two ways, this is what the API does.

Access
- A platform admin cannot give anybody a role in a department (403 department_admin_only; section 19 has the exceptions); break-glass is the way in. Nobody can block their own account, change their own platform role or reset their own sign-in through
  the admin routes (409 own_account), so the last platform admin cannot lock everyone out. Whoever creates a workspace becomes its admin.
- Department and workspace admins see names and addresses only in GET /users. Reports and dashboards of a department count only items the caller may open; platform figures count everything and hold totals only.
- A department the caller has nothing to do with answers 404 or an empty list. 403 is for members whose role is too low, and for people who belong to one workspace only.
- /audit, /audit/verify and /audit/export need department_id or platform=true. Who may: section 27.

AI
- A key whose tier was never declared counts as free. GET /settings/ai also has tier_source; GET /settings/mail also has alert_notices.
- input_sha256 of a model call is the hash of the sound sent (transcribe) or of the canonical JSON of the input (all others), without the prompt, which has its own hash. output_sha256 covers what came back: the SHA-256 of
  {"text": …, "words": [[text, start_ms, end_ms, speaker, language], …]} as canonical JSON (words empty for text calls). The audit entries of a call carry these hashes only as input_hmac_sha256, request_hmac_sha256 and output_hmac_sha256, keyed with the item's key.
- translate: answer lines with unknown or repeated ids are dropped, and fewer lines than asked may come back; the worker asks again for the missing ones.
- When a job was cancelled, POST /internal/job/fail answers 204 and changes nothing: the job stays cancelled.

Content
- Disposal is also refused before retention_until (409 retention_active). Export formats include section90a_pdf and disposal_certificate; a statement is exported with format pdf and statement_id.
- An original that did not arrive whole cannot be processed again (409 no_original).
- Search opens at most the 1000 newest items the caller may open, for at most 8 seconds, and returns at most 50 hits, 5 per item; truncated says when it stopped early.
- Corrections and disagreement are measured on the machine's first text: in dashboards and reports over items certified in the period, on the governance page over all items that still exist. Corrections per 100 words in dashboards and in the
  report transcription_quality count only what a model heard or read (all recordings, and passages of documents with a model call); the report shows typed text in a table of its own. Disagreement counts only passages that two models read.

Alerts
- An event is raised in the transaction in which it happens, with its mail: break_glass_opened with POST /break-glass, chain_broken with the check that finds it, cost_80 and cost_100 with the call that passes the mark, mail_unconfirmed with the change of the
  mail settings. The look once a minute is for states (queue_stalled, worker_missing, storage_low, heads_not_saved, backup_old) and for sign_in_failures, which counts any 15 minutes that ended since the last look.
- break_glass_opened stays until an admin of that department has acknowledged it and the access has ended. Alert has emergency: {break_glass_id, started_at, ended_at|null, minutes, items_opened}|null; message says the same. items_opened counts different items
  that the person opened during the access. Its mail to the department's admins always goes out when mail works, also with alert_notices off, and names nobody.
- mail_unconfirmed closes by itself when the change is confirmed. When it was taken back it stays until acknowledged.

Reports for people
- period in a report is {from, to, starts_at, ends_before}: from and to are the first and the last day covered (YYYY-MM-DD, installation time), the other two are moments. from and to of a ReportRun stay moments.
- CSV, PDF and XLSX use the plain names of the web app in the language of the report, and titles beside item ids. Names of actions come from crates/api/assets/actions.json, made from web/src/lib/actions.ts. A code without a name is shown as it is. Costs have (USD) in the
  column name in all formats. JSON is for programs: codes, milliseconds, bytes and unrounded costs.
- CSV has units in the column names: (USD) with 4 decimals, (h:mm:ss), (MB), (%); days and times are local, and the head of the file names the time zone.
- Titles are given to people only. A report run with a key has ids without titles, and reports about the whole system have neither. When an item is disposed of, stored files of reports that name it are destroyed with it (audit item.disposed {reports}). CSV and JSON
  are then built again on download, without the title; PDF and XLSX answer 409 report_removed.

Mail, webhooks, events
- If MAIL_PROVIDER is set but a value it needs is missing, e-mail is off and the log names the missing setting; the API still starts. After a failed delivery mail counts as down for 2 minutes.
- webhook_hosts takes host names (https). Section 23 replaced the http:// form; an old entry written that way no longer matches anything. Entries in /settings/egress also have kind "sign_in" for the OIDC provider.
- Events are not kept: every connection to /events that sends a Last-Event-ID starts with "event: reset". by is set when a person changed something on the item itself, and null for jobs, new items and new statements.
- GET /openapi.json needs no sign-in: it describes the interface and nothing about the installation.
- ECHOES_LOG sets the log filter of the API (default info,sqlx=warn).

Audit chains (section 18)
- A checkpoint signs the lines echoes-checkpoint-v2, chain, number, seq, entry_hash, entries, prev_hash, at_ms, joined by line feeds. prev_hash is the SHA-256 of the previous checkpoint's signed text, a line feed and its
  signature. Older v1 checkpoints still verify. A checkpoint is signed every 15 minutes and on demand; every chain is checked every hour, in batches of 2000 entries, each batch a query of its own.
- Each checkpoint of a department adds the entry audit.sealed to the platform chain. Table audit_marks remembers how far a chain ever got; a chain once found shortened stays marked, whatever is written after it.
- GET /audit/heads: format echoes-audit-heads-v1; the signature is over the canonical JSON of the file without "signature". The alert chain_unchecked is raised when a chain was not checked for two hours.
- Hashes of content in audit details end in _hmac_sha256 and are keyed with the item's key.

Evidence (sections 18 and 20)
- 400 unknown_speaker: PATCH /segments with a label the item does not have. Results of ingest jobs are refused (invalid_result) when a time is negative, runs backwards or a speaker label is not Speaker N or Channel N.
- A lock signs the lines echoes-statement-v2, statement id and SHA-256 of the statement's document, which holds user ids beside names (recorded_by). Statement.lock_valid is null until locked. A pack with an invalid lock is not made
  (job error lock_invalid); one whose item, or what the check of the logs says, changed meanwhile starts again (item_changed).
- A pack has format echoes-evidence-v2. New in it: transcript.canonical.json, statements.json, and in manifest.json moment {pass, transcript_version, transcript_sha256, status, certification_id, model_calls, state_sha256}
  and certification (the certificate that holds, with open_marks and note, or null). audit.json starts at the checkpoint before the item's first entry.
- 409 open_marks carries the number as error.count. It is counted from the sealed words, not from the figures of the dashboards. GET /items/{id}/segments also has open_marks; Lineage.certified has open_marks (null for older certificates).
- A model call that broke off has cost_estimated true. The test of the key is in the register with purpose key_test. The daily limit is checked and reserved under one lock.
- Removing a file writes blob_purges in the same transaction; every 10 minutes what is left there is removed, and files without a database row go after a day. Joining an upload is tried 10 times before the item fails.
- Shortening or clearing retention_until needs reason.

Access, limits and deployment (section 19)
- "Empty" means no active admin, no admin grant to any person and no item; without an active admin anything else is "orphaned". A platform admin may still remove access to a department and object to a proposal. Workspace admins keep giving access within
  their workspace. Department group rules from before this section became pending.
- A second platform admin counts only when the role is at least 72 hours old, the person has signed in, and no administrator has reset the account in the last 72 hours. Otherwise a platform admin could make one up. If the second one drops out while a
  proposal waits, the 72 hours start then, unless section 21 has closed that way.
- Restoring access where the department has no other admin and there is no second platform admin: the person who did the reset may do it after 72 hours, if they are an admin of that department themselves. Otherwise the department counts as orphaned.
- A service-account key can be made only by an admin of every department the account reaches, or by a platform admin while it reaches none. Giving an account access to a department ends the keys that were not made by an admin of that department.
- require_totp_for_platform_admins looks at how the session proved its second step (sessions.second_step), also after single sign-on: Echoes then asks for its own authenticator code. Nobody can turn it on without an authenticator app of their own.
- Limits: 8 wrong passwords for one address and account hold that pair for 60 s, doubling to 15 minutes; 20 wrong codes in a day hold 30 s, doubling to an hour (section 32). A browser that signed in to the account before is not held by either; it has a counter of its own: 8 wrong tries hold it for 60 s, doubling to 15 minutes (sections 31 and 32); after 20 wrong passwords in an hour an account answers 3 s slower. A failed sign-in takes at least 250 ms.
  Counters live in the memory of the API and start again with it. Once a minute the number of failures goes into the platform chain as sign_in.failures_counted {unknown_accounts, known_accounts, count}.
- Bodies of routes without sign-in: at most 16 KB. Unfinished uploads of a department: at most 10 times the largest file size (409 too_many_uploads). 507 storage_full when a new file would leave less than 5% or 2 GB, whichever is more.
- The health notice about an untrusted proxy is raised only when the machine that connected has a loopback, private, unique local or 100.64.0.0/10 address and has passed on other addresses at least 5 times over at least a minute (a pause of
  10 minutes starts the count again). A single request, a forged header or a public address raises nothing. Behind our own proxy the API sees it when Cf-Connecting-Ip, or X-Echoes-Forwarded (the X-Forwarded-For that the proxy received), differs
  from the visitor's address that the proxy passed on; empty or unreadable values are ignored. It is shown for 24 hours after the last such request.
- The worker API answers 404 to public addresses. "echoes-api migrate" needs DATABASE_OWNER_URL; the API refuses to start on a schema that is older, newer or changed.
- Setup: department_admin needs department. Reading statement versions is audited as item.statement_view. access_review needs operator, as GET /grants does; it shows suspended access as blocked. A report about a department is open to whoever
  ran it only while they have a role in that department as a whole. Events about a report's job go to whoever asked for it and to administrators.

Mail settings, orphaned departments, invitations (section 21)
- Unconfirmed is a period, not a mark on a message: it starts with a change of provider, server, port, user, password, token, sender or security (not reply_to, stream or notices) and ends with a confirmation, or when the settings go back to the
  server's own or to none. A link or code that was sent during such a period still suspends when it is used later. Everyone who changed the settings since they were last good is left out from confirming, and each is named as reset_by.
- POST /settings/mail/confirm {changed_at, step_up}: changed_at is the time that GET gave (409 mail_changed if there was another change since, 409 nothing_to_confirm). Settings that had been entered in the app before migration 0008 are unconfirmed.
- An invitation mailed during such a period suspends as well when it is accepted for an account with access, and records the person who changed the settings in invite_seen_by.
- "A platform admin's action" (90 days) includes removing the last admin's grant, a group rule or an own admin role, besides disabling, resetting, re-inviting and revoking. Audit actions: department.admins_lost, admin_proposal.waiting_closed.
- echoes-api approve-admin-proposal works for every open proposal, whatever it needs. In Docker the operating-system user is the one of the container. Entries carry actor_kind "server" and actor_name "server operator (name)", actor null.

Handover and the web rules (section 22)
- The check is in the session extractor and compares method and whole path with the list; without a path nothing is allowed. POST /auth/logout, which reads the session by itself, answers 403 handed_over too. Routes that need no sign-in stay as they are.
- Roles that can be handed over to: witness and interpreter. 409 already_signed on a second signature in one handover. POST /statements/{id}/sign answers in a handover with the shape of /signing. 409 not_handed_over, 409 no_password (account without
  an Echoes password). A wrong password and a wrong code share one counter: 8 tries, then 429 rate_limited.
- The 30 minutes start with the handover and again with the signature. Reading does not extend them. Audit actions, on the item in the department's chain: handover.started, .ended (proved_by), .end_failed, .expired; statement.signed has handed_over true.
- Any new sign-in in the same browser ends the handover and its session. Single sign-on then asks the provider for prompt=login and max_age=0 and accepts only an id token whose auth_time is that recent (signin_error sso_not_fresh). The same holds for
  the officer in any other browser while a device is out, because the witness could open a private window: Echoes sends the browser to /auth/oidc/start?fresh=true. A provider that sends no auth_time cannot end a handover; it then ends after 30 minutes.
- /events is closed by a handover; the session is checked before each event.
- An item that the uploader may no longer open is left out of the answer of a finished upload; someone with no access to the department any more gets 404.
- PATCH /items: only what differs is a change and is audited. Operators may raise the classification. PATCH /renditions/{id}/segments/{id} needs expected_revision, the revision that GET /renditions/{id} shows.
- GET /items with q answers 400. Export contexts and evidence files carry classification_label {en, ms} beside the stored value.

What an outsider can verify, and heads outside the database (section 23)
- verify.py <pack.zip> [fingerprint] ends with exit code 0 (signed by this Echoes), 1 (changed or damaged, or the audit log failed its check, section 33, or the records contradict it, section 34), 2 (signer not confirmed), 3 (contents match, but signed with another key than the one entered) or 4 (genuine, but not fully checked, section 34). The fingerprint may have spaces and capitals. One that is not 64 hexadecimal characters gives "not confirmed"
  and a note. A pack that was changed and has another key gets "changed or damaged", and the key is named as a further problem. What the pack says about itself is still shown under both of these verdicts, with "Do not rely on it".
- heads-<date>.json uses the date in Malaysia and holds chain ids without department names. The API looks every hour whether today's file is there and compares with the newest and the oldest file. GET /audit/heads keeps the names. A finding is
  audit.heads_differ in the platform chain and an alert chain_broken; a failed chain check is audit.check_failed, once per finding. chain_broken closes only when it was acknowledged and the check is good again. Other actions: audit.heads_exported.
- Alert heads_not_saved, and heads {ok, folder, mail, last_saved_at, last_compared_at, message} in GET /system/health. A new installation has two days before either complains. Files removed from the folder are not noticed by themselves.
- GET /governance/overview has signing_key, the same object as GET /signing-key. When the key row is gone and checkpoints exist, serve and verify-audit stop with an error.
- Triggers answer EC001 when the API's role moves audit_marks other than to the newest entry, closes a certification without reopened_by and reason or while the item is still certified, or sets or keeps items.status certified without a certificate that fits.

Who sees what (section 23)
- All nine reports about the whole system hold totals only, also security_events, audit_activity and access_review. In governance retention.items is empty there.
- A platform role without a role in the department gets /model-calls rows with item_id, job_id, user and all hashes null; ?item_id= then answers 404.
- GET /reports/runs/{id}/file of another person's CSV or JSON run is built again with the reader's own access and audited as report.download {built_again: true}. A PDF or XLSX cannot be: 409 run_it_yourself. size and sha256 are null in the list for
  runs of others. A key without the scope a report needs gets 403 key_scope, and GET /reports leaves that report out.
- access_review of a workspace shows the grants of that workspace; the report says that administrators of the department are not in the list. Reading the glossary is audited as glossary.viewed, once per person in five minutes.

Outgoing connections (section 23)
- "Echoes' own networks" are TRUSTED_PROXIES, every address of this machine, and in a container the networks it is
  directly connected to. That part of the check is for webhooks; a mail server may have a private address, but no loopback or link-local one. The address is resolved, checked and then used for that connection, so a name cannot change in between.
- 400 address_not_allowed for a mail server. The check covers settings entered in the app. MAIL and SMTP settings from the environment are the server owner's and are not limited. 429 too_many_streams for the sixth event stream; a place is free again
  when the server notices that the old connection is gone.

Smaller rules (section 23)
- A schedule that cannot make its report keeps the period and tries again every hour. last_error also shows a PDF or XLSX that the worker could not make. Audit: report_schedule.failed, report_schedule.skipped {periods, from, to}.
- Signature.handed_over is true, false or null (signed before this was recorded), in the lock document as well. Item.certification: {note, open_marks, self_certified} or null.
- Playback files must be audio/mp4, mpeg, ogg, wav, webm or flac, or video/mp4 or webm. A pack member may not have the name of a file the API writes, in any spelling, nor may two members differ only in capitals (400).
- An upload that waits for space is tried again every 5 minutes, does not use up its 10 attempts and raises the system event join_waits.
- When the database does not answer, every route says 503 unavailable with Retry-After 5, after at most 10 s; the worker then waits without using up an attempt. The API reconnects by itself.

The other reading (section 25)
- The API refuses a whole ingest result (400 invalid_result) when alt has more than 200 characters or a control character, alt_from is missing or not one of second_model, text_layer, stored_value, tracked_change, or alt_span has no
  earlier word with an alt directly before its run. The worker cuts longer readings itself. alt may stand on a word that is not in dispute (no d), for example a stored value.
- After an edit: when the words of the run now read exactly as alt, the whole run is settled. When the run was not touched it keeps alt.
  Otherwise its words that are left lose alt and alt_span and stay in dispute (a changed comma or a word put inside the run counts too); the earlier revision keeps the reading. When none is left, nothing of the run is in dispute.
  accept_words takes d, alt and alt_span off runs in dispute; readings that were never in dispute stay. A split through a run, or through a word of it, takes alt off both parts, and their words stay in dispute; joining them again does not bring it back. A run that was not in dispute loses alt in the same cases and gets no mark.
- **One reading at a time (asked for by the web app).** PATCH /segments/{id} also takes accept_at: [n], positions in the words like at in other_readings: only the runs or single words in dispute that begin there are settled, exactly as accept_words does
  for the whole passage; all others stay in dispute. A position where nothing is in dispute gives 400 invalid_request. accept_at goes without text and without accept_words (400 invalid_request). The history says accepted, the audit entry segment.accepted names the positions. The page sends it for "Keep" when a passage has more than one place in dispute, and accept_words when it has one.
- Every revision in GET /segments/{id}/lineage and in revisions.json has other_readings: [{at, count, text, disputed, alt|null, alt_from|null}]; at and count are positions in that revision's words. Words in dispute without an alt are in it too.
- Contexts of translate, summary, extraction, translate_file and statement_draft hold no alt, alt_from or alt_span. Each segment there has disputed: [text], one entry for each run in dispute. **The worker copies disputed into the entries
  it sends to generate ({id, text, disputed?}).** The prompts translate, summary, extract and statement_draft have version 2, which explains it. Export contexts have the words with everything.
- Certificates cover form 2 of the transcript: {"format": "echoes-transcript-v2", "segments": [[id, revision, start, end, label, name, role, text, [[at, count, text, disputed, alt, alt_from], ...]], ...]} as canonical JSON.
  transcript_format (1 or 2) is in certifications and in manifest.moment. transcript.canonical.json has the form of the certificate that holds, so a pack of an item certified earlier still verifies.
- second_request is a flag of the segment, like the others. Unknown flags are kept. Flags are stored in clear, so one that is not made of a-z, 0-9 and _ (at most 60) becomes "unknown"; more than 20 end with "more_flags".
- hidden_content {places}: warnings are stored in clear and stay in the audit log, so a place is a number and never the name of a sheet: "sheet3", "sheet3/rows4-9", "sheet3/columns2", "slide7", counted from 1. Anything else is left out
  with shortened:true. hidden_content and tracked_changes are always serious.
- GET /settings/ai: last4 is null when the key has fewer than 12 characters, because four of them would then give too much away.

## 18. Evidence rules added after the first audit (takes precedence over earlier sections)

- **Certify binds to text.** POST /items/{id}/certify {expected_transcript_version, note?}; 409 transcript_changed when stale. GET /items/{id} and /segments return transcript_version. The certificate stores and audits
  transcript_sha256: SHA-256 over the canonical ordered list of (segment id, revision, start, end, speaker label, speaker name, role, text). Certifications are append-only rows; reopening closes one, never erases it.
  Statement submit, sign and lock likewise take expected_version and store the content hash.
- **Maker-checker looks at everyone who worked on it.** Whoever wrote any human revision, speaker change or translation edit in the current pass may not certify it; the same for statement versions. allow_self_certify stays as the audited exception.
- **The chain's end is protected.** Each checkpoint signs the head, the entry count, its own number and the previous checkpoint's hash. Verification fails when the head, count or checkpoint number is below the highest ever recorded, when a
  non-empty chain older than an hour has no checkpoint, or when checkpoints are not consecutive. Each department's head is written into the platform chain at every checkpoint. GET /audit/heads returns signed heads
  for safekeeping elsewhere, the web audit page offers it as a download, and "echoes-api verify-audit --against heads.json" checks a chain against a saved copy.
- **Every model call is registered before it is sent**: a "sent" row and audit entry commit first, the outcome is a second row. A sent row with no outcome shows as "outcome unknown". request_sha256 covers the exact body sent, glossary included.
  Glossary terms have a classification (default internal) and are left out when the gate would refuse them.
- **An evidence pack describes one moment.** Its version and state are fixed at claim and compared at assembly; a difference means the job starts again. They are in manifest.json. The statement's canonical document, hash and lock signature are in the pack
  and verify.py and VERIFY.html check them.
- **Speaker labels** are system-made only (Speaker N, Channel N). Names live sealed in speakers, with an append-only sealed history.
- **Translation line edits** keep every revision. segment.edited, speaker and translation audit entries carry before and after SHA-256 values keyed with the item key, so short texts cannot be guessed from them.
- **Account recovery cannot open content by itself.** After an administrator resets a person's password or second factor, that account's department and workspace access is suspended until an admin of that department (not the one who did the reset)
  restores it: GET /access-restorations ; POST /access-restorations/{id}/approve. If a department has no other admin, a second platform admin may approve. The person sees plainly why they have no access. Audited on both chains.
- Shapes the web app reads and sends for section 18 (added by the web app author; full types in web/src/lib/types.ts):
  - GET /items/{id} and GET /items/{id}/segments ({items, transcript_version}) both carry transcript_version. The web app certifies with the version that came with the segments on screen. Every change to text, speakers or
    speaker names raises it. Item and Statement also have worked_on_by_me: bool (the caller worked on the current pass, so may not certify or lock unless allow_self_certify); last_edited_by stays.
  - POST /statements/{id}/submit, /readback, /sign and /lock take expected_version (= Statement.version). A stale one answers 409 version_conflict, as PUT does. Signing and changing status alone do not raise version.
  - PATCH /segments/{id} {speaker} takes a label that the item already has (400 for any other). PUT /items/{id}/speakers takes the existing labels with name and role; it adds and renames no label.
  - GET /audit/heads takes the same department_id= or platform=true as /audit and answers a JSON file (Content-Disposition: attachment).
  - GET /audit/verify also has problem: null | "entry_changed" | "shortened" | "no_checkpoint" | "checkpoint_missing" (null when valid; no_checkpoint only for the platform's own chain, section 32). broken_at may be null when no single entry is at fault.
  - ModelCall.status is ok | error | refused | sent. "sent" means no outcome was recorded; the web app shows "Outcome unknown". ModelCall.request_sha256 (or null) stands beside input_sha256.
  - GlossaryTerm.classification; POST /glossary takes it (default internal).
  - Rendition segments have revision and edited. GET /renditions/{id}/segments/{segment_id}/history -> {items:[{rev, text, source:"machine"|"human", author:{id,name}|null, at}]}, oldest first, viewer and above.
  - GET /access-restorations -> {items:[{id, user:{id,display_name,email}, department_id, department, reason:"password_reset"|"mfa_reset", reset_by:{id,name}, reset_at, may_approve: bool}], next}: open ones only, for admins of the
    department and for platform admins. may_approve is false for the person who did the reset, for the account itself, and for a platform admin while the department has another admin. POST /access-restorations/{id}/approve -> 204.
  - Me.suspended: [{department_id, department, reason, since}] (empty when nothing is suspended). The suspended grants are left out of me.grants.

## 19. Security rules added after the first security audit (takes precedence over earlier sections)

- **Only a department's own admins hand out access to it** (department and workspace grants, service-account grants, sign-in group rules that lead there). A platform role never satisfies that check. Two exceptions:
  1. First admin: a department with no admin and no items may be given its first admin by a platform admin, including themselves; it must be a person, not a service account. Setup asks for the first department and whether the
     person setting up is also its admin. Governance shows "also platform admin" beside such people.
  2. Orphaned department: when a department with items has no active admin, one platform admin proposes a person and a second one approves (POST /departments/{id}/admin-proposals, POST /admin-proposals/{id}/approve). With only one
     platform admin, the proposal takes effect after 72 hours, is shown to every member of the department meanwhile, and any member can object, which stops it.
- Sign-in group rules pointing at a department need that department's admin to create or approve them (state "pending" until then). A person who gains department access through a rule appears in the department's access list with the rule named.
- API keys of a service account with department access can be created only by an admin of that department. A new invitation for an account that was already active counts as a reset (section 18: access suspended until restored).
- require_totp_for_platform_admins, when on, applies to every sign-in path.
- Limits: e-mail input is validated and length-capped before any use; limiter keys are hashed, expire by age on a timer and have a hard ceiling; per-address limits group IPv6 by /64. Failed sign-ins for unknown accounts are counted, not stored
  one by one. Too many wrong passwords slow down that address and account pair; the account as a whole is only slowed, never shut, and step-up in a live session has its own counter.
- Bodies: every route has a sane limit; multipart fields are capped while streaming and the workspace check comes before the file is read. At most 5 unfinished uploads per person (those of a batch not counted, section 40) and a department-wide ceiling on unfinished bytes; an upload part is
  read only after its upload is found and allowed. New files are refused when free space is below 5% or 2 GB.
- Deployment: ECHOES_TRUSTED_PROXIES is the one proxy address. A forwarded address that is present but not trusted raises a notice on the health page naming ECHOES_TUNNEL_FROM. The worker API listens on the private network only. Migrations run in a
  one-shot "echoes-api migrate" with the owner login; the running API has no owner login and refuses to start when the schema is not current (it still migrates itself when DATABASE_OWNER_URL is given, as on bare metal).
- Shapes the web app reads and sends for section 19 (added by the web app author; full types in web/src/lib/types.ts):
  - POST /setup also takes department (the name of the first department) and department_admin: bool (the person setting up is its admin as well).
  - Department.admin_state: "ok" | "empty" (no admin and no items) | "orphaned" (items but no active admin). With "empty", POST /grants {email, scope:"department", scope_id, role:"admin"} from a platform admin is accepted.
  - AdminProposal: {id, department_id, department, user:{id,display_name,email}, proposed_by:{id,name}, proposed_at, takes_effect_at (null when a second platform admin has to approve), may_approve, may_object}.
    POST /departments/{id}/admin-proposals {email, reason} -> AdminProposal. POST /admin-proposals/{id}/approve and POST /admin-proposals/{id}/object {reason} -> 204. The open one is in Department.proposal (null otherwise), and
    Me.admin_proposals lists the open ones of every department the person belongs to, also through a workspace only.
  - OidcRule.state: "active" | "pending". GET /oidc-rules also answers department admins, with the rules of their departments. POST /oidc-rules/{id}/approve by an admin of that department; DELETE refuses or removes it, by the same
    admin or by a platform admin. Grant.rule: name of the group when source is "oidc", null otherwise.
  - Governance.departments[].admins: [{id, name, platform_admin: bool}].
  - SystemHealth.untrusted_proxy: {address: string} | null: the peer that sent a forwarded address without being trusted.

## 20. Certifying with words still in dispute

- The API counts the words still marked (models disagree, no person has settled them) in the exact version being certified. When the count is above zero, POST /items/{id}/certify needs accept_open_marks equal to that count and a non-empty note;
  otherwise 409 open_marks {count}. Nothing is certified by the refusal.
- The count and note are stored in the append-only certification row, in the item.certified audit entry (the count only, not the note's text), in manifest.json and in the lineage. Exports of a certified text with open marks say so on the first page
  and keep the marks in the text.
- The web app shows the count, lets the person go to the words, and asks for a tick and a reason to certify anyway.
- Dashboard "Audit logs intact" names the ones not checked yet separately from the ones that failed.

## 21. Three ways round the department boundary, closed (takes precedence over earlier sections)

- **Mail settings.** Whoever controls the mail server can receive a reset link and an emailed code, which together are the whole account. The mail settings in the server's environment are trusted. A change made in the web app (provider, server, port,
  user, token, sender) is "unconfirmed" until a second eligible platform admin approves it (POST /settings/mail/confirm) or someone runs "echoes-api confirm-mail-settings" on the server. While unconfirmed, mail is sent, but a password reset or
  second-factor change completed through an emailed link or code suspends department and workspace access exactly as an administrator's reset does. Every platform admin and department admin sees an alert, and it is on both kinds of chain.
  GET /settings/mail returns confirmed, changed_by, changed_at.
- **Orphaned departments.** If a platform admin's action (disabling, resetting, re-inviting, revoking) in the last 90 days took away the department's last active admin, the 72-hour path is closed. It then needs a second eligible platform admin, or
  "echoes-api approve-admin-proposal <id>" on the server. The proposal says which of these it needs (needs: second_admin | server | wait).
- **First invitations.** When mail works, the invitation link is only mailed: invite_url is null. When it is shown (no mail), the account records who saw it, and a department admin giving that account access is told so
  (GET /users and the grant dialog: invite_seen_by) until the person has changed the password in a session that was opened with a code sent to the address, or through a link that was mailed to it. A new password alone shows nothing: whoever used the link could have set it, too.
- Server commands are audited as "server operator" with the operating-system user name.

## 22. Rules added after the first web audit (takes precedence over earlier sections)

- **Handing the device to a witness.** POST /me/handover {statement_id, expected_version, role} puts the session in handover: the server then answers only GET /me (reduced to {handover:{statement_id, version, role}}), GET /statements/{id}/signing
  (the text to sign, nothing else), POST /statements/{id}/sign for that version and role, and POST /me/handover/end {password} or {step_up}. Everything else, events and media included, answers 403 handed_over. It survives a reload and a new tab,
  because it belongs to the session. Ending it needs the officer's password or a fresh code (single sign-on: signing in again). Start, signature and end are audited. Wrong attempts are limited like step-up. A handover left for 30 minutes ends the session.
- **Sessions and typing.** A session still ends after 30 minutes without use. The web app calls POST /me/active at most every 5 minutes, and only after real input, playback or while recording. When a session ends, the page stays mounted under a
  sign-in dialog that covers it completely (opaque, content hidden from assistive technology too); the same person carries on, a different person starts clean and nothing of the first person's is shown or kept in the page.
- **Background requests.** Requests the page makes by itself (polling, refetching after an event, the event stream) carry X-Echoes-Background: 1. The server answers them but does not count them as use, so an open page does not keep a session alive.
- **Certify and submit pin what was read.** The version sent is the one shown when the person last confirmed seeing the text, not the newest one fetched. A change by someone else shows who changed what and needs "I have read the change".
- **Uploads.** GET /uploads/{id} and complete answer {state:"complete", item_id} to their owner for 7 days after completion, so a lost answer never makes a second item. POST /uploads takes an Idempotency-Key.
- **Translation lines** are saved with expected_revision; 409 revision_conflict when stale.
- **PATCH**: a field that is absent is unchanged, null clears it where it may be empty. A certified item refuses a changed title, not an unchanged one, and its classification may be raised at any time, lowered only with a reason.
- **Search words** are sent in a POST body (POST /search), never in an address. Browser titles never carry item, case or person names.
- **Names of classification levels.** Values stay the same. Shown as Public/Umum, Internal/Dalaman, Confidential/Sulit, Highly confidential/Sangat sulit. The word Restricted is not shown, because it is the lowest official level in Malaysia (Terhad).
  The access flag "restricted" is shown as Named people only/Orang yang dinamakan sahaja. The person adding a file chooses the level; nothing is preselected unless the department has set a default.

### 22.1 Shapes the web app uses for sections 21 and 22 (written by the web builder; the mock server answers the same)

- GET /me during a handover: {handover:{statement_id, version, role, ends_at, ends_with}} and nothing else. role is witness or interpreter. ends_with is "password", or "sso" for an account without an Echoes password. POST /me/handover answers the same object.
- During a handover the server also answers GET /status, POST /auth/step-up and POST /auth/code/resend (needed to end it with a fresh code). An "sso" handover is ended by going through GET /auth/oidc/start again as the same person: the old session ends and
  the new one is not handed over. The web app treats 403 handed_over from any other call, in any tab, as "ask GET /me again".
- GET /statements/{id}/signing: {id, version, classification, language, template:{name, header_fields, opening, closing}, header, blocks:[{id, type, question, answer, text}], suggested_name, signed}. No links to the recording, no gaps, no names of the staff.
  suggested_name is the interpreter named at the read-back or the speaker marked as witness, else null. signed says whether this role has signed since the handover began, so that a reload shows the thank-you page and not the form again.
  409 version_conflict when the statement is no longer at the version that was handed over; nothing about the change is told.
- POST /me/handover/end: a wrong password is 400 wrong_password, a wrong code 400 invalid_code, too many 429 rate_limited with Retry-After. 204 when it worked. POST /me/active answers 204.
- PUT /me/mfa checks the code of the new app first (400 invalid_totp) and then the step_up (400 invalid_code), so that a slip with the new app does not use up the step_up.
- POST /uploads with an Idempotency-Key seen before from the same person answers with that upload as it is now: {state:"receiving", id, part_size, received, ...}, or {state:"complete", id, item_id, item} once it is finished. GET /uploads/{id} answers the same.
- Department settings carry default_classification (a level or null). Null, the value for a new department, means that nothing is preselected.
- POST /search {q, workspace_id?, department_id?}. The title filter inside a case is done in the browser, so GET /items never carries typed words.
- GET /settings/mail also carries may_confirm. POST /settings/mail/confirm takes {changed_at, step_up}, where changed_at is the one shown to the person who approves, and answers the settings. 403 for the person who made the change, 409 mail_changed when the
  settings changed meanwhile, 409 nothing_to_confirm when they are confirmed already.
- POST /statements/{id}/sign during a handover answers the same object as GET /statements/{id}/signing. A second signature for the same role is 409 already_signed. The officer's own signature is made in the officer's session and answers the statement.
- The disposal list in GET /governance has ids only. The web app takes the titles from GET /items, not GET /items/{id}, because that one is audited as a view. A person who may not read the items sees "Item 1", "Item 2".
- X-Echoes-Background: 1 is sent with the event stream, everything that is loaded again after an event, the 20-second poll of the health page, the questions about an upload that is being checked, and GET /me when the page asks by itself (return to the tab,
  the end of a handover, the retry on the offline page). It is not sent with what a person started, which includes the parts of an upload, and not with POST /me/active.
- AuditEntry.actor_name for actor_kind "server" is "server operator (<name on the server>)"; the web app translates the words before the bracket. signin_error=sso_not_fresh on the sign-in page has its own message.
- Every grant in GET /grants and in the answer of POST /grants carries user.invite_seen_by ({id, name} or null), because a department admin does not read GET /users.

## 23. Rules added after the second API audits (takes precedence over earlier sections)

**What an outsider can verify**
- The signing key's fingerprint is public: GET /api/v1/signing-key -> {fingerprint, public_key, since} without sign-in, on the Governance page, and in every heads export. If the key row is missing while checkpoints exist, the API refuses to start.
- verify.py and VERIFY.html give one of four verdicts: "Changed or damaged" ; "Not signed by this Echoes. The contents match the signature, but the signature was made with another key." (fingerprint entered and different, nothing else wrong) ; "Complete and unchanged since it was signed, but the signer is NOT confirmed" (no fingerprint entered; says where to get it, and that a pack can be signed by anyone) ; "Complete,
  unchanged and signed by this Echoes" (fingerprint entered and equal). The word intact alone is not used. Beside the verdict: certified or NOT CERTIFIED, by whom, when, open marks, warnings acknowledged, statement state. A missing or unreadable file gives the first
  verdict, never a program error. VERIFY.html walks the ZIP directory by its size and rejects entries the end record does not count.
**Heads outside the database**
- Once a day, and on "echoes-api export-heads", the signed heads of all chains are written to ECHOES_HEADS_DIR as heads-<date>.json (create only, never overwritten) and, when AUDIT_HEADS_TO is set, mailed there (hashes and counts only). Both are optional but
  the health page and an alert say so when neither has worked for two days. At start and daily the API checks its chains against the newest and the oldest file in that folder. A failed chain check is itself written to the platform chain, and its alert closes only when
  an admin acknowledges it with a note.
**The database role of the running API**
- Triggers: audit_marks only follows the newest audit_log row and never goes down; closing a certification needs reopened_by and a reason; items.status can be certified only while an open certification exists.
**Who sees what**
- Reports without a department hold totals only: no item ids, hashes, names, reasons. The same for /model-calls: platform roles see calls without item_id, job_id, hashes and requester; department callers only calls of items they may see. Short-text hashes are keyed as in section 17.
- The glossary needs a department role; reading it is audited. A report file is given to the person who ran it, or to others only after it is built again with their own access. access_review needs a person, not a key; security_events and audit_activity need the audit:read scope.
  Workspace-level access_review needs a workspace admin and shows that workspace only. Alerts of a department are acknowledged by that department's admins.
**Outgoing connections**
- webhook_hosts entries are host or host:port (default 443); names without a dot and IP literals are refused, and loopback, link-local and Echoes' own networks are refused even when listed. SMTP ports are limited to 25, 465, 587 and 2525, and the same address check applies except
  for private addresses, which an on-premises mail server may have. At most 5 event streams per person.
**Smaller rules**
- Schedules make every missed period, one at a time, oldest first (at most 12, the rest noted), and show last_run_at and last_error. output_sha256 covers text, times and speakers. More than 100 warnings: the last one says how many more. A join that fails for lack of space keeps the
  parts. Signatures made outside a handover are marked so in the lock document (since section 32 no new ones of a witness or an interpreter). The chain line on the health page is not ok when the last check is over two hours old. GET /items/{id} carries the certification note and open marks count. Provider error codes are capped at 60 characters. The worker
  may not name pack members that the API writes. Unknown HTTP methods share one metrics label. Upload titles are wiped with their item. X-Echoes-Background is honoured (section 22).

### 23.1 Shapes the web app uses for sections 23 and 24 (written by the web builder; the mock server answers the same)

- GET /system/health carries heads: {ok, message, folder, mail, last_saved_at, last_compared_at}, as built in the API. The web app tells the two reasons for ok = false apart: nothing saved for two days, or a log that does not match (last_saved_at is recent, or the message says "do not match").
- The alert for two days without a copy has the kind heads_not_saved. POST /alerts/{id}/acknowledge without a note of 3 characters or more is 400 reason_required. A chain_broken alert stays open after that until the check passes again; the web app says so.
- GET /reports/schedules: last_run_at is a time or null, last_error is plain text or null.
- GET /model-calls for platform roles, unless they name a department of which they are an admin: item_id, job_id, user, prompt_sha256, input_sha256, request_sha256 and output_sha256 are null. The web app then says that these are shown only to people who may open the item.
- GET /signing-key is read on the Governance page and on Check a file, where the four verdicts of VERIFY.html are quoted word for word in English and explained in the language of the reader. Changing a verdict there means changing it in web/src/pages/check.tsx.
- A recording with the warning playback_missing is shown without a player: passages keep their times, and nothing offers to play. GET /items/{id}/media is then 404.
- from and to in the answers of dashboards and /reports/runs are moments: to is the midnight after the last day. The web app shows and draws the last day, never the day after it. The kinds in jobs are the ten job kinds of the API (ingest_media, ingest_document, ingest_web, ...).

## 24. Worker rules added after the third worker audit (takes precedence over earlier sections)

- **Certified with open marks** is said wherever the certificate is mentioned: PDF, DOCX, TXT, bilingual, section 90A sheet and JSON carry the count and the note next to "Certified by". A sheet or export never says certified without it when open_marks > 0.
- **A scan with a hidden text layer** (a picture covering most of the page with text over it, as copiers make) is machine text, not typed text. With AI on, the page is read like a scan and compared with the layer: where they agree nothing is said, where they differ the
  model's reading is kept with the layer's reading in the disagreement mark, and what only one of them has is kept and marked. With AI off the layer is used and text_layer_from_scan {pages} is raised, serious, once per file: stamps and handwriting on those pages
  were not read. A page that is born digital with a background picture is told apart by its text being visible (render mode not 3 and not covered).
- **Sound without words.** After joining, every stretch of 20 seconds or more that sounds like speech and has no words is sent again once, by itself. What is still empty is raised as speech_without_words {ranges}, serious. An empty or cut answer for a part is never accepted silently.
- **Playback files** are checked: the program must have succeeded and the length must match what was decoded, otherwise it is made again with fewer threads, and then playback_missing is raised as information while the transcript goes ahead.
- **The section 90A sheet** lists the source warnings with whether a person acknowledged them.
- **TXT** exports of translations set source and translation one under the other; every machine-made text carries its notice in every format, and lines a person corrected are not called machine-made. Files translated in place
  carry it in both languages: Office files only in their properties (Comments), so that their layout stays; HTML, TXT and Markdown at the top; VTT as a NOTE; SRT as a cue with the number 0.
  JSON exports hold certification {certified_by, certified_at, open_marks, note, statement} and rendition_notice.
- **Level names** come from classification_label in the job context.

## 25. The other reading, and rules added after the fourth worker audit (takes precedence over earlier sections)

- **A word in dispute carries the other reading.** Word gets two optional fields: alt (string, at most 200 characters; "" means the other reading has nothing here) and alt_from: "second_model" | "text_layer" | "stored_value". They travel from the worker through the API (sealed with the words,
  returned in /segments, in lineage and in the evidence pack) to the page and the exports. A run of disputed words carries its alt on the first word, the others have alt_span: true. Exports print it once in place: RM 8,000.00 [copier text: 3,000.00]
  or [second model: ...]. The page shows it when the word is chosen, with "use this instead", which is a normal human edit. Settling a mark keeps the alt in the history. Translation, summary and extraction use the main reading only and are told in the
  context that the word is in dispute.
- **alt always replaces the whole marked run.** It is what would stand in place of the marked words if the other reading were right, whatever its source. When the other reading has extra words where the main one has none (a tracked deletion, words only the second model
  or the text layer has), the neighbouring word is marked and alt holds the extra words together with that word: "paid quickly" with "RM3,000" deleted gives alt "RM3,000 quickly" on "quickly". The next word is used, or the last one when there is no next.
  In speech this holds only within what one person says without a pause. At a change of speaker, or in a pause of the first model that has room for them, they go with a neighbouring word only where the second model's own speaker labels say whose they are, or
  where they run on with the words of one person; they can also be divided between the two sides. Where the labels do not settle it (none, or the same one for everybody) they belong to nobody. What the second model gives to somebody else, what belongs to nobody, or a whole sentence that stands apart in time, goes with no word: it is a segment of its own (second_model_only), with the speaker if the labels of the two
  models match clearly for that person, otherwise with speaker null, which readers show as not known. Each such segment, also one of a single word ("Tidak" can be the whole answer), adds its range to second_model_heard_more, which is serious. Its times are kept between those of its neighbours when the clock of the second model
  is off; it then carries no_timing. alt "" means the
  marked words are absent in the other reading. Taking the other reading therefore never removes a word that both readings have.
- **Scans with a text layer**: one line per disagreement in this form, but only where the words around it in the copier's line are the same as the model's there. A number stands beside a number only when something other than a number in the same copier line or row agrees there, as a name does, or when the places of the lines prove the row. Otherwise it is a line of its own and the
  amounts of the model that it may belong to are marked. A layer that reads a table column by column is put into rows by the places of its lines on the page, each column only if the amounts that both readings have show that its rows are right (a scan may be turned), or without
  places only when the whole table fits and no line of it is left over. A line without a place does not cost the others theirs. Where two places fit equally well both are marked, and one stretch holds the reading of both or it is a line of its own. Where the copier left out one of two like cells of a row, its words stand for the whole stretch ("RM 1,500.20" for "RM 1,500.00 RM 8,500.00"). Everything else that the copier has is a segment of its own, labelled with where it comes from (text_layer_only). The model's words that such a segment may belong to have d: true and no alt, because nobody knows which
  reading is theirs; alt "" is sent only where the copier surely has nothing.
- **Numbers**: both comparisons count every sign that can change an amount, a date or a time (8.000 and 8,000, 12:03 and 12.03, 5% and 5, -500, - 500, 500-, (500) and 500, <500 and >500, ±5, ~500, 500+, 4(2) and 42 are different). kedua-dua and kedua dua are the same. Only a comma or an apostrophe that groups thousands, and the space between a sign or RM and its number, are style.
- **A second request for a silent stretch** is compared with the words already held before anything is inserted: words that match in order move to the better time instead of being repeated; what cannot be placed raises join_uncertain. Inserted words carry the flag second_request.
  The stretch is sent with 15 seconds of context on both sides, so that speaker labels can be matched. On split channels, a stretch the other channel explains (it has words there, or is 10 dB louder) is not sent.
  When that request returns nothing for the stretch, it is sent one last time alone, without the louder context, because a faint voice may be heard only so. When this also returns nothing, speech_without_words is serious only if the stretch has the changing pitch of speech; otherwise sound_without_words {ranges} is information.
  When words do come back from the request alone, faint_words_unsure {ranges} is raised, serious: a model can make up words from faint sound, so somebody must listen.
- **Word files with tracked changes**: insertions are read as text, deletions are kept in alt with alt_from "tracked_change", and tracked_changes {count} is serious. **Excel**: numbers read as Excel shows them, with the stored value in alt when digits are hidden; comments are read with their cell;
  hidden rows, columns and sheets are read and named in hidden_content {places}, serious. The same for hidden slides.
- alt_from therefore also takes "tracked_change". Flags and codes unknown to a reader are shown with a neutral text, never dropped.
- **What the worker sends for this** (details for readers):
  - Flags: second_request (the segment came only when the stretch was sent again), text_layer_only and second_model_only (the segment has text that only the copier or only the second model has; its words have d: true and no alt). Both come with disagreement. hidden_in_file (a cell in a hidden sheet, row or column of a workbook).
  - An alt that would be longer than 200 characters is shared out over the words of its run, so that every part fits. Where one word has to carry all of it, it is shortened with an ellipsis and the full text follows as a segment of its own (text_layer_only,
    second_model_only, or for Word the next form).
  - A deleted paragraph, or a deletion too long for alt, is a segment of its own with the text "[…]" for each piece and the deleted words in alt; its locator ends in /deletedN when the paragraph has other text. Nothing of it is ever written into a translated file.
  - A run of words that goes over a change of speaker or a long pause is shared out over its segments in the same way. When a second request brings words that the second model had heard already, they leave its reading.
  - Around a silent stretch the worker sends 15 s, and up to 60 s when several people speak in the recording but only one of them within 15 s. The last request, for the stretch alone, is made only when nothing came for it and it has the changing pitch of speech; its speakers carry new_speaker_label. Places where the other voice of a split recording explains the sound are left out.
  - A comment in a workbook has the locator Sheet!G4/comment1. stored_value is no dispute, so those words have no d. A number format that shows nothing (;;;) is shown as its value.
  - PDF reports print at most 3,000 rows of all tables together and say how many are left out and that the Excel file has them.
  - The first page of such a report names the tables that are cut.
  - Exports name a hidden sheet beside its number, from the locators of the segments with hidden_in_file; the warning itself has only the number. In TXT, SRT and VTT several words with one other reading stand between ‹ and ›. The legend says so, in VTT as a NOTE; SRT has no place for one.
  - **Signs of the document in plain exports.** TXT, SRT and VTT put a backslash before every bracket of the text itself (square, angle and other brackets of any script, and ‹ ›), whatever stands in it. Not before ( ), { }, 「 」 and quotation marks, which Echoes never uses. A backslash
    directly before such a sign is doubled. So a bracket without a backslash is always from Echoes, and everything that Echoes adds to a line of TXT and SRT stands in brackets: "[00:00:09] [Pn. Devi] text", a translation "[English] text" (before: "Name: text", "English: text"). A line break inside a
    passage goes on eight spaces further in. In VTT the speaker is only in the voice tag. The legend says all this in TXT, in VTT as a NOTE; SRT has no place for one. The signs that turn the direction of writing by force (U+202D, U+202E) are left out there.
  - PDF and DOCX have no backslash in the text: marks of Echoes are smaller, in another colour, and the speaker has a column of its own. Their legend says so when the document has such signs. Text copied out of a PDF loses this. Brackets inside another reading have the backslash in every format.
    All this is done only while printing: the stored text and the JSON export stay as they are.
  - Every passage with speaker null, where others have a speaker, is printed as "Speaker not known", whatever its flags are.
  - A segment with speaker null, in a recording where others are named, goes to the summary, extraction and statement models with speaker "not known". The worker adds a question for each of them to the gaps of a statement draft, which the page shows as still to ask: 00:01:02: who said "Ya."? At most 40, and
    then one for the rest. A second one within the same second has (2). In the quoted words every kind of quotation mark is an apostrophe and line breaks are spaces; after 160 characters they end with … and (shortened).
  - **Links that the model left out.** A block of a draft that seems to use the words of such a segment without naming it gets the link from the worker, at the end of segment_ids, so that section 28 marks it. The log has only the count (statement.links_added). It is added when four or more words
    in a row are the same that no named segment of the block has; or when the segment is close (between the segments of the block, beside them, or within 30 s) and the block has a word of it that no named answer explains; or when it stands directly beside them and less than half of the answer is explained by
    the named answers, which is how a translation or other words look. A question does not explain an answer: "Awak terima atau tidak?" is no source for "Tidak." In doubt the link is added.
    An answer to an earlier question explains nothing either: where a block names its question, but no named answer after it, the segment that follows the question directly is linked, whatever else the block names, and of others behind it those with a word of the answer, or all when none has one. When a block has a question and names only what was said before it, its question is looked for in the
    transcript and the same holds there.
    It can be needless: mostly where the answer was put into the first person or into another language right beside such a segment. It does not catch: a short word that the named answer has as well; other words or a translation when most of the block is explained by the named answers, or when the segment is not directly beside
    them; a block that names nothing near the place. The question in the gaps is there in every case.
  - The statement PDF, also in the evidence pack, prints "Not established who said this" under each block with speaker_unknown: true, and explains it below the blocks. Labels are in English and Malay, like all labels of the exports; a statement in another language takes the language of the person who exports. speaker_confirmed is not printed.
  - **Report of the recording device (item.capture, section 29) in exports.** PDF, DOCX, TXT (transcript, translation, summary, facts), the section 90A sheet and, as a NOTE, VTT have a part "What the recording device reported": it says first that Echoes did not measure it, then the times by the clock of the
    device, how the recording ended, how much is missing from the file and how much is in the file as silence (microphone_muted, never called missing), and the first 12 stretches with at_ms, length and reason. The rest is given as a count and a length. The JSON export has all of item.capture. null prints nothing.
  - Transcripts and translations also have a line at at_ms: "[00:15:30] [Device report: 40 s of sound missing here (the device went to sleep)]", in PDF and DOCX a coloured row. When at_ms is inside a passage the line follows that passage and says so. At most 5 lines stand between two passages, then one with the count of the others.
    In SRT and VTT no cue with words changes its times: the line has a cue of its own of 1 to 5 s where there is room, otherwise it stands in the cue at that place or the next one. SRT has no place for the report at the top. The statement PDF does not print the report.
  - **Warnings about the source in the statement PDF**, alone and in the evidence pack: the serious ones, in the same words and with the same acknowledgement as in the transcript, in a part of their own after the signatures and before the record. One sentence above says that they concern the recording or document and are not part
    of what was signed. recording_interrupted is one summary without the list of stretches. Warnings that are only for information are not printed there. Nothing is printed when there are none.
  - **Changes about speakers and the read-back in the statement PDF**, alone and in the evidence pack: marks_removed, speaker_named and interpreter_dropped (section 31) in a part of their own after the signatures and the warnings and before the record. Parts of the statement have the number that is printed beside them (Q3, item 4),
    "a part that is no longer in the statement" when it is gone; the words of the recording have their time. Nothing is printed when all three are empty.
  - **Whose device (section 32) in the statement PDF**, alone and in the evidence pack: every signature of a witness or an interpreter, also of a version that was sent back, has a line from handed_over. false and null (or no field) are in a coloured box under the signature: signed in the officer's own session, or not known. true is a quiet
    line. An entry in signed_without_handover counts before the field of the signature. The officer's signature has no line. other_unlocked_at_lock stands in the part about speakers and the read-back, with name, version, state, language and id of each statement; null and [] print nothing.
  - capture.paused_ms above 0 is printed in the report of the device as time paused by a person, which is not missing sound. earlier_interruption_reported and recording_length_differs come from the API only; the worker has the words for them and never sends them.
  - duration_ms of ingest_media is counted from the decoded sound of the first sound track, never taken from the container (checked for WAV, W64, MP3, FLAC, Ogg, Opus, WebM, Matroska, AAC, M4A, ALAC, MOV, AIFF, CAF, AU, WMA, 3GP, TS, MPEG, FLV and AVI: at most 50 ms off). It is the length on the time line of the player: where the time stamps of a file
    jump, the hole is filled with silence and counts, and sound that begins after the picture counts from the start of the picture. A recorder that leaves such a hole for a stretch it calls missing therefore gives a file that is longer than reported_ms by that stretch, and at_ms lies too early after it.
  - **Versions sent back (sent_back, section 30) in the statement PDF**, alone and in the evidence pack: after the record of the present version, in boxes of their own under a heading that says that these versions and their signatures do not count. For each version: the code in words with the role of the signer, when and by whom
    it was sent back, reason (named as typed by that person, in one line and in quotation marks), who had signed with role, method and time, each with "This signature no longer counts.", the read-back and content_sha256. The old signatures have no picture there; statements.json has them. Nothing is printed when the list is empty.
  - **What people typed, in exports.** Names, also of templates in the statement PDF, are printed in one line and at most 120 characters, then "… (shortened)". Remarks (reason of a version sent back, note of an acknowledged warning, note of a certificate) and the consent text of a signature are one paragraph in quotation
    marks, at most 2,000 characters, then "(shortened here, all of it is in Echoes)"; double quotation marks inside become single ones, and signs that turn the direction of writing are left out. The words of the statement itself are never cut or changed.
  - **Where the text of a statement begins and ends.** In the statement PDF the header, opening, blocks and closing stand beside a line on their left, on every page, between two sentences of ours that say that the text begins and ends there. No text of a block can stand outside that line.
  - **lock_valid in the statement PDF.** false: "Locked on" is not printed. The line at the top says that the lock check failed and what the record says about the time, a red box at the top and in the record says not to rely on the document and to call the administrator, and the foot of every page says so in bold and red.
    A locked statement with lock_valid null or without the field has a box in both places: the lock was not checked here. true prints nothing. An evidence pack with an invalid lock is not made by the API.
  - **What this export does not know, in the statement PDF.** Another status, role, kind of signature or read-back method than those of today is printed as "not known to this export" with its code, and nothing is said that only holds for known ones: with an unknown status not that the statement is locked, nor that it is
    not final. locked_at beside another status than locked is printed as what the record says. A block of an unknown type prints its text, question and answer with a notice. A field that this export does not know and that holds text (not only ids, hashes, times, numbers or flags) is named in a notice at its block, or
    at the top for the statement, template, read-back, signatures and the lists of sections 30 to 32, also inside them (sent_back.signatures.x). **So a new field with text in GET /statements/{id} has to be made known to the worker (_FIELDS and _BLOCK in render/ops.py)**, or every statement has the notice.
  - **Reports of a device that do not add up.** Time that two stretches of missing both name counts once. A stretch that ends before it starts has the length "not known" and is left out of the sum, which says so. When missing_ms differs by a second or more from the time that the list covers, both are printed to the second, in
    the report and in recording_interrupted. A moment that is both missing and muted counts once there. When a length is not known and the total is larger, the text says that the list cannot confirm it. An at_ms below 0, or a second or more after duration_ms, is named as before the beginning or after the end of the file, also in the lines of transcripts and subtitles, which then have no time.
  - The words of recording_interrupted name silent and missing parts separately when item.capture is there; its params alone do not tell them apart.
  - Scans: when a copier's lines have the same words as the model in another order of reading, for example a page read from its end, they are put in the model's order if at least 1.3 times as many words agree then. Known limits: an amount that stands on the page twice can be compared with the like amount of the next row where one name
    stands for two rows. It is then marked, but the other reading is a line of its own, or is missing when the same amount stands in another row.
  - In a Word table, w:cellIns and w:cellDel count as tracked changes even when the text in the cell has no mark of its own. A deleted cell is sent like a deleted paragraph.
  - The notice in subtitle files has a cue of its own only when there is a second or more before the first words. Otherwise it stands above them in the first cue.

- Who may certify or lock instead (web): where the four-eyes rule keeps the reader from certifying a transcript or locking a statement, also while words are still marked, the page says so and names who may do it, from certifiers and lockers (section 27). Only when an older server
  does not send these fields does it take the admins of the case from GET /grants, which does not say who is disabled, suspended or worked on the text as well.

## 26. What the sign-in service says after the sign-in (takes precedence over earlier sections)

**The provider ends a session: OpenID Connect Back-Channel Logout 1.0**
- POST /api/v1/auth/oidc/backchannel-logout, form field logout_token. Public: no cookie, no X-Echoes, no proxy headers; the signed token is all that counts. 200 with an empty body, also when no session matches. 400 invalid_logout_token for a token that is not valid
  or was used before. 503 provider_unavailable when the provider's keys cannot be read. 404 when single sign-on is not set up. Always Cache-Control: no-store.
- Checked: signature with the provider's keys (RS256, ES256, EdDSA), iss, aud (and azp when there are several), iat, exp (a minute of tolerance), the event http://schemas.openid.net/event/backchannel-logout with an object as its value, sub or sid, no nonce, a jti that was not seen before.
- Each session opened through single sign-on keeps the subject and the sid of its id token, and so does a sign-in that waits for its second step. A token with sid ends the sessions of that sid; one with only sub ends all single sign-on sessions of that person. A session whose
  id token had no sid goes with the subject. Local sessions of the same person stay.
- Ending is revoking. In the same transaction: an open handover ends (handover.ended), waiting step-up and sign-in tickets are deleted, and emergency access that was opened in that session ends (break_glass.ended in both logs, and the alert says so); both carry
  because: "session_ended_by_provider". Audit: session.ended_by_provider in the platform log, one for each session, {session_id, named: "session"|"person"}.
- A sign-in that is still under way when the notice comes does not open a session afterwards (signin_error=sso_expired, or 410 ticket_expired for its code). Notices are kept for at least an hour for this, and until their exp so that a jti counts once.
- Every token is checked, however many bad ones came before it, so nobody can keep a good one out. Bad ones are limited in what they cause: 10 a minute for each address and then 429, one system event a minute (logout_refused, naming the failed check and nothing from the
  token), and for a key nobody knows one new look at the provider's keys, at most every 5 seconds in all and 6 a minute for each address.
- The provider has to reach the API: inside the compose network at http://api:8400, from elsewhere through the public address. In Authentik: logout_method backchannel and logout_uri (deploy/authentik/echoes.yaml).
- Signing out in Echoes or ending a session under My account does not end emergency access; that was so before and still is.

**The provider turns somebody away**
- When the browser comes back with error, the page shows only sso_refused. Administrators see the system event provider_refused (component oidc) with error and error_description in its ids and in its message, each at most 200 characters, without control characters and
  without characters that turn or hide text. It is text from outside: show it as plain text. When the sign-in did not begin in that browser within ten minutes the event says so and leaves the text out, so that a link cannot write to administrators. At most 10 at once and 5 a minute for each address.

**The first sign-in with a new authenticator app**
- Without mfa in the id token Echoes asks for its own code. When it cannot, because no e-mail is set up or it is not working, single sign-on answers signin_error=sso_again: "Your authenticator app is set up. Please sign in once more." Nobody is signed in.
  The next GET /auth/oidc/start in that browser asks the provider for a new sign-in by itself (prompt=login, cookie echoes_sso_again for 15 minutes), because the provider would otherwise repeat its first answer.
- When that sign-in does not name a second factor either, the answer is mail_unavailable, and the system event tells administrators to look at OIDC_MFA_AMR and OIDC_MFA_ACR. Local sign-in is as before.

## 27. Who reads the log, and who can sign off (takes precedence over earlier sections)

**The log of a department is for its admins**
- GET /audit, /audit/export, /audit/verify, /audit/heads, /model-calls and POST /audit/checkpoint with department_id need the role admin in that department: 403 forbidden for its viewers and operators and for members of one workspace only, 404 for everybody else.
  With platform=true, and /model-calls without a department, they are for platform roles as before (viewer; checkpoint admin).
- GET /model-calls?item_id= needs admin in the workspace of the item, so a workspace admin follows the calls of the own case. In a list by department an admin still sees only calls about items they may open: nothing of a sealed case they were not named for.
- Break-glass gives the items and not the log: 403 on /audit and on ?item_id=. /model-calls?department_id= then answers what every platform role gets, without item, job, person and hashes. The admins of the department see the use in /audit, /break-glass, /alerts and /governance/overview.
- Reports audit_activity and security_events of a department: the same people, for running, scheduling and downloading, also for a file that was made before the role was lost. GET /reports offers a report for departments only to those who may run it for one (access_review: operators).
- Who did how much is for admins of the department or workspace: reviewers in dashboards is [] for others, "Corrections by person" is left out of transcription_quality, and evidence_status does not say who made a pack.
- GET /governance/overview?department_id=: break_glass (who and why) and chains are [] for anybody but admins of the department and platform roles.
- An evidence pack holds the history of its item, so GET /exports/{job_id}/file needs operator there for that format, as making one does. Other exports stay open to viewers of the item.
- API keys: the scope audit:read decides, and the account itself needs only viewer in the department. Only an admin of every department that the account reaches can make its keys, and giving it access to one more department cancels keys that were not made by
  an admin of that department. A key does not end when the person who made it loses the role; it ends by its date, by DELETE, or when the account is blocked.

**Who can certify or lock**
- GET /items/{id} has certifiers: [{id,name}] | null, and GET /statements/{id} has lockers: [{id,name}] | null, sorted by name. So do the answers of requests that return the whole Item or Statement. Lists do not have them.
- They name everybody for whom the check of POST /items/{id}/certify or /statements/{id}/lock passes at this moment; it is one function (content/signoff.rs). That is: admin of the case, directly or through the department, and in a sealed case only directly; access not suspended;
  did not work on the current pass or on any version of the statement, unless allow_self_certify is on. The account is not blocked and has signed in at least once. The reader is named too when it is true of them.
- null: the reader is a viewer in that workspace or an API key. These see no list of who has access elsewhere either. []: nobody can. certifiers is [] unless status is needs_review, lockers is [] once the statement is locked.
- They are about people only. Open warnings, words in dispute, a changed version or missing signatures can still stop the person who is named.

## 28. Words of an unknown speaker in a statement (takes precedence over earlier sections, also over the last sentence on speaker null in section 25)

**The mark**
- Block has speaker_unknown: true when it rests on a segment with speaker null in a recording (audio, video) where another segment of the same pass has a speaker. Otherwise the field is absent. The server works it out from the segments each time; it is not taken from the model or
  a client, not stored, and not part of content_sha256 or the lock document. Documents, and recordings where nobody is labelled, never have it.
- "Rests on" follows the words: when the cited segment is joined to another or split after the statement was started, the place where the words are now counts, and with a split both halves.
- It is in every answer with a whole Statement, also for API keys, and in the jobs: context.statement.blocks[].speaker_unknown (format statement_pdf) and context.statements[].blocks[].speaker_unknown (evidence_pack). A printed statement should show it at the block.

**What ends it**
- The segment gets a speaker (PATCH /segments/{id} {speaker}). Nothing else is needed. Whoever does it while a statement rests on the segment has worked on that statement (section 31).
- POST /statements/{id}/confirm-speaker {expected_version, block_id} answers the Statement. Role operator, status draft or in_review, one block for each request. It makes a new version, so whoever confirms has worked on the statement and cannot lock it (four eyes).
  409 speaker_already_clear when the block has no mark, 409 version_conflict, 400 for an id that is not there. API keys cannot do it.
- PUT with a rewritten block: other words in answer (type qa) or text (type para). Capitals, spaces and the punctuation around words do not count, nor does a change of the question only, nor words that already stood in an answer of the version before or in the machine's draft (taking a
  change back brings the mark back). PUT ignores speaker_unknown and speaker_confirmed. When the words stay and the link to such a segment is left out, the server puts the link back into segment_ids.
- A correction during the read-back, which the person confirms.
- Then speaker_confirmed: {by: Person, at, how: "confirmed"|"rewritten"|"readback"} stands in the block instead. It is kept in the content, so it is part of content_sha256 and of the lock document (there by is the id). It holds for the words of the block, question included, and for the
  revision of the places without a speaker: when one of them changes, speaker_unknown is back. In a locked statement it stays.
- Audit: statement.speaker_confirmed on the item, {statement_id, version, block_id, segment_ids, how}, one entry for each block, with the person as actor. A block that goes, or loses its link, writes statement.speaker_mark_removed instead (section 31).

**What it stops**
- 409 speaker_unconfirmed with error.blocks: [block id] on POST /statements/{id}/readback, /sign and /lock, GET /statements/{id}/signing and POST /me/handover. Supplementary statements go the same way. Saving, submitting, sending back and exporting stay possible.
- While the device is handed over the same code comes without blocks, and the message asks to give the device back.
- When a place changes after the read-back, the statement goes back with POST /return. From signed too (section 30). It makes a new version, so the read-back and all signatures have to be done again;
  Statement.signatures lists only those of the present version. The audit entry statement.returned has from (the status before).

**Elsewhere**
- POST /segments/{id}/merge-next is refused with 409 speaker_unknown when one of the two segments has a speaker and the other has none, because the words would become the neighbour's. Two without a speaker can be joined and stay without. Splitting gives both halves speaker null.
- It is refused with 409 speakers_differ when the two have different speaker labels, also when both labels carry the same name. First give both segments the same speaker (PATCH /segments/{id} {speaker}, audited as segment.edited with speaker {from, to}). Nothing else moves words from one
  speaker to another without saying so: a split keeps the speaker, PUT /items/{id}/speakers changes names and roles but no segment, a new pass drops the names, and there are no bulk edits and no way to restore an older revision.
- Prompts summary, extract and statement_draft are version 3: words of speaker "not known" are reported only as said by an unidentified speaker, and never used in a statement.
- Not caught: a block that was new from the start and uses the unknown words without linking to them. Words that move out of a marked block in a save are followed (section 31); otherwise the server sees links, not where words come from. The worker's question "Who said ...?" in the gaps still names the place.

**In the web app**
- A marked part says "Speaker not known" in words, with a button that plays that place and a link to it in the transcript. Operators can confirm it: one part for each dialog, with a box to tick, after typing was saved, and after being told that they cannot lock the statement then. A confirmation that meets a newer version is
  never sent again by itself, because the part may rest on another place by then.
- While a part is marked the page does not offer reading back, handing over, signing or locking, and names the parts. The witness only reads that it is not ready to be signed and that the device goes back to the officer.
- In a transcript where voices were told apart, a passage with speaker null says "Speaker not known", whatever its flags are.

## 29. What the recording device reports, the last editor, signature counts

**capture: interruptions of a recording**
- POST /uploads takes an optional capture, for audio and video only (400 otherwise): {started_at, ended_at, ended_by: "person"|"itself", reason?, missing: [{start_ms, end_ms, reason}], paused_ms?} (paused_ms: section 31). Integrations may send
  it with the scope items:write. Without it an upload works as before. POST /items takes the same as a form field capture with
  JSON in it, checked by the same code.
- It is what the device says. Echoes measured none of it and cannot check it, so everything that shows it must say so. Where Echoes gives it back it carries reported_by: "device".
- started_at and ended_at are RFC 3339 times by the clock of the device, kept in UTC. ended_at is not before started_at and at most 7 days after it.
- ended_by "itself" needs a reason, "person" must not have one: microphone_lost, recorder_stopped, recorder_error, storage_failed, crashed, device_asleep, power_lost, unknown.
- missing is always sent, [] when nothing is missing. Reasons: microphone_muted, storing_behind, device_asleep, crashed, unknown. At most 1000 entries, in order, without overlaps, start_ms < end_ms, none more
  than a minute after the end. Whole milliseconds.
- start_ms and end_ms count from the beginning of the recording without its pauses, as if nothing were missing. So for a browser gap {at_ms, ms}, start_ms = at_ms + the length of all earlier stretches that are not in the file.
- A stretch with microphone_muted is in the file, as silence. The others are not in the file. The server adds at_ms to each entry: its place in the file, and so in the transcript.
- Codes only. An unknown field, code or a text is 400 invalid_request, and the refusal repeats at most the name of a field.
- GET /items/{id}: capture: {reported_by: "device", started_at, ended_at, ended_by, reason|null, missing: [{start_ms, end_ms, at_ms, reason}], missing_ms, paused_ms|null}|null. null: the sender said nothing, or the item is disposed of.
- Kept with the upload under the department's key and from complete on under the item's key, as a file of its own of the kind "capture". No request changes it, and disposal destroys it with the item.
- Audit: item.created has capture: {reported_by, ended_by, reason, missing: count, missing_reasons: {code: count}, sha256}, no times. sha256 is of the stored file, which has something random in it. Export contexts and item.json in the evidence pack have item.capture as above. Other jobs do not get it.
- Warning recording_interrupted, serious, params {missing: count, missing_ms, ended_by_itself: bool}, when something is missing or the recording ended by itself. It is there as soon as the item is. It is acknowledged
  like the others, keeps certifying waiting, and is in the warnings of every export and of the pack. A new pass does not remove it or its acknowledgement, because no pass can hear what is not in the file.

**last_edit in the segment list**
- Every segment from GET /items/{id}/segments, PATCH /segments/{id}, split and merge-next has last_edit: {by: {id, name}, at}|null: who made its present revision and when, null when that was the machine.
  GET /segments/{id}/lineage tells the same readers no less, so nobody sees more than before, and it need not be asked for this. It still writes item.lineage_view.
  Segments in job and export contexts have no last_edit.

**Signatures in the statement list**
- GET /items/{id}, statements[]: signatures_done and signatures_needed, for the present version. Needed are witness and officer, and the interpreter when this version was read back through one.
  done counts those roles once each.
- POST /statements/{id}/lock insists on the same signatures, by the same function (content/signers.rs): 409 signatures_missing with error.signers, those who have not signed: ["witness", "interpreter", "officer"] or fewer, in this order.
  The message names them too. A statement read back without an interpreter needs witness and officer as before.
- When somebody does not sign: section 30.
- Statements that were locked before this rule stay locked and valid; their list entry may say 2 of 3.
- POST /statements/{id}/confirm-speaker answers 409 speaker_already_clear when the part has no mark. nothing_to_confirm is only for the mail settings.

## 30. Sending back a statement that was read back or signed

**The request**
- POST /statements/{id}/return {reason?, code?, signer?, expected_version, expected_signatures}; operator and above, people only. From in_review, read_back and always from signed; 409 statement_locked once it is locked.
- code: signer_refused (does not want to sign, or takes the signature back), signer_unavailable, signature_invalid (wrong person, unusable picture), text_wrong, speaker_unclear, other.
- signer: "witness"|"officer"|"interpreter". Needed with signer_refused, signer_unavailable and signature_invalid, refused with the others. It must be one who has to sign this version.
- reason: free text, 3 to 1000 characters. Optional with code, needed with other and from in_review.
- From read_back and signed code is needed, so that a refusal is recorded also before anybody has signed. From in_review code is refused and reason is needed, as before. All of this is 400 invalid_request.
- expected_version and expected_signatures are needed (section 39); 409 version_conflict or seen_changed when they are no longer right.

**What happens**
- From read_back and signed the version is closed for good and a new one with the same text begins, status draft. It needs submitting, reading back and every signature again. Marks of section 28 stay as they are.
- From in_review the version stays and nothing goes into sent_back, as before.
- Whoever sends back is the author of the new version, so that person counts as having worked on the statement and cannot lock it (403 self_certify, unless the department allows it). Earlier authors stay authors.
- While the device is handed over the route answers 403 handed_over like all others. When somebody else sends the statement back meanwhile, the device gets 409 version_conflict.

**Where it stays visible**
- SentBack = {version, by: Person, at, code, signer|null, reason|null, content_sha256, readback: Readback|null, signatures: [Signature]}: the signatures and the read-back as they were given. code is null only for versions sent back before there were codes.
- Statement.sent_back: [SentBack], oldest first, [] when there are none, in every answer with a whole Statement. Not on the page for signing. Statement.signatures and readback are those of the present version only.
  Statement.returned_reason is the free text, null when there is none.
- GET /statements/{id}/versions: every entry has sent_back: SentBack|null. GET /items/{id}, statements[]: sent_back is the number of versions sent back.
- Sealed with the statement's other content and kept in statement_versions, where nothing can be changed or removed.
- Audit: statement.returned {statement_id, version (the new one), from, sent_back?: {version, content_sha256, code, signer, signed: [role]}}, never the free text.
- The lock signs it: the lock document has sent_back when there are such versions, with by as the id and the pictures of the signatures as hashes, like signatures. In the document echoes-statement-v3 it is always there and holds the read-back of each version too (section 31). Earlier locks stay valid.

**Evidence pack and exports**
- Contexts: statement.sent_back (statement_pdf) and statements[].sent_back (evidence_pack), the same SentBack. The worker should print each one, clearly apart from the signatures that count: version, who, when, code, signer,
  reason, and the signatures it had, marked as sent back and no longer counting.
- statements.json: statements[].sent_back as above, each with content, the exact text of that version whose SHA-256 is content_sha256.
- verify.py and VERIFY.html name each one beside the statement and compare them with the audit log: a version that is missing, added or changed is a problem.

## 31. What leaves a trace: marks, uploads, records against the log, addresses, restores (takes precedence over earlier sections)

**A mark that goes (section 28)**
- When a marked or confirmed block disappears in a PUT, or loses its link, the words are followed first. A block that in the same save got at least six in ten of the block's words, or of the words of the segment without a speaker, gets the link and the mark, and a person has to
  confirm it again. The same holds for words that went in an earlier save and come back.
- Every block that lost its mark is kept with the statement: Statement.marks_removed: [{block_id, segment_ids, by: Person, at, version, how: "block_removed"|"link_removed", moved_to: [block_id], confirmed: bool}], oldest first, [] when there are none. version is the one that the save
  made. moved_to names the blocks that carry the mark now, [] when none does. confirmed: somebody had stood for the block before. It is part of content_sha256.
- Audit: statement.speaker_mark_removed {statement_id, version, block_id, segment_ids, how, moved_to, confirmed}.
- Not caught: a paraphrase, and words spread over several blocks. The removal itself is recorded then too.

**Naming the speaker under a statement**
- PATCH /segments/{id} {speaker} on a segment without a speaker, while a statement of the item that is not locked rests on it, counts as working on that statement: that person cannot lock it (403 self_certify, not in lockers, worked_on_by_me true) unless allow_self_certify is on.
  Changing that name again counts the same.
- Statement.speaker_named: [{segment_id, block_ids, speaker (the label), version, by: Person, at}]. Audit, beside segment.edited: statement.speaker_named {statement_id, version, segment_id, block_ids, speaker}.

**Read-back through an interpreter, other statements**
- Statement.interpreter_dropped: [version]: the earlier versions that were read back through an interpreter, when the present one was read back without. [] otherwise. It is allowed; the page should say it before signing and locking.
- Statement.other_unlocked: [{id, status, version, template_name, language}]: the other statements of the item that are not locked. It does not stop the lock. The lock document names them (section 32).

**The lock document**
- Its format is echoes-statement-v3, since section 32 echoes-statement-v4. It always has sent_back (each with readback, by as an id), interpreter_dropped, marks_removed and speaker_named (by as an id). The first line of the signed message stays echoes-statement-v2.
- A lock with the document echoes-statement-v2 stays valid and is checked as it was made.

**Reports of an interruption and uploads (section 29)**
- capture.paused_ms, optional, whole milliseconds from 0: how long a person had paused the recorder, all pauses together. 0 when it never was paused. A sender that does not know leaves it out.
- upload.started, upload.cancelled and upload.expired carry capture as item.created does, without the hash, when a report came with the upload.
- A report of an interruption is remembered from POST /uploads on (table capture_reports, append-only: counts, a keyed digest, the SHA-256 of the file and of its first 16 MiB). When the same file, or one with the same first 16 MiB, arrives in the same department without a report or with a
  different one, the new item gets the serious warning earlier_interruption_reported {earlier: number of such uploads, missing, missing_ms, ended_by_itself (these three of the latest one), report_given: bool}. Another department is told nothing.
- Not caught: a file that was changed or converted; an upload that was given up before its first part arrived, when it had no client_sha256 (the log has it). The web app should send client_sha256 where it knows it.
- Serious warning recording_length_differs {reported_ms, measured_ms, pauses_known}, when the worker has measured the length. reported_ms is ended_at - started_at - paused_ms - the stretches that are not in the file.
  Allowed: 60 s and 2 % of reported_ms. 60 s is what the clock of the device may move by (it may be set while recording), 2 % is for sample rates and time stamps that are not exact.
  Longer than that always warns, because no recording has more sound than time passed. Shorter warns only with paused_ms: without it a normal recording with a long pause would raise the warning. With 1000 entries in missing nothing is said, because the list may have been shortened by joining.
- Warnings that no worker found write item.warning_raised {warning_id, code, serious, params}, stay through a new pass, and the database role of the API cannot delete them or take back an acknowledgement.

**Records are held against the log**
- Before an evidence pack is made, the server compares with the log of the item: the report of the device, the warnings, their acknowledgements, and for every statement the versions that were sent back, all read-backs, confirmations, removed marks and namings. A difference ends the job with
  record_differs, "No pack can be made until this is looked into. ..." with one sentence for each difference, and writes the system event record_differs (component evidence, level error).
- verify.py and VERIFY.html make the same comparisons inside the pack, in the same words, and call a difference "Changed or damaged".
- For this the log has, besides what it had: item.created.capture.sha256; warning_id in item.processed.warnings; item.warning_acknowledged.record_sha256; statement.read_back.readback_id and record_sha256. The hashes are of records with a salt derived from the item's key, so nobody can guess names or
  notes from the log. The pack holds the records: item.json capture_document; warnings.json record (acknowledged ones); statements.json readbacks[].record.
- statements.json, for each statement: readbacks: [Readback + {id, version, record}], interpreter_dropped, speaker_confirmations: [{version, block_id, by, at, how}], marks_removed, speaker_named.
- What an earlier version of Echoes did not write into the log is "Not checkable", never a problem.
- Both checkers say that the report about interruptions is the word of the device and was not measured by Echoes, that no report does not mean that nothing was interrupted, and list confirmations, namings, removed marks and a dropped interpreter.

**Single sign-on and addresses**
- An account belongs to issuer and subject. The address in the id token opens or connects an account only with email_verified true: otherwise signin_error=sso_email_unverified. Somebody who is already known by issuer and subject still gets in. The claim never changes the address of an account.
- In Authentik the scope mapping for "email" decides email_verified, and newer versions send false until it is changed. deploy/authentik has to send true for addresses that the organisation manages itself.
- OIDC_LINK_BY_EMAIL=true: the address only finds the account. It is connected after the second step of that Echoes account (its app, or a code mailed to it), whatever the provider says about its own second step. Before that nothing changes, groups included. Audit user.linked_sso
  {matched_by: "email", second_step}. An account that has no second step yet cannot be connected (sso_email_taken).
- User.email_unverified: bool. True for accounts that only single sign-on ever opened, made before this rule, until their next sign-in with email_verified or with a mailed code. POST /grants and POST /departments/{id}/admin-proposals answer 409 email_unverified for them, by address and by user_id:
  people choose from a list that shows addresses, so an id is no safer.
- Failed sign-ins on the callback: a line of its own in the system log for the first 10, then 5 a minute for each address and reason, 60 and 30 a minute in all. The rest is counted and written once a minute as failures_counted {count} (component oidc).

**Guessing codes, reset links**
- 20 wrong codes for one account within a day hold it for 30 s, doubling with each further one to an hour, about 50 guesses a day. A browser that signed in to the account before is not held by this, only by its own counter (section 32).
  A new password ends the hold. The counters are in memory and begin again with a restart.
- A reset link that somebody asked for without being signed in replaces only links of that kind, never one that an administrator made. A new link of an administrator replaces all; a link that was used ends all.

**After a restore**
- deploy/restore.sh leaves the row restored in settings: {"at": RFC 3339, "backup_sha256": 64 hex}. The API takes it away when it starts, before it listens, and in the same transaction writes system.restored {at (UTC)|null, backup_sha256|null, malformed?: true} into the platform's chain and every department's,
  and raises an alert of the kind restored, not critical, for the administrators of each. The alert stays until it is acknowledged. Values that are not a time and a hash are left out and malformed is set. When this fails the API does not start.

**In the web app**
- Before the lock the dialog lists interpreter_dropped, the versions that were sent back and other_unlocked. When there is one of them, the lock takes a tick ("I have seen this"); the server does not ask for it. When one of them changes while the dialog is open, the tick is gone.
- The recorder writes paused_ms with every stored piece, so that it is right after a crash in a pause as well. It is left out only for recordings that an earlier version of the web app had stored.
- At each signature of a witness or an interpreter it says whether the device had been handed over: handed_over true, false, or not known (null or missing). signed_without_handover (section 32), versions that were sent back included, also stands in the notice before the lock and takes the tick, as does more than one signature for one role.
- Once locked, the page shows other_unlocked_at_lock, not other_unlocked. For null it says that it was not recorded.
- /audit/verify with valid true and checkpoints 0 is shown as "fits together, not signed yet".
- When the device is handed over, the tab remembers in sessionStorage (echoes.awaited: owner, statement id, version, role, nothing else) whom it was given to. When it comes back and that role has not signed this version, the officer is asked what happened: does not want to sign, signs later, has left, the text is wrong,
  something else. All but "signs later" lead to sending back with signer_refused, signer_unavailable, text_wrong or other and the person filled in. The officer confirms it there; nothing is sent by the question itself. Unanswered, it is asked again on the next visit, and signing out ends it.
- While sound is not being stored, the recorder leaves a sign of life in localStorage (echoes.alive.<id>: times and one flag, never content). After a crash the time from the last stored piece to the last sign of life goes into capture.missing as storing_behind, and ended_at is the time of that sign.
  Sound under way at a crash when everything stored normally (up to 3 s) is not reported. A tab that is killed before it could write a sign of life leaves nothing to tell.
- A recording that was cut short by a crash or a closed page is announced until its owner says that they have seen it, also after a reload and after signing in again. Signing out warns about it and about recordings that were not sent.
- Evidence tab: the last failed export with record_differs or lock_invalid stays there, read from item.jobs, until a pack made later is done.
- A part of the app that could not be loaded is tried again on the next visit, and by "Try again" without leaving the page, so a running recording goes on. The signing screen of a witness does the same.
- index.html holds a short text in English and Malay with a link to load the page again. The style sheet keeps it out of sight for 10 seconds, and it is gone as soon as the app has started. No script and no inline style. The link does not keep what follows # in the address: an invitation or a reset is then opened again from where the person received it (the e-mail, or the message of the administrator who made it). Who cannot find it asks that administrator for a new one.
- Labels of the built-in form fields are recognised by their text, in English or Malay, and shown in the language of the page. Every other label, the opening and the closing words stay as the form has them.

## 32. Whose hand, one signature each, chains nobody signed yet, browsers that are known (takes precedence over earlier sections)

**Signatures**
- POST /statements/{id}/sign takes signer_role witness or interpreter only while the device is handed over to that very role, otherwise 409 handover_needed. The officer signs only in their own session: during a handover signer_role officer, or any role but the one it was handed over to, is 403 handed_over. API keys get 403
  forbidden. The checks come in this order: input, status and version, speaker_unconfirmed, signer_not_needed, handover_needed, already_signed.
- Only those who have to sign can sign (the roles behind signatures_needed): the witness, the officer and, when this version was read back through one, the interpreter. POST /me/handover and POST /statements/{id}/sign refuse an interpreter otherwise with 409 signer_not_needed. Signatures from before this rule stay, and locks over
  them stay valid.
- One signature for each role and version, otherwise 409 already_signed, whatever the name and whoever's session. POST /me/handover answers the same when that role has signed the version. A wrong signature is corrected by sending the statement back; the new version is signed by everybody again.
- Signature.handed_over: true, false or null in signatures and sent_back[].signatures, in the statement, in export contexts and in the pack. It is false for an officer. null is a signature from before this was recorded. The audit entry statement.signed always has handed_over: true or false.
- Statement.signed_without_handover: [{version, signature_id, signer_role: "witness"|"interpreter", signer_name, handed_over: false|null}]: signatures of a witness or an interpreter that were not made on a device that was handed over, of the present version and of every version that was sent back, those first. false: made in the
  officer's own session. null: not known. [] when there are none. Only signatures from before this section can be in it. It does not stop the lock; the page says it before, as it does with interpreter_dropped.
- Export contexts have signed_without_handover in statement and statements[] too.

**The lock document**
- Its format is echoes-statement-v4. Besides what v3 has, it always has signed_without_handover (as above) and other_unlocked (as Statement.other_unlocked was at the lock), and every signature in it has handed_over: true, false or null. The first line of the signed message stays echoes-statement-v2.
- Locks with v3 and v2 stay valid and are checked as they were made.
- Statement.other_unlocked_at_lock: the other_unlocked of the lock document, or null: not locked, or locked before this section. It stays as it was when the other statements change. Statement.other_unlocked is always the present state.
- Audit statement.locked also has other_unlocked: [statement id] and signed_without_handover: [signature id].

**The pack**
- statements.json, for each statement, also has signatures: [Signature] (the present version) and signed_without_handover.
- The server, before it makes a pack, and both checkers hold every signature against the statement.signed entries: id, version, role, method, who recorded it, handed_over, none missing and none more, and the list signed_without_handover. A difference reads "The signatures of the statement ID are not the ones that the audit log names."
  What an earlier version did not write into the log is no difference. Packs without these fields are checked as before.
- Both checkers name every signature in the list, and every statement that was not locked when this one was. For older packs they take the signatures from the lock document. They print
  "SIGNED WITHOUT A HANDOVER: the signature of the witness (NAME) under version N of it was given in the officer's own session. Only the officer says who signed.",
  "Not known whether the witness (NAME) signed version N of it on a device that had been handed over. It was not written down." and
  "When it was locked, ANOTHER STATEMENT of the same item was not: ID (STATUS, version N)."

**Marks that move**
- A marked block that is removed has its entry in marks_removed and in the log also when its words stand in a new block, word for word and with the link: moved_to names that block. With confirmed true the confirmation goes along with the same words. moved_to is [] when the words are in no block.

**Chains**
- The server signs the chains and then checks them, one after the other, at the start and every hour; it signs every 15 minutes. Before it signs a chain it looks whether the newest checkpoint that the platform's chain names is there. If not, the chain is checked first and the alarm raised.
- A department's chain that has no checkpoint, and of which nothing says that it ever had one, is not signed yet: valid true, checkpoints 0. That is so after a restore, for a department made shortly before the backup.
- That there was a checkpoint is known from three places: its number in the chain's mark, the entry audit.sealed in the platform's chain with number, position and hash of every checkpoint of a department, and saved heads. When any of the first two knows of more checkpoints than there are, it is checkpoint_missing, also when signing
  has begun again from 1. Every position that audit.sealed names must still have the same hash, and so must every checkpoint (checkpoint_hash): one that was taken away and signed again under its number is checkpoint_missing for good.
- audit.sealed also has platform_checkpoints and platform_checkpoint_hash: how many the platform's own chain had by then, and the hash of the last one. problem no_checkpoint now concerns only the platform's own chain, when it is older than an hour.
- Limit: somebody with the rights of the database owner who also cuts the platform's chain back to before those entries, and its mark and checkpoints with it, is found only by heads that were saved outside. The same holds for the platform's newest checkpoint until the next signing of a department names it.

**Browsers that are known**
- Every sign-in sets the cookie echoes_device (HttpOnly, SameSite=Lax, Secure as for the session, Path=/api/v1/auth, 90 days; the server keeps only its hash, table known_devices). It gives no access and replaces no factor. Its token is new at every sign-in. Signing out leaves it.
- A browser that signed in to this very account within 90 days has a counter of its own for wrong passwords and codes: 8, then 60 s doubling to 15 minutes, as for an address. Wrong passwords of others at its address, the slower answers after 20 wrong passwords and the hold after 20 wrong codes do not touch it. The known browsers of an
  account together also have a share of their own of the sign-in requests a minute, for this account only: to every other account they are strangers. Everybody else is counted by address and account as before, so a stranger gains no tries.
- A counter allows about 110 tries a day; wrong codes from strangers are at most about 50 a day for one account, from all addresses together.
- A reset link made by an administrator (at once, not only when it is used), a new password, a reset of the second step and blocking the account forget all its browsers. Ending a single session does not.
- A new browser at an address where somebody keeps trying is still held, for at most 15 minutes at a time.
- Known limit: somebody who has copied the cookie echoes_device from the browser can use up its tries and so hold the owner in that browser, for 60 s and doubling to 15 minutes. It opens nothing. The owner's next sign-in there makes the copy worthless.

## 33. A pack says whether the audit logs passed their check (takes precedence over earlier sections)

- Before an evidence pack is made, and before its checkpoint is signed, the server checks the department's chain and the platform's chain whole, not by the stored result. It does so before it holds the item, so a long log holds up nobody else. A chain that fails raises the alarm chain_broken as always.
- The pack is made all the same: damaging a log must not be a way to stop the evidence of a department. (record_differs and lock_invalid still stop the pack of the item that they are about.)
- manifest.json, which is signed, has audit_check: {checked_at, department: {valid, problem, broken_at}, platform: {valid, problem, broken_at}}. problem is one of entry_changed, shortened, no_checkpoint, checkpoint_missing (section 18) or not_checked: the check could not be done, which is not a pass. While the database does not answer (503 unavailable) no pack and no paper is made; the job is tried again. So not_checked is about something in the database that stays. problem and broken_at are null when
  valid; broken_at may be null otherwise. Nothing else about the platform's chain goes out.
- The same object is Job.audit_check (left out, like record_check, for every other job and for packs made before that check existed: null would be a wrong form) and audit_check in the audit entry export.created of a pack.
- verify.py and VERIFY.html, when one of the two is not valid: the verdict is "Unchanged since it was signed, but NOT confirmed: the audit log that it comes from failed its check" and in Malay "Tidak berubah sejak ditandatangani, tetapi TIDAK disahkan: log audit asalnya gagal dalam semakan", never confirmed, whether or not a fingerprint
  was entered, exit code 1. Under it stands for each log that failed a line in English (WARNING: ...) and one in Malay (AMARAN: ...) with the time, what was found and where. "Changed or damaged" (1) and "Not signed by this Echoes" (3) go before this verdict; the lines stand under them as well.
- A pack without audit_check is at best "Genuine, but not fully checked" (4, section 34) and has the line "This pack does not say whether the audit logs passed their check when it was made. ...". An audit_check that does not have exactly this form (all of these members and no others, checked_at a time that exists, YYYY-MM-DDTHH:MM:SS with up to 9 decimals and Z) gives "What the pack says about the check of the audit logs cannot be read." and with it "Changed or damaged". A problem with an unknown name counts
  as a failed check. An audit_check that was changed or taken out breaks the signature of the manifest.
- A name that stands twice in one object, in any JSON that the checkers read (manifest.json, item.json, statements.json, warnings.json, audit.json and the JSON texts inside them), also when it is written with escapes, gives "... cannot be read (the name ... stands twice in one object)." and "Changed or damaged": another reader could take the other value.
- In the web app: when one of the two did not pass, a warning with the reason stands at the download of the pack and beside the pack in the list of files made earlier. The download stays. A problem without words of its own gets a neutral sentence. A finished pack (kind export, a .zip) without audit_check has the line that it does
  not say whether the logs passed; one that does not have this form exactly is told as unknown. Neither looks like a pass.
- The papers inside a pack say it too: the context of an evidence_pack has audit_check at its top level, made when the job is handed out. When the checks for the manifest find something else in the logs or in the records (record_check without seq), nothing is signed: the job goes back (item_changed) and is handed out again with what is now found, so the sheet for section 90A and the manifest never say two things.
- Limit: it is the word of the server that made the pack. A log that was damaged in a way that the check cannot see (section 32, Chains) is not in it, and it says nothing about what happens to the log afterwards.

## 34. Records held against the log, signatures, access, a new master key (added after the full audit; takes precedence over earlier sections)

### The records and the log: everything that a paper says is held against the audit log (takes precedence over earlier sections)

**Marks**
- Every audit entry of a change to an item has detail.records: {"form": "echoes-record-v1", "marks": {NAME: [before, after]}}. A mark is HMAC-SHA256, in hex, over the canonical JSON of ["echoes-record-v1", NAME, RECORD]. null: there was or is no such record. The key is derived from the item's key for this purpose only, opens nothing, and stands
  in the pack as record_key in item.json. Without a pack or the item's key nobody can guess content from a mark. Pages that show the detail of an entry leave records out.
- Names: item, speakers, warnings, certificate:ID, pass:N, statement:ID, call:ID (a model call), rendition:ID. The record is what the files of a pack show of it, the fields in the order in which record.rs, verify.py and VERIFY.html list them; a person is their id, a number with a fraction is a text with six decimals.
  - item: identity, title, file name, size, SHA-256, length, classification, who uploaded, certified and edited it and when, hold, retention_until, languages, pass, version, the document of the capture report. speakers: names, roles and every change of them. warnings: all with their acknowledgements.
  - pass: every segment of that pass with its place, speaker, language and every revision with text, author, time, reason, other readings and both model calls. certificate, call: every field in the pack.
  - signs:N: every segment of that pass with its flags, whether a person edited it, and words_sha256, the SHA-256 of the canonical JSON of its words with their times. These three are in revisions.json. This kind came later: detail.records.also lists such kinds in every entry that knows them. When item.created does not list one, a record of that kind without a mark is not checked
    ("flags and word times of the transcript"), and its first mark may name a before that the log does not have.
  - statement: state, template, language, versions, read-backs, signatures with their pictures, what was sent back, confirmations, namings, removed marks, lock.
- The item is held while its records change. The marks before are made when it is taken hold of, those after when the transaction commits, and they go into the last entry about the item. A change without an entry of its own writes item.changed.
- A change of what a mark covers needs a new form (FORM in all three places), or packs made before would be called wrong. **A migration that changes such rows of items with marks has to be written with this in mind.**

**The comparison**
- In both directions, for each name: before must be the after of the entry before it, the last after must be the mark of the record now, a record that the log names must be there, and one that is there must be in the log. With item.created without marks (made by an earlier version), a record without a mark in the log is not checked. From its
  next change on it is.
- Also: the SHA-256 and size of the original as item.created and item.stored have them, as the record of the item has them, and as the file has them. The certificates, locks and everything of sections 31 and 32 are compared as before, now by the server too.
- The sentences: "X is not what the audit log says it was after its last change.", "X is missing. The audit log names it.", "X is not in the audit log.", "X was changed between two entries of the audit log.", "The original file is not the one that the audit log names.", "The original file is not the one that the record of the item names.", "The item is not in the case that the audit log names."
- The server compares the case of the item with item.created too, because papers print its name.

**What follows from a contradiction (record_differs)**
- An evidence pack is made all the same, as in section 33. This replaces "record_differs and lock_invalid still stop the pack". manifest.json has record_check: {seq, problems: [sentence], not_checked: [kind of record]}. seq is the last entry of the department's log that was compared; later ones, such as a model call that came in meanwhile, do not count. The same object is
  Job.record_check, record_check in the audit entry export.created and record_check in the export context.
- Both checkers compare on their own. Their new verdict is "Unchanged since it was signed, but NOT confirmed: its records contradict the audit log", in Malay "Tidak berubah sejak ditandatangani, tetapi TIDAK disahkan: rekodnya bercanggah dengan log audit", exit code 1. Order: "Changed or damaged", "Not signed by this Echoes", the failed audit log (section 33), this one, then
  the others. "Changed or damaged" is now only for what the signature, the list of files or the extract of the log prove, and for what cannot be read. What the server named and the checker did not find is added with "When this pack was made, Echoes itself found: ". A pack without record_check has a line that says so.
- Not everything could be checked: when nothing worse was found and the right fingerprint was entered, the verdict is "Genuine, but not fully checked: unchanged and signed by this Echoes, but the audit log does not say enough about some of its records", in Malay "Tulen, tetapi tidak disemak sepenuhnya: tidak berubah dan ditandatangani oleh Echoes ini, tetapi log audit
  tidak menyatakan cukup tentang sebahagian rekodnya", exit code 4, amber on the page. Only a pack in which everything was held against the log is confirmed (0). Without a fingerprint it stays "signer not confirmed" (2). Under every verdict but 'Changed or damaged' and 'Not signed by this Echoes' the lines "NOT CHECKED: ..." and "TIDAK DISEMAK: ..." name the kinds.
- Not fully checked is: a kind in record_check.not_checked, or one that the checker found itself; no record_check ("all records of the item"); no audit_check ("the audit logs themselves"); a pack of the format echoes-evidence-v1.
- record_check.not_checked holds, beside the kinds without a mark: "times in the report of the recording device", "warnings of the last pass", "notes and times of the acknowledgements", "details of the read-backs". The checkers find the same kinds under the same names.
- web/src/lib/pack.ts judges a job by audit_check and record_check in this order: one of them has a wrong form (unreadable), a log failed (failed), problems is not empty (contradicted), not_checked is not empty or one of the two is missing (incomplete), else passed. Only the last looks like a pass.
- crates/api/tests/pack_checks.json is the one table of cases for all of them: verdict and exit code for the checkers, state for the web app. Who changes a rule changes it there first.
- The checkers and all texts in a pack send a recipient to ECHOES_PUBLIC_URL (with its port) and /verify/ of the installation for the fingerprint and for a checker that did not come with the pack (this replaces /api/v1/signing-key and the copy in the pack in earlier sections).
- Papers that stand alone (section90a_pdf, statement, transcript in any format, rendition) are not made: the job fails with record_differs and the sentences. For a rendition its own mark counts too.
- 409 record_differs also at certify, sign, lock and dispose. A witness gets a neutral sentence.
- Each time: system event record_differs (component evidence) and the critical alert record_differs for the administrators of the department, once for each item while it is open. It must stay until somebody acknowledges it.

**Lists with a limit**
- total beside items counts all, also those that are not listed: GET /break-glass (the newest 200), GET /access-restorations (500), GET /webhooks/{id}/deliveries (100). Item.jobs holds the newest 30, jobs_total counts all. A page that shows fewer than total says so.
- Reports: "Contradictions with the audit log" counts all. The list holds at most 5000 rows of each kind and problem and then begins its note with "NOT ALL ARE LISTED".
- A paper names the first 20 contradictions and says how many more there are.

**Disposals and reports**
- While an item is being disposed of nothing new can be asked for it: a request that comes at the same moment waits and gets 409 item_disposed. Work that was asked for before is cancelled.
- Item.disposal: {certificate, signature, files_removed, valid, problems}. valid is false when the signature is wrong, or certificate, item and item.disposed do not say the same (SHA-256, size, kind, classification, when the item was added, retention_until), or one of them is missing (certificate null). Then no disposal_certificate is made (record_differs). certificate.disposal has disposed_by_id.
- files_removed: false while a file of the item is on the disk or waits to be removed. The context of a disposal_certificate has it in disposal.files_removed. The paper must not say that the files were removed when it is false.
- In the context of a disposal_certificate item has only id, kind, classification, classification_label, sha256, size and created_at. They and disposal are taken from the signed certificate, all but files_removed, which the disk tells.
- The contexts of section90a_pdf, disposal_certificate and evidence_pack have audit_check as in section 33, made when the job is handed out. The paper has to say it when one of the two logs failed.
- The reports evidence_status and retention_and_disposal compare certificates, locks, evidence packs and disposals with the log in both directions, by person, time and hash, and list what differs under "CONTRADICTIONS WITH THE AUDIT LOG". The number is always in the summary. For a certificate the kind of the item counts too, for a pack who asked for it (export.requested), when it was finished, and its size (size in export.created, not in older entries).
- A time may differ from the log by less than a minute, because the entry is written after the row. What a list prints, and what decides whether something belongs to the period, is the time in the log, so a time that was moved a little moves nothing in or out. What the log does not name so has the time of its row and stands among the contradictions.
- evidence_status, retention_and_disposal, audit_activity and security_events have the section "Check of the audit logs", with the title "AN AUDIT LOG FAILED ITS CHECK" and NOT CONFIRMED in its note when one failed, and the figure "Audit logs that failed their check". The logs of the department and of the platform are checked whole while the report is made; a report of the first two about the whole system names for each department what the check of every
  hour found, and when.
- Every report says under "Compared with the audit log" what was compared, and that the rest is read from the database as it is.

**Every field, and what it is compared with**
- crates/api/tests/api/fields.txt lists every field that a paper for evidence prints or exports: the transcript in all formats, renditions, statements, the sheet for section 90A, the certificate of disposal, the pack with each file in it, and the nine reports. Each has its source, and what it is compared with, or why with nothing. A question mark stands before the few that only some records have and that the test does not make. It is part of this contract. The files that the worker writes are in it too: what the JSON files add, and each row of the two sheets. For PDF, DOCX, TXT and subtitles only what they are made from is held against the list. A field that is not on the list fails a test, and another test changes every source that is said to be compared, one by one,
  and expects that the papers with it are refused or say so.
- **Not compared, and in papers all the same:**
  - Names of people, departments, cases and the organisation. The ids behind them are compared where the pack has them. A name is the one that belongs to the id when the paper is made, so somebody with the database can print another name; the pack has the ids in item.json, revisions.json and statements.json.
  - What the settings of the server say: its version, the language and time zone of the paper, and who asked for it and when. A paper calls this what it was at the time of export, and a report says "now" (the service, the instructions and the rules of the departments in ai_register_and_use). Nothing that is set today is printed as if it had been so before.
  - The size of a pack in evidence_status where the entry in the log has none, as those of earlier versions. The column size_logged says for each pack whether it was compared.
  - In reports: numbers of statements by state, what must be kept until when, holds, use, cost, turnaround, quality, the register of AI and who has access. They are counted from the tables as they are.
  - In reports also the titles of items: a report compares the ids, times, people and hashes with the log, and does not make the marks of every item in it. The papers about one item do.
  - A statement in the context of an export has none of the fields that are about the reader or the moment: my_role, worked_on_by_me, lockers, drafting, model_calls. The calls are in evidence and in model-calls.json. rendition.error is null, because only what is finished is exported.

**Who owns the database but not the signing key**

| Table | What he can do | Found by |
|---|---|---|
| items | alter or delete, reset the state, move to another case | mark item, original and case against the log; reports; of one that was disposed of, the certificate; a deleted item shows in the reports only |
| blobs | point to another file, change hash or size | original against item and log; the files are sealed for their place and the item's key |
| certifications | alter, add, delete, take the reopening away | marks certificate:ID, reports |
| segments, segment_revisions | alter, add, delete a line or a revision | marks pass:N and signs:N; texts are sealed for their row |
| speakers, speaker_changes | alter, add, delete | mark speakers |
| statements, statement_versions, signatures, readbacks, statement_speaker_namings | alter, add, delete | mark statement:ID, sections 31 and 32, signature of the lock, reports |
| renditions, rendition_segments, rendition_line_revisions | alter, add, delete | mark rendition:ID when it is exported. **On the screen they are not checked** |
| item_warnings, capture_reports | alter, delete | mark warnings, section 31. capture_reports only decides whether a later upload is warned about, and **is not checked** |
| model_calls, model_call_outcomes | alter, add, delete | marks call:ID. The cost is **not** in the mark: reports of use and cost are drawn from the tables alone |
| disposals | alter, add, delete | signature, item.disposed, reports |
| jobs | alter, add, delete finished packs | reports, against export.created and export.requested |
| blob_purges | delete, so that a file seems gone | the disk is looked at as well |
| templates | alter the text of a form | the text is copied into the statement, and is in its mark from then on. **A template that was altered before is not found** |
| users, departments, settings, workspaces | give a person or a department another name, alter rules | **Not checked.** The marks and the log hold ids: a name in a paper is the one that the id has at that moment |
| item_acl, comments of the system log | alter | **Not checked**, not in a paper as a statement of fact |
| audit_log, audit_checkpoints | alter, delete | section 32, Chains, with the limit named there |
- **What nothing notices**, or only the reports. crates/api/tests/api/integrity.txt has a row for each: who asked says what, for one record of each kind that was changed, taken out or added past Echoes. A test does it, writes what really came out to integrity.result.txt beside it, and fails when the two differ.
  - A translation or summary that is missing is gone without a word. One that was changed or added is found when it is exported, not on the screen and not in a pack, which holds none.
  - A template, and the name or the row of a person: see the table. The ids in the marks stay, a name can be wrong or missing.
  - A file or a row of a file that was added and belongs to nothing: it is shown nowhere.
  - A file that was changed or removed on the disk is no contradiction with the log. It cannot be opened any more, so playing, downloading and the pack fail.
  - A disposal that was written for an item that still exists: only the reports name it.
  - An entry that somebody appends to the log with the right hashes, after the last checkpoint: nothing notices it before the next one, and from then on it counts as genuine. Checkpoints and the heads kept outside (section 35) limit the time, no more.
  - The reports compare what they print: certificates, locks, packs, disposals and originals. Marks are compared by the pack and by every paper about one item.
- What nobody can find in a pack: a whole item that was deleted together with everything about it, unless a report over the time is made; and what was altered before the first entry with marks.

### Files of a pack, signatures, stale renditions, empty results, waiting for the provider

**Files that a pack must hold**
- The API knows them: transcript.pdf, transcript.docx, transcript.json, section-90a-particulars.pdf, and statement-1.pdf to statement-N.pdf for the statements of the item. A result that lacks one gets 400 invalid_result with its name. The signed manifest has required_files: these, the original and the files of the API itself.
  Both checkers say "Missing: NAME" for each that is not there or not in files, and with it "Changed or damaged". A pack without the list is checked as before.

**The picture of a signature**
- The server decodes it. 400 signature_unreadable: no PNG, damaged, animated, more than 1 MB or too many points. 400 signature_not_visible: on white paper there would be nothing to see but a dot. It is asked again, and nothing is stored.
- A picture from before that cannot be opened never stops a paper: it is printed as "signature picture cannot be shown" with its SHA-256.

**Renditions that are out of date**
- A summary, extraction or translated file is stale once the text has changed. A translation is stale while one of its lines was made from another revision than the present one, or a line is missing; it is current again when a person has gone over those lines.
- POST /items/{id}/exports with rendition_id and GET /renditions/{id}/file: 409 rendition_stale, unless allow_stale is true; 409 earlier_transcript for one of an earlier pass in any case (section 38). It is looked at again when the job is handed out: the job then fails with rendition_stale. With allow_stale the context has rendition.stale true and the paper must say it, the name of a downloaded file begins with OUT-OF-DATE, and the audit
  entry has out_of_date true.

**Empty results**
- A result without a point, entity, gap, block or line is no success. The attempt ends with model_empty, or with invalid_citations when everything was dropped because it named no place in the source; both are tried again. When the models found nothing that belongs into the answer the worker sends empty_reason: "nothing_relevant", and it is done.
- What was dropped is counted: Job.discarded, discarded of a summary or extraction, and discarded in the audit entry. The worker may send rejected: how many it dropped itself, and invented: how many places were named that do not exist (shown as invented in the same places).
- A field of a model's answer that its instructions did not ask for is dropped by the broker, before the worker sees it. gaps, for example, count only in an extraction.
- GET /renditions/{id} of a translation has numbers_differ: [segment_id], the lines whose numbers are not those of the source, as the worker reported them. A line that a person has corrected since is left out. Without the field the worker said nothing about it (older ones), which is not the same as an empty list. A translated file has not_written: [segment_id] when there are corrections of people that could not be put into the file.
- Always serious, too: struck_out, corrections_not_written, corrections_outdated, words_stretched, text_not_read, cues_damaged, drawings_not_read, file_repaired, numbers_differ, page_styles_not_read.
- The instructions for ocr (version 2) have words that are struck out in a picture written between ~~ and ~~.
- Of a line of a translation that came twice with different texts nothing is kept, so that the worker asks again. Tamil goes to the general model however the language is written (ta, ta-IN, tam).

**Waiting for the provider**
- When the provider refuses a call for now and says for how long (the header Retry-After as a number or a date, or retryDelay in the answer), the job waits that long, at most a day, and the attempt does not count. Job.waits_until: when it goes on, or null. A job that waits is not one that is stuck.
  When several calls of one job are refused, the longest time counts, and it is still no attempt.

**Templates**
- No built-in closing says that a statement was read back: how and when is printed from the read-back. Templates of departments that still had the old text word for word, and statements in draft or in_review, get the new one with the update. What was read back or signed stays as it was; a statement that is sent back, and a supplementary one, gets the new text.
  There is no built-in template in Tamil.

### Who sees which accounts, and access for somebody whose account is not shown (takes precedence over sections 6, 16 and 19)

**The database keeps the tables about access apart, too** (replaces "every table holding department data" of section 3 by a list)
- Row-level security is on and forced for every table with rows of departments, now also for grants, oidc_group_rules, break_glass, access_suspensions, admin_proposals and the new access_offers. A row of them can be seen in three ways: its department is named in the transaction (app.departments), as in all other tables; it is about the person whose access is being read
  (app.person, reading only, db::as_person); or the transaction works for the installation (app.access = whole: db::whole_access, reading only, and Tx::manage_access for changes by platform roles). Everywhere else a forgotten WHERE finds nothing.
- Tables without it, and why. A test starts from all tables and fails for a new one that has no policy and is not named here:

| Table | Why |
|---|---|
| users | an account belongs to the installation and can reach several departments. GET /users and all other answers choose by what follows below |
| sessions, user_links, auth_tickets, known_devices, service_keys, oidc_flows, oidc_logouts, idempotency_keys | found by the hash of a secret or by the person, before it is known which departments they reach. Of departments they hold ids at most |
| departments | which departments there are, their rules and their wrapped keys. The keys open only with the master key |
| settings, mail_changes, worker_heartbeats | about the installation |
| mail_outbox | messages to people, sealed |
| blob_purges, backup_holds | ids of files that are to be removed, and when a backup runs |

**Accounts**
- **E-mail addresses of other people are only for those who manage access there**: a platform admin (all), an admin of the department (its people), an admin of the workspace (those with access to that workspace). Everybody sees their own. For all others email is null in GET /users (also for platform viewers and operators, and for people of the department whom a workspace admin does not
  manage), GET /grants and AdminProposal.user, and open offers are left out of GET /grants. The report access_review has the column E-mail only when somebody runs it who manages access there. Names stay everywhere. GET /access-restorations and POST /grants are for those who manage access anyway. No other answer holds an address of another person; matrix.rs looks for one in every
  answer of access.txt.
- Grant.user.email_unverified: as in User; null where email is null or belongs to an offer that waits, because whether that address has an account is not told.
- Grant.user.service: true for the account of another system. Its email is no address, and it cannot answer for anything.
- GET /users: platform roles see all accounts. A department or workspace admin sees only people who share a department with them, and themselves. Service accounts likewise: GET /service-accounts shows a department admin those that reach one of their departments, and those that reach nothing yet.
- Access for somebody who is not in that list goes by the complete e-mail address: POST /grants {email, scope, scope_id, role}. Whether an account has the address is not told: the answer is always 200 with pending: true, user.id null, user.email as typed, and expires_at. It is an offer: an active account with this address, shown to be its owner's, takes it at its next
  sign-in, and then it is an ordinary grant. After 14 days it lapses. A newer offer for the same place replaces the older one.
- For people in the list, and for platform roles, POST /grants answers as before.
- GET /grants of a department or workspace also has the open offers (pending: true). DELETE /grants/{id} with their id withdraws them.
- **An offer waits when somebody else has seen the invitation of the account** (invite_seen_by): that person could have opened it. At the sign-in nothing is given; the offer then has waits: "invitation_seen" and user.invite_seen_by, in the list of those who manage access there (before that both are null: whether there is such an account is not told). POST /grants/{id}/confirm by anybody who may give this
  access, also another person than the one who offered it, makes it access at once and returns the Grant; for an offer that does not wait 409 offer_not_waiting. It also ends when invite_seen_by goes (see First invitations above): then the next sign-in takes it. It lapses like every other offer. The log of the department has grant.offer_waits (once, with user_id, seen_by, offered_by), grant.offer_confirmed
  and grant.added.
- At most 20 such offers a minute for each person (429). Audited in the log of the department: grant.offered, grant.offer_withdrawn, grant.offer_lapsed, and grant.added with offer_id.

**Who gets which answer**
- Settled while writing the table: GET /access-restorations and its approval are for administrators of the department and of the platform, not for platform viewers and operators. A platform admin may change the name and the settings of a department, see below. GET /audit/verify, GET /statements/{id}/versions and POST /verify-file are not for API keys, a report access_review neither. GET /grants?scope=workspace needs operator there. Making any export needs operator, taking a finished one viewer (a pack: operator).
- An alert of the kind record_differs closes only after it was acknowledged, like chain_broken.
- PATCH /departments/{id} by a platform admin enters department.changed in the log of the platform as well as in that of the department, both with {renamed, settings: {name of the setting: {from, to}}}. None of these settings is a secret. A department admin's own change stays in the log of the department.
- Such a change also raises the alert settings_changed (warning) for the administrators of the department, in the same transaction, one for each change. Its message names the settings, not their values. It closes only after one of them acknowledged it. It is left out when the platform admin is an
  administrator of that department too. A request that changes nothing enters and raises nothing.
- crates/api/tests/api/real_worker.rs does a job of every kind with the worker of this repository. It runs where ECHOES_TEST_WORKER names a Python with the packages of workers/ and tools/google-stub, and passes over otherwise.
- crates/api/tests/api/access.txt is the table: every method and path, for a person without access, the three roles of platform, department and workspace, an API key with and without the scope, about an object of the own workspace, of another one and of another department, and with ids that do not belong together. A route that is not in it fails a test. It is part of this
  contract: a change of a route changes the table first.

### A new master key

- "echoes-api rotate-master-key OLD_KEY_FILE NEW_KEY_FILE" gives the installation a new master key. **Echoes has to be stopped**: a running server holds a lock in the database, and the command refuses while there is one. A server that lost its connection meanwhile stops by itself when it notices that its key no longer fits.
- Only what the master key itself seals is written again: the keys of the departments and what belongs to the installation (authenticator apps, mail, settings, reports of the platform, the signing key). Files, items and everything else below a department keep their keys. Sign-ins that were under way have to be started again.
- It is one transaction. Before it commits, every value and the key of every item is opened with the new key; if one does not open, nothing is changed. After a crash at any moment exactly one of the two keys fits. The same command, run again, says which one and finishes the work or has nothing to do. A server that is started with the wrong one says when the key was changed and the
  id of the one that fits. The id of a key tells nothing about the key.
- The signing key of the logs and its fingerprint stay as they are. The log of the platform gets master_key.changed with who ran the command, both ids and how much was opened; settings.master_key has {id, changed_at}.
- **Backups from before still need the old key.** Keep it as long as they are kept.

### Rules about sign-in, sessions and outgoing requests, and the tests that hold them

| Rule | Test (crates/api/tests/api, or src for unit tests) |
|---|---|
| A code works once, 10 minutes, five tries, only with its own ticket | sign_in: emailed_codes_expire_work_once_and_end_after_five_wrong_tries |
| Several requests with the same code at once open one session | once: a_code_opens_one_session_however_many_ask_at_once |
| The step of an authenticator app is not taken twice | sign_in: reset_links_are_mailed_only_to_people_with_an_authenticator_app |
| An invitation works once, until it expires, not as another kind of link, and not after a newer one, also at once | once: an_invitation_works_once_and_not_too_late |
| A reset link works once, for an hour, not as another kind of link; it signs nobody in and ends all sessions. Which newer link replaces it is in section 31: one that somebody asked for without being signed in replaces only its own kind, a new one of an administrator replaces all, and one that was used ends all | once: a_reset_link_works_once_and_not_too_late; sign_in: reset_links_are_mailed_only_to_people_with_an_authenticator_app |
| A confirmation (step-up) is for one person, one session, one act; not late, not twice, not at once; a sign-in is none | once: a_confirmation_belongs_to_one_person_one_session_and_one_act |
| Sessions end when idle, revoked, signed out, after a new password on all other devices, when the account is closed, when the provider says so | sign_in: sessions_end_when_idle_and_when_revoked; once: sessions_end_on_every_device; sso_end: the_provider_ends_its_sessions_and_no_others, what_the_session_had_open_ends_with_it |
| Access that was taken away is gone with the next request | matrix: everybody_gets_what_the_contract_says_on_every_route |
| Unknown accounts get the same answers | sign_in: unknown_accounts_get_the_same_answers; separation: a_department_is_not_told_who_has_an_account |
| Holds and slowing down, and that nobody can shut somebody else out | sign_in: guessing_codes_gets_slower_and_shuts_nobody_out, a_browser_that_signed_in_before_is_not_held_by_others_at_its_address; guards: a_stranger_cannot_shut_anybody_out |
| Every request of a session that changes something needs X-Echoes: 1. Origin is only compared when it is sent: another one, or null, is refused; none is accepted, because the header alone already keeps other websites out. The one exception is POST /auth/oidc/backchannel-logout (section 26): it comes from the provider, needs neither, and only its signed token counts | matrix: every_change_needs_our_header_and_our_origin; sso_end: the_provider_ends_its_sessions_and_no_others |
| no-store on every answer of /api/v1, except GET /openapi.json, which says no-cache: it is the same for everybody and says nothing about the installation | matrix: everybody_gets_what_the_contract_says_on_every_route, every_change_needs_our_header_and_our_origin |
| An import reaches only hosts on the list, also after a redirect; no private address; the name is looked up once | once: an_import_does_not_follow_a_site_to_where_it_may_not_go; netguard: the_name_is_looked_up_once, private_ranges_are_blocked |
| Webhooks and mail servers: no address of this machine | outgoing: webhook_hosts_are_full_names_with_a_port, a_mail_server_is_no_way_into_this_machine; netguard: listed_hosts_and_mail_servers_stay_out_of_this_machine |
| A ciphertext opens only in its row, its column and its department | once: ciphertext_does_not_open_in_another_place; evidence: ciphertext_opens_only_where_it_was_written |
| The address of a visitor comes from the trusted proxy only; limits count it, IPv6 by /64 | guards: a_visitor_cannot_raise_the_notice_about_a_proxy, a_network_with_many_addresses_is_one_visitor |
| No secret and no content in the program's log, nor unsealed in any table. Why a job failed is kept in jobs, items and renditions only as a code and a sentence of crates/api/assets/failures.txt, whatever the worker says: another sentence becomes the first one with that code, another code internal_error, and the system event then has unlisted: true. Numbers in a sentence have at most six digits. What the API itself says about a failure is not from the worker and is kept as it is | once: no_log_holds_a_secret_or_what_was_said; sign_in: codes_and_links_are_in_no_log_and_no_audit_entry; jobs/failures.rs: only_what_is_on_the_list_is_kept; workers/tests/test_failures.py |
| Every table with rows of departments has a policy, and echoes_app cannot see or change those of another. The API does not start when a table with a department_id has no row-level security that is enabled and forced, or when a table that has it has no policy for its role. That a policy is the right one only the test shows | separation: every_table_with_data_of_departments_is_closed_to_the_others, echoes_does_not_start_with_a_table_that_lacks_a_policy |

## 35. Backups, restores, readiness, alerts, saved heads and the public checkers (added after the full audit; takes precedence over earlier sections)

### N. Operation that does not deceive: backups, readiness, clocks, checks that did not happen (takes precedence over earlier sections)

**A backup holds every file that its database names**
- Table backup_holds (id, created_at, until; at most 24 hours; the API may only read it). deploy/backup.sh writes a row for 12 hours before the dump and removes it at the end, whatever the end is. A hold counts while until > now() and created_at is not more than 5 minutes ahead.
- While a hold counts, no file in the storage folder is removed: not at a disposal, not when an upload, its parts, an export or a report is given up, not by the tidying every 10 minutes or every day. The ids stay in blob_purges and the files go at the next tidying after it. The wrapped key of the blob is destroyed at once
  as before, in the transaction of the disposal, so the file cannot be read by anybody meanwhile. The disposal certificate says nothing else than before: it speaks of the key.
- The API looks for a hold only after the transaction that let go of the file has ended. So a file is removed only when every dump that begins later no longer names it.
- The backup is then compared with itself: every row in blobs without deleted_at needs ./blobs/<first 2>/<32 hex> in the archive, with size + 28 bytes for each started MiB, at least one. Otherwise it ends with an error, leaves no folder, names up to 20 ids and writes ok false.
- last_backup.json: {at, ok, bytes, copied: true|false|"pending"|null}. copied is null, or missing in older files, when no other place is set up. false raises backup_old with a message of its own, and makes backup.ok false on the health page.
  "pending" is written together with ok true, before the copy begins, and does the same once at is more than 6 hours ago. So a copy that was cut off is never healthy for long, whatever cut it off. deploy/backup.sh by hand, and a backup that failed, write false
  where false or "pending" was before. A daily run without ECHOES_BACKUP_COPY makes the backup, writes copied false and fails: "no copies" has to be said, with ECHOES_BACKUP_COPY=none.
  One more field, old_ok (true when missing): false when the older backups are not in order. It raises backup_old with a message of its own, and only a daily run that found all in order takes it back.
- Every end of the daily run without a good backup and a good copy is told to Echoes: also when the settings, the passphrase or the folder are missing, and on a signal. Only when the backup before it still runs nothing is told. It tries three times, in the container of the API and, when that
  does not run, in one of its own. When a failure, also one of the copy or of the older backups, cannot be written because the disk is full, last_backup.json is removed ("No backup has been recorded."). When nothing helps, the run says so and fails, and the age of the last good backup is what counts: Echoes raises backup_old 26 hours after
  it began, without hearing from anybody. That is also what notices a timer that is off and a power failure during the backup.
- deploy/test/faults.py lets every single call of a command in backup-daily.sh, offline-bundle.sh and init.sh (and with "restore" in restore.sh, with real databases) fail once, fail after its work, and be the moment at which everything is ended with SIGKILL. That imitates a power failure and is none. A call is known by command, arguments and count, and one that was
  not reached is a fault. After each, also when the script fails: nothing foreign is gone, no good backup is gone unless the new one and its copy are whole, success only with all parts, and nothing untrue is said. Whoever changes the scripts runs it.
- The scripts never say that something is so when only a command that failed could have told it: then they say that nobody confirmed it (that Echoes is stopped, that it runs, that Echoes was told).
- A question to the database that gets no answer ends backup.sh and restore.sh with an error. It never means that something is not there.
- SHA256SUMS of a backup: "# Echoes backup, with single sign-on" (or "without"), one line of sha256sum for each file in the order database.gpg, files.gpg, sso-database.gpg, sso-secret.gpg, and "# complete". sha256sum -c reads over the two lines with #. A backup is whole when this text, made anew from the files, is the same byte for byte (cmp).
  Version 0.1.0 wrote the sums only; such a backup is whole with both files of single sign-on or with neither, and restore.sh says that nothing was noted.
- deploy/backup-daily.sh (settings: /etc/echoes/backup.env) makes a backup, copies it with ECHOES_BACKUP_COPY ("$1" is the folder), and only after both looks at the old ones. Everything in the folder whose name begins with echoes- has to be a whole backup (read in full in this run, nothing else in it, no link, not later than the new one), or
  the rest of one that was cut off (.unfinished, .removing) with nothing but files of a backup in it and no date after now. The time in each name has to be one that there is (written back by date, it has to be the same); of these, an .unfinished one from the last 24 hours is left alone. If anything is something else, or could not be read, nothing at all is removed, old_ok becomes false and the run fails. Otherwise the rests go, and the oldest backups beyond ECHOES_BACKUP_KEEP (14).
- ECHOES_BACKUP_COPY without a command in it (blank, comments) counts as missing. ECHOES_BACKUP_CHECK, if set, has to print a line of sha256sum for every file of the new backup, SHA256SUMS included, as the other place has it; otherwise copied is false. Without it copied true only means that the copy command succeeded, and the log says so.
- Folders are listed with find, whose failure stops every removal, before the first one. backup.env and the passphrase are refused with Windows line ends, a folder that does not begin with / or ends with a blank, and every ECHOES_BACKUP_ name that there is not. ECHOES_BARE has to be 1 with /etc/echoes/echoes.env there, or must not be there at all, in backup.env and for the command. What is wrong with it is told to the Echoes that is on this machine.
- deploy/settings.sh is the only thing in deploy/ that reads .env and echoes.env. Every line has to be plain, also one that no script needs: empty, a comment, or NAME=value from the start of the line without a blank beside the =. A value has no quotes, or one pair around all of it that is closed on the same line with
  nothing behind it. A backslash at the end of a line (also of a comment) or before the last quote, and a Windows line end, are refused. Anything else stops the script with the number of the line: after such a line Compose and systemd may not see a setting that seems to be there. A setting that is read must also stand there once only, in quotes if
  there are blanks or # in it, not empty, without a dollar sign, a backslash, a backtick or a quote in it and without ~ in front. This is stricter than Compose and systemd. Only a setting that nobody mentions has its usual value; one that is set to nothing is a mistake, in .env, in echoes.env, in backup.env, and when a folder or the port is set for the command. In backup.env an
  empty ECHOES_BACKUP_COPY or ECHOES_BACKUP_CHECK (also beside COPY=none) still lets the backup be made, and then the run fails with copied false.
- init.sh takes ECHOES_SECRETS_DIR, ECHOES_HEADS_FOLDER and ECHOES_HTTPS_PORT from the command, then from .env, and writes what was set for the command (port, folder of the heads, with ./ in front of a relative one) into a .env that it makes. In .env itself a relative ECHOES_HEADS_FOLDER has to begin with ./ or ../, or Compose takes it for a volume.
  Ports are 1 to 65535. Nothing that exists is replaced: a secret or .env that is empty, or a secret with blanks, stops it before anything is made.
- Without Docker the service reads echoes.env and nothing else. So backup, restore and an update want ECHOES_DATA_DIR there, and a restore ECHOES_HEADS_DIR as well, each beginning with /; nothing is guessed, and another value for the command is refused. The unit runs in /var/lib/echoes.
- What the scripts are given, and what they do with it. "Stops" always means: before anything is changed, with a sentence that says what to do.

  | What | Not there | Empty | Wrong | Relative |
  |---|---|---|---|---|
  | ECHOES_BARE (command, backup.env) | Docker | stops | stops: only 1, and only with echoes.env | |
  | ECHOES_BACKUP_SETTINGS (command) | /etc/echoes/backup.env | stops | stops | counts from where the command is given |
  | Other ECHOES_BACKUP_ names (command) | | no effect on the daily run | no effect; backup.sh stops at a wrong ECHOES_BACKUP_COPIED | |
  | ECHOES_BACKUP_DIR, _PASSPHRASE_FILE (backup.env) | stops | stops | stops | stops |
  | ECHOES_BACKUP_KEEP | 14 | stops | stops: 1 to 9999 | |
  | ECHOES_BACKUP_COPY | backup is made, copied false, fails | the same | the same, when the command fails | counts from the folder of Echoes |
  | ECHOES_BACKUP_CHECK | says that nobody checked | backup is made, copied false, fails | the same, when a file is not shown as it is here, or beside COPY=none | counts from the folder of Echoes |
  | Another ECHOES_BACKUP_ name (backup.env) | | stops | stops | |
  | ECHOES_SECRETS_DIR (command, .env) | secrets | stops | init.sh stops at a file, and at a folder with other things only; backup and restore stop when what they need is not in it | counts from the folder of Echoes |
  | ECHOES_HEADS_FOLDER (command, .env) | ./audit-heads | stops | stops: a colon, ~, a file, a folder with other things only | command: ./ is put in front; .env: stops without ./ |
  | ECHOES_HTTPS_PORT (command, .env) | 8443 | stops | stops: 1 to 65535 | |
  | ECHOES_PUBLIC_URL (.env, echoes.env) | a note that the address is another | stops | the same note; it is never changed | |
  | DB_HOST (init.sh) | postgres:5432 | stops | stops at signs that no address has | |
  | ECHOES_DATA_DIR (echoes.env) | stops | stops | another one for the command: stops | stops |
  | ECHOES_HEADS_DIR (echoes.env, restore) | stops | stops | another one for the command: stops | stops |
  | ECHOES_BIND (echoes.env) | as the service does: 0.0.0.0:8400 | stops | the installer and the restore say that Echoes does not get ready | |
  | ECHOES_INCOMPLETE (restore) | a backup that lacks files is refused | the same | the same: only 1 counts | |
  | CDPATH, TAR_OPTIONS, PG... (command) | | | no effect: taken away at the start | |
  | COMPOSE_FILE, COMPOSE_PROJECT_NAME (command) | compose.yaml | as Compose does | as Compose does; they choose which installation is meant | |

  | Name | Impossible | In the future | Of somebody else |
  |---|---|---|---|
  | echoes-<time>, .unfinished, .removing in the backup folder | nothing old is removed, alert | the same | the same, also something else in it, a link, a file |
  | Other names there | not looked at | not looked at | not looked at; .lock is only locked, never changed |
  | The folder of a new backup | | | there already: stops |
  | The folder given to restore.sh | has to be a whole backup; its name does not count | | the same |
  | .restore-state, databases echoes_restore_... | damaged: stops | | dropped only with the mark of this restore, or quite empty |
  | echoes (database) | | | another owner, one object more or less, or data: stops; kept under another name otherwise |
  | authentik (database) | | | another owner, not of Authentik, or people in it: stops; kept under another name otherwise |
  | Secrets, .env, the bundle | empty or with blanks: stops | | there already: never replaced |
  | before-restore in the heads folder | not a folder: stops | | heads of another key are moved there, never changed |
- What is removed goes by drop in backup-lib.sh only: the five names of files, then the empty folder. It cannot remove anything else, whatever was decided. Units and a cron line are in deploy/backup. Nothing is installed by itself.
- With the profile sso a backup also has sso-database.gpg (database authentik) and sso-secret.gpg (authentik_secret_key, from which Authentik makes the subject by which Echoes knows a person). Both are in SHA256SUMS. Without tables in that database they are left out. On bare metal there is no Authentik, and a restore there leaves
  them out and says so.
- Limit: pictures that somebody uploaded into Authentik are not kept. .env, master key, certificates, passphrase and audit-heads are not in a backup.

**Restore**
- Nothing is stopped or changed before all checks have passed: that the backup is whole as above, passphrase, archive, the comparison above, roles, and that the databases may be replaced. ECHOES_INCOMPLETE=1 lets an archive without some files through; every other check stays. Before it stops anything it says what the backup holds, single sign-on included.
- The database echoes is replaced only when it belongs to echoes_owner and is empty, or is one that nobody used: without setup, without users, without any row outside the tables that Echoes fills by itself, and with exactly the objects that the migrations make. deploy/postgres/objects.sql lists all objects of a database whatever their kind, from every
  catalogue that has numbers for its rows, with columns and owners; deploy/postgres/objects.txt is that list after all migrations, the same on PostgreSQL 16, 17 and 18. One more or one less, and the restore refuses and names it. Empty means that the list is empty. A new migration needs a new list: the test ops::the_list_of_objects... fails until
  it is written again, and says how. Not compared: what is inside functions, views and rules, comments, and rights. This is checked again after Echoes was stopped.
- With single sign-on in the backup, the database authentik is replaced only when it belongs to the role authentik and is empty, or has the table authentik_core_user with nobody in it but akadmin, AnonymousUser and accounts of the type internal_service_account (outposts). This is checked again after Authentik was stopped. What else was
  changed in such an unused Authentik is not compared; it stays in authentik_before_....
- No database that was there before is removed, not even the unused one of a new installation: they become echoes_before_<YYYYMMDD>t<HHMMSS>_<8 of token> and authentik_before_<the same>, and the last lines of the restore name them.
- Names while it loads: echoes_restore_<token>, echoes_restore_sso_<token>, with 128 random bits each time. .restore-state in the folder of Echoes remembers token and sum. Each of these databases bears the comment "echoes-restore <token> <sum of SHA256SUMS>". One is dropped only when name and comment fit, or when it
  has no comment and is completely empty. The key of an Authentik that was there becomes authentik_secret_key.before-<token>.
- last_backup.json does not come along: the new installation has made no backup yet, and says so. What was left out (files that were missing, accounts of single sign-on) is said again in the last lines.
- All names change in one transaction. The comment moves along: on the database echoes it means "in place, not checked yet". The same command then loads nothing. It starts Echoes, checks the audit logs, starts single sign-on and removes the comment.

**Ready**
- GET /readyz is 200 only when the database answers, a file of 4 KiB can be written, synced and removed in the storage folder within 3 seconds, and at least 512 MiB are free there. After it was too little it takes 1 GiB to be ready again. One trial answers for 10 seconds; while one hangs no other is started.
- The limit is lower than the one for new uploads (2 GiB or 5 percent), so that what is stored can still be read when nothing more can be taken in. /healthz is unchanged and only says that the process lives. The health check of the container asks /readyz: it then counts as unhealthy. What runs goes on running, but
  docker compose up waits for it, so free the disk first.
- Alert storage_unwritable (critical), and storage.ok false on the health page, when that trial fails.

**Checks of the audit logs**
- Health page, metrics, dashboard and alert use one list: the platform's log and that of every department, whether or not it was ever checked. chain.ok is false when one failed, or when one was not checked for over 2 hours (never checked: since it was made). chain.last_verified_at is the oldest check, and null as long as one was never checked.
- Metrics: echoes_audit_chain_overdue{chain} is 1 or 0 for every log. echoes_audit_chain_valid is there only for logs that were checked.
- The platform dashboard counts a good result that is older than 2 hours as unchecked.

**Clocks that were wrong**
- A time more than 5 minutes ahead says nothing about how long ago something was. A last backup, a sign of life of a worker, a check of a log or saved heads with such a time count as not there. Alert clock_wrong (critical) names what bears it; saved heads are those in the folder and those that were mailed. A mail of heads dated ahead is deleted when the next one is queued. Heartbeats from the future are removed with the hourly tidying.
- Limit: a clock that is wrong and that nothing contradicts cannot be noticed. Synchronise it.

**Alerts**
- GET /alerts takes limit (200 at most, and without it) and cursor, and has next. What the person may not see is left out before the page is cut. Order: open critical ones, open warnings, those that are over; in each the newest first. open and unacknowledged count all open alerts that the person may see, on every page.
- Failed sign-ins: every quarter of an hour that ended since the last successful look counts, kept in the setting alerts:looked. After a standstill nothing is skipped. If that time is ahead, the last 24 hours are looked at.

**Webhooks**
- Removing a webhook ends its waiting deliveries in the same transaction: failed, "The webhook was removed.". webhook.removed has cancelled_deliveries. One that was queued in the same moment is ended by the tidying. They are deleted after 90 days like all others.

**Saved heads**
- No file and no mail is made while no log has an entry. The first daily one follows within an hour after the setup. Where an earlier version saved an empty one that day, the real one goes beside it.
- echoes-api export-heads always makes a new one: heads-<day>-<HHMMSSmmm>.json, and a mail with that name. No file is ever replaced. Before the setup it ends with an error.
- Compared are the oldest file, the newest up to today, and the newest of all. Files of this installation that name no log are passed over, and verify-audit --against refuses one.

**Checkers from the installation itself**
- GET /verify/ (and /verify, which leads there), /verify/VERIFY.html and /verify/verify.py answer anybody, without signing in. The page has the SHA-256 of both files and the fingerprint of the signing key, in English and Malay, and nothing about this installation. The files are byte for byte those in the packs of this version.
- Each has a Content-Security-Policy of its own: only its own styles and scripts, named by their SHA-256, no connections, no forms, no frames. VERIFY.html runs in a sandbox without the origin of Echoes. Cache-Control: no-cache, no-transform.
- Limit: whoever controls the server controls this page as well. The fingerprint has to reach the recipient another way, too.

**The set-up**
- Every service has a limit for its log: 5 files of 20 MB.
- deploy/offline-bundle.sh needs neither .env nor secrets, never replaces a file, and gives the bundle its name only when it is complete. init.sh makes no new master key where another master_key.* lies in the folder of the secrets, and says when an address was not written down because .env is there. bare-metal/install.sh ends with an error when the new version does not get ready. Both put a file in its place only when it is whole; an installation
  that was cut off goes on with the passwords and the master key that it had made.
- deploy/init.sh <host> [https://<address>]. Without root it ends with an error and the one command to run when user 10001 cannot write into the folder of the heads.
- The API tests make databases called echoes_suite_<run>_..., with a comment that says so. They drop only databases with that comment whose run has ended.

## 36. Numbers, struck-out text, corrections in files, hostile files (added after the full audit; takes precedence over earlier sections)

### What the worker reads, counts and says (takes precedence over earlier sections)

**Numbers**
- There is one way to compare numbers: between two speech models, between a scan and its hidden text, between a picture and typed text, and between a source and its translation. Two different amounts are never the same: signs before, behind and around a number and before or behind the currency, decimal and thousands separators, percent, ranges, fractions
  and units count. The same amount in another style is no difference: RM1,000.00, RM 1000 and RM1.000,00; -RM5 and RM-5; digits of Tamil, Arabic, Chinese full width and other scripts. A style that can be read in two ways (1.234) counts as different.
- The rules, in full in the head of workers/echoes_worker/numbers.py:
  - A minus is the same wherever it stands (-RM500, RM-500, RM500-, 500- MYR, 500 MYR-) and so are brackets around an amount of money. CR and Kt, DR and Dt are sides of an account, no signs: they are compared by themselves. RM500/- and RM500.- are RM500.
  - The currency can stand before or behind and be written out (RM, MYR, ringgit). Another currency, or none, is a difference.
  - Zeros at the end of the decimals do not count with a currency, a unit, percent or a number over 999 (RM500 = RM500.00, 1234.5 = 1,234.50). Without these they do, since 2.30 can be a time or a section.
  - Thousands with comma, dot, space or apostrophe are one number. The names of thousand, million, lakh and the like are worked out (RM1.2 juta = RM1,200,000).
  - Dates, times, telephone and account numbers and those of identity cards and bank cards are no amounts: a hyphen in them is no minus, and only the digits count. A hyphen that begins a line of a list is no minus either.
  - It counts how often a number comes. RM50 RM50 against RM50 is a difference.
- numbers_differ goes by the same rules, whatever the order of the words, and lets dates and times be written out (01/12/2026 = 1 December 2026, 2.30 petang = 14:30, 2230 hrs = 10.30 pm). translate_file holds every line that a machine made against its source, also those it takes from an earlier translation. Lines of a person are not checked.
- A text from a picture is only left out when the page says the same words with whole numbers equal; each place of the page answers for one text. RM50 beside RM500 are two texts. There is one record for a page: when the page says something once and two pictures on it show it, one of the two stays.
- XLSX times keep fractions of a second as far as their format shows them; what is beyond it is in alt with alt_from stored_value.
- translate: the result has numbers_differ: [segment_id], the lines whose translation has other numbers than the source. translate_file: warning numbers_differ {count, lines} (serious; lines count the segments from 1, at most 200). Single digits, which are mostly written as words, do not count. It is a place to look at, not a fault. It also
  finds most answers of a model that did what a text told it instead of translating it.

**Segments of a recording**
- A segment names only calls that heard its words. A new one begins where model_call_id or second_model_call_id changes. The limits of 30 s and 60 words hold for utterances with rough times (no_timing) too.
- No segment is longer than 30 s, also when a model gives one single word more. Such a segment has the first 30 s and no_timing, and the warning words_stretched {ranges: [[start_ms, end_ms]]} (serious) has the times that the model gave, because other words may be missing there.
- language_hints: every spelling of Tamil (ta-IN, tam) is sent as ta.

**Struck out and hidden**
- What a file shows as struck out is treated like a tracked deletion: the text has the words that stand, and beside them alt with alt_from tracked_change says what stood there before (flag disagreement). A passage that is struck out as a whole is a segment of its own with […] as its text; within a paragraph its locator ends in /deletedN, in a PDF /deletedN@box.
  Read are: DOCX (strike, double strike, also by style), PPTX, XLSX (whole cell and parts of it), HTML (del, s, strike, line-through also from the style sheets of the page), SRT and VTT (s, strike), PDF (lines drawn through words, remarks of the kind StrikeOut).
- Hidden text is read, and is a segment of its own with the flag hidden_in_file; within a paragraph its locator ends in /hiddenN. DOCX hidden characters and rows, PPTX hidden shapes and slides, XLSX hidden rows, columns and sheets, HTML (hidden, display, visibility, opacity 0, size 0), PDF (white on white, covered by a box).
- Warnings: struck_out {count} (serious); hidden_content has count for such passages, places for sheets, rows, columns and slides, or both; ins and del of HTML count in tracked_changes. page_styles_not_read (serious, no params): a page with more than 2 MB of styles, more than 2000 rules or rules that take too long; what it hides or strikes out may not be marked.
- Pictures and scans: ocr writes struck-out words between ~~ and ~~ (instructions version 2). The worker takes the signs out and gives the same form as for a Word file: text without these words, alt with alt_from tracked_change, a block that is struck out as a whole as […], and struck_out, whose count is that of the file and its pictures together.
  - Such a block is never left out because the page or the layer of a copier has the same words, for these do not know that they are struck out. Where a copier read the paragraph with or without the struck-out words, nothing more is said. Where it read something else, its reading is a line of its own with text_layer_only and disagreement.
  - Only two tildes right before the first word and right behind the last one count. Rows of tildes, single ones and those with a space inside stay in the text. Two tildes without a matching pair stay too, and give the flag disagreement. Where the page itself has the same words between tildes as text, they are text.
  - Limits: in a picture without any text behind it, words that are really printed as ~~so~~ cannot be told from struck-out ones; they are then in alt, with the warning. A stroke that the model writes over two blocks is not joined: the tildes stay visible, with disagreement.
- A translated copy keeps struck-out and hidden text as it is, untranslated.
- Limits: layers of a PDF that are switched off, and words struck out by a line that is not level with them, are not told apart. White text in Office files is read, but not marked. ~~ in Markdown stays in the text as it is.

**Pictures inside documents**
- This replaces "at least 150 x 50 and 30,000 pixels". Skipped without a word is only what cannot hold one: under 8 pixels on a side or 400 in all (Office, HTML), under 5 points on a side or 150 square points (PDF), and pictures of one colour. All others are read by ocr, each once however often it is shown, also at another place of each page.
  Without AI, or beyond the limits, they are named in pictures_not_read or page_images_not_read.
- HTML: pictures inside the file (data:) are read. Those that it only points to are never fetched, and count in pictures_not_read, as do those inside the file that stand in a hidden part or cannot be unpacked. A web page with pictures has main_text_only.
- HTML forms: what a person sees in them is text of the page, in a form element or not, also when it can only be read: input (each kind that shows its value), textarea, output, the chosen lines of select (without a choice the first, where the list shows one line), and boxes and radio buttons as ☑ and ☐. A label with its field is one paragraph. Buttons and placeholders are left out. A password is
  shown as eight dots. Fields of the kind hidden are never shown; fields_not_shown {count} (for information) says how many have a value. A field that styles hide is hidden text like any other. A translated copy keeps the fields as they are. The paragraphs of a page with fields are counted anew, so process such files again that were read before.
- Limit: a picture with typed text all over it, such as the background of a page, is only read where at least 30 points are free of text.

**Markdown**
- Lines between --- at the start are settings only when there is a closing line and each one that is not blank says "name: value" from its first column. One list item, comment or indented line makes all of them text. They and blocks of code are segments that are not translated, with the locators settings and codeN.

**What people corrected**
- translations in the context of translate_file: for every segment of the present transcript that was ever translated into the language, one entry, in the order of the segments: {segment_id, rendition_id, text, edited, revision, source_revision, stale}. It is what a person wrote about the source as it is now, if there is such a text in any translation; otherwise the latest line, by the time of
  the correction or of the translation. source_revision: the revision of the segment that it was made from. stale: the segment was changed since. So a change of one line never loses the corrections of the others.
- rendition.segments, also in exports: the same fields without rendition_id.
- A new translation takes over what people corrected in earlier ones of the same language, for every line whose source is still the same: edited true, with the author and the time of the correction; the machine's new text is revision 1 in the history of the line. Where the source has changed since, the new text of the machine stands, and rendition.corrections_left: [segment_id] names these
  lines (absent when there are none). rendition.created in the log has corrections: {kept, left}.
- translate_file: the text of a person always goes into the file, also where a model would have had nothing to translate (numbers, codes, single letters). Lines that a machine translated from an earlier wording (stale) are made again, those of a person stay.
- A line of a person with stale true was written for an earlier source. It is in the file all the same, and corrections_outdated {count, lines} (serious) names it, as does the notice in the file; in subtitles the line has [edited for an earlier wording / disunting untuk teks terdahulu]. Two-column PDFs mark it like an export.
- What cannot be written, for example a word that a formula of the workbook compares with, is listed in the file's notice with place and text. The result has not_written: [segment_id] and the warning corrections_not_written {count, lines} (serious).
- In Excel no result of a formula changes through a translation (from 0.3.1 on). Formulas in cells and names, conditional formats, lists for input and filters are taken apart, with what they compare: SUMIF, SUMIFS, COUNTIF(S), AVERAGEIF(S), MAXIFS, MINIFS, the D-functions, MATCH, VLOOKUP, HLOOKUP, LOOKUP, XLOOKUP, XMATCH, FILTER, SWITCH, SEARCH, FIND, EXACT and = <> < > anywhere.
  A criterion that is written in the formula (`"Batal"`, `"<>Batal"`, `"=Batal"`, `"Batal*"`, `"*Batal*"`) keeps the cells of its range that fit it, and no other cell of the range may get a text that fits it. Where the criterion comes from a cell or is worked out ("<>"&A5), where the order counts (">=M", a search that is not exact), and where the letters themselves count (LEN, LEFT, UNIQUE, SORT), the whole range keeps its text. What such a cell is itself made of by a formula keeps it too.
  These cells are named as before: values_used_by_formulas_kept, for a ready text corrections_not_written. A formula that compares cells which nobody can name beforehand (INDIRECT, OFFSET, LET, an unknown name, one that cannot be taken apart) is named: formulas_not_judged {count, places: ["sheet1/rows4"]} (serious). Its results are to be compared after the file was worked out again.
- The notice of a translated file names the places that a person corrected, each with the first 40 characters as they are in the file. What could not be written is quoted in full, for the file has it nowhere else, and the notice is there even when nothing else was translated. Office files without core properties get them for it. Subtitles, as files and as exports, have [edited / disunting] behind the line.

**Exports of something that is out of date**
- With rendition.stale or stale lines every format says so at the top (NOT UP TO DATE, TIDAK TERKINI), and marks each such line "source line changed". What was changed is not said, only what it can be: the words, who speaks, settled readings, the division, or a part that was never translated. JSON passes the fields on.
- With rendition.corrections_left every format marks these lines "replaces a correction" and says at the top that a person had corrected them before the source was changed.

**Empty answers**
- summary, extraction, statement_draft: every window is asked twice before an empty answer is believed. When one of the two answers named places that do not exist, and none was good: invalid_citations. When both were empty: model_empty for summary and statement_draft, unless the text has under 20 words (under 200 for one part of a long text); for an extraction
  it is an answer. A field that was not asked for, such as gaps beside the points of a summary, does not count as something said. Both codes are retryable. An empty result has empty_reason: "nothing_relevant".
- rejected: points that were dropped. New beside it: invented, how many places were named that do not exist, also by points that were kept.
- A line of a translation that comes twice with different texts is asked for again.

**Waiting**
- The worker never asks a model before the time in Retry-After, and the other threads of the job wait with it. Up to 120 s it waits itself. For longer it ends the attempt at once with the code of the API (model_busy, model_unavailable), retryable, so that the API can hand out the job again when the time has come. Values that are no number or date are ignored.
- The longest time that any thread was given holds for all of them. Once one of them has to end the attempt, the others ask nothing more, and those that wait, or have a question on its way, stop within seconds.

**What papers say**
- Statement: a signature picture that cannot be decoded, or shows nothing, never stops the paper. In its place stands "Signature picture cannot be shown. SHA-256: ..." or "The signature picture shows nothing. SHA-256: ...", in the language of the statement. The hash is that of the decoded bytes. The code signature_unreadable is no longer sent by the worker.
- That the witness confirmed the text is said only when readback.confirmed is true and the statement is not in draft or in_review. A read-back from before is then shown with "The statement was opened again after that, so this read-back no longer counts." The closings that Echoes used to have, which say that the text was read back and agreed, are left out
  without a valid read-back, with a remark. Other closing words are printed, with the remark that they belong to the form and prove no read-back.
- Disposal certificate: the key and the files are two statements. files_removed true: none was left on the disk; false: "is under way", also in the warning at the top; missing: the paper says that the record does not tell.
  What becomes unreadable with the key is only the content that was encrypted with it: the original, transcript, translations, summaries and statements. The paper names what is kept and can still be read: the disposal record, data that are no content, and the audit log.
- section90a_pdf and disposal_certificate print audit_check, and at the top NOT CONFIRMED when a log failed. Without audit_check, or without record_check on the 90A sheet, they say that they do not tell. The 90A sheet names what is in record_check.not_checked.
- Any file can be taken out of a pack or passed on alone, so each one carries what is wrong with its source. The context of evidence_pack has audit_check and record_check beside the rest, and every member gets them: a failed log and the problems in record_check (the first 20, and how many more) stand at the top of PDF, DOCX, TXT, statements and the 90A sheet.
  JSON has, behind schema: notices (the same in sentences, with the serious warnings of the source), audit_check and record_check as they were given, or null. SRT and VTT say before the first words that a log failed, that the records contradict the log, how many serious warnings there are and how many passages have a mark that subtitles do not show; VTT has the sentences in full as NOTE.
  Files that the API writes itself (original, item.json, transcript.canonical.json, statements.json, revisions.json, model-calls.json, audit.json) hold data without sentences; warnings.json and the manifest stand beside them.
- translate_file: warnings of the context (as in exports) are named in the notice of the translated file, in both languages; subtitles give their number and the item. Notes of reviewers are not written into it. Places whose numbers differ from the source are named in the notice, or marked in the line in subtitles and in the bilingual PDF. Exported translations mark the lines in rendition.numbers_differ.
- disposal_certificate reads item (id, kind, classification, classification_label, sha256, size, created_at) and disposal, all from the verified certificate, and nothing else about the item.

**Files built to do harm**
- A process that reads a file can use no socket of any kind, send no signal to others, not leave its process group (which is killed at the end), make no namespace, and not look at or change the limits of other processes. This holds without Landlock too.
- xml_refused: also parts of Office files in an encoding that writes ASCII in another way (UTF-7, UTF-32, EBCDIC, ISO-2022).
- HTML with up to some 900 elements inside one another is read whole; deeper pages are file_too_complex. Before, everything after 255 was left out without a word.
- file_too_large: more than 40 million characters of text, also when a small file repeats the same text in many cells.
- Two texts that repeat the same few words thousands of times are compared up to a limit; the rest then counts as different. Nothing is lost by it.

### Three principles for reading and comparing (after the third and fourth round; takes precedence over the lines above)

**Echoes never states a meaning that it only inferred from looks** (principle 3; it stands above the other two)
- A tick, a strike, words that are hidden, replaced or generated, a value that a browser would change: either the format of the file says it unmistakably, then it is read. Or it is not stated as a fact: the place gets a serious warning that names page, sheet or paragraph and says "compare with the original", and the picture of the page goes to ocr where there is one. No rule guesses.
- Read as fact:
  - Word: text, tables, tracked changes, strike and double strike (also by style), hidden characters, content controls and form fields with their state, numbers of lists.
  - PowerPoint and Excel: text, strike as a direct format, hidden slides, rows, columns and sheets, numbers, percent, currencies, dates and times whose format is one of the plain ones, old form controls that have a state in the file.
  - PDF: text; form fields with a state in the file (the name of the field, else the words directly beside it when the row leaves no doubt); remarks of the kind StrikeOut; signs of the font Wingdings.
  - HTML: plain text, tables, lists; del, ins, s and strike; display:none in the tag itself, and the attribute hidden. Nothing else of a style is worked out.
  - Subtitles: cues with whole times. Markdown and text: all.
- Named, not decided:
  - PDF: every drawn thing that is not on this list: level and upright lines (also with their ends cut at a slant, as at the corners of a frame); closed plain rectangles that are 180 points or more on a side, stand side by side or on one another (cells, squares for letters) or have words on them; full dots and squares up to 7 points when all of the page look the same and nothing else on it is named (bullets). Whatever has a curve or a slanting line is named, wherever it stands and however large it is, also in tables and rows; so is an area that gets its shape from an edge along which it is cut off, a colour that runs, a fill that is a drawing itself, and a dot that a broad pen makes; so are single small boxes, and a small full box without a word in a row of others. Also named are handles of printed fields, words with a line drawn through them, and fields whose label is not certain.
    Words that nobody can see are taken out of their sentence and are a segment of their own with hidden_in_file, and the page is named too. This is not worked out from the kinds of covers, which have no end: each page is drawn without its text, and with one layer of it at a time. Texts that touch one another are in different layers, so that a new word over an old one does not make the old one seem visible. A letter is hidden when it changes nothing in the picture, less than half of its height or width, or when its colour has a contrast under 1.6 to 1 to what is behind it (WCAG); so is one that is under 1.3 points high, or that later letters of about its size cover by half.
    When two letters of different texts share more than a quarter of their place, the page is named as well. The text that was drawn first and is covered is the hidden one, also where the new one has the same letters (500 under 600). The same letters drawn again at nearly the same place, to look bold, are one text and no hint, when all letters of the word were drawn again. When only a part was (500, and 1500 over it), the later word holds, the earlier one is hidden, and the page is named and goes to ocr.
    That holds for words under an area, a picture, a form or a remark, in or near the colour behind them, nearly transparent, cut off or outside of the page. On a scanned page the reading of the copier behind the picture is what it was.
    marks_not_decided {count, pages} (serious). The page also goes to ocr. No sign is put into the text for them; lines through words are still marked as struck out, and named too. A drawn logo is named, once on each page that has it.
  - HTML: every file or captured page that has more than a short list allows (documents/looks.py): tags of text, tables, lists and pictures; font family (none of signs) and size, line height, weight and slope, margins, padding, widths, alignment, page breaks, and borders of tables, all with plain values. Around other elements a border may be above, below or on the left; a whole frame can be a mark. Everything else is named and not worked out: any other property (colour, opacity, position, visibility, line-through …), any at-rule but a plain @page or @media print, screen or all,
    styles that lie elsewhere, scripts, form controls, tags and attributes that are not on the list. looks_not_decided {count, paragraphs?} (serious; without paragraphs it can be anywhere in the file). Words that a style may hide stay in the text, with the flag compare_with_original. page_styles_not_read no longer comes.
  - Excel: all cells with a conditional format, a set of symbols that hides the value, or a style of a table that can change them; and cells whose letters have the colour of what is behind them, or nearly (also from the theme, by number or with a tint, and yellow on white: a contrast under 1.6 to 1).
    Exactly one part of a number format is chosen for a value, as Excel does it (the first; the second for a loss; the third for zero; the fourth, or one with @, for words), and nothing else of the format is looked at or shown. The stored number chooses it, before it is rounded (0.2 is no zero) and before it becomes a date (with dd/mm/yyyy;; a loss is hidden and no day in 1899). It is only read when it is General, a plain number, percent, a currency (also with the usual room, minus or brackets for a loss, and a dash when the value is exactly zero), or a date or a time that has a sign for a day, a month, a year or an hour, minute or second. With anything else, that is words, other signs, a colour, thousands left out, a condition, a number that the format does not show, or a loss that does not look like one, the cell is named. Its text is what Excel shows, with the stored value in alt (alt_from stored_value) where that is another; where it is not certain what Excel shows, such as with a condition, it is the stored value.
    When that part of the format is empty, or its colour is that of the cell, the text is the stored value with the flag hidden_in_file. cells_not_decided {count, places: ["sheet1/rows2-9"]} (serious). Scales of colour, bars and icons only say more about a value that can be seen: cell_colours_not_read {count, places} (for information).
  - Subtitles: a block is read as number, time, text only when it follows that pattern and an empty line stands behind it. In any other block every line that is no time stays as text, digits too, in cues_damaged. A number in such a block can therefore be the number of a cue.
  - Pictures: when the page and a picture on it say the same words with another sign of choice (☑ ☐ ☒), both stay, with the flag disagreement.
- New flag of a segment: compare_with_original (reading aid like the others; exports print it as "compare with the original / bandingkan dengan fail asal").
- Limits: nearly every page captured from the web has styles or scripts of its own and so carries looks_not_decided; it is a true statement about such a page and says nothing about its content. Not named are emphasis (bold, italic, size, underline), lines above, below or on the left of a word, and frames of table cells, which could each be meant as a mark.


**Nothing that can be seen in a file is lost without a word**
- Every piece of a file is read, given to ocr, or named in a warning. A rule that leaves something out has to name it. What may be left out silently is a list; everything that is not on it is read or named:
  - pictures that are one single colour in all channels once transparency is laid over what is behind them, and those under 6 pixels (Office, HTML) or 5 points (PDF) on a side;
  - in subtitles the heading, the blocks NOTE, STYLE and REGION, the numbers and names of cues and their settings; in Markdown the signs of the markup itself; in HTML comments, scripts and styles;
  - in Office files names of authors, field codes, places and sizes of drawings, sample text of empty placeholders, page numbers and dates of slides that are fields, the unused layouts, the cells behind a chart that the chart itself shows, descriptions of a picture that are only its file name;
  - in a PDF lines, frames, tables and underlines, bullets, rows of squares for one letter or digit each, and fields that show neither on the screen nor on paper.
- Office files and pages are gone through a second time (documents/account.py) by a way that knows nothing of the first and lists every text, also in elements and parts that no reader knows. What the first way did not bring counts in text_not_read. Slides and sheets that the list of the file does not name are looked at too, and pictures that no reader met count in pictures_not_read.
- This replaces "8 pixels or 400 in all" and "150 square points" in the lines about pictures.
- Read since then: comments of slides, text that slides show from their layout or master (locator layoutN/pM), headers and footers of sheets (sheet!marginN), all placeholders and notes, old drop-down lists and boxes in Word, phonetic letters, words drawn as shapes, the label of an option, pictures behind a page or in its drawings, hidden text of noscript and template, the numbers and boxes of a Markdown list.
  comments_skipped and layout_text_not_read now come only with a translated file and mean: not translated.
- Boxes and radio buttons that the format knows: ☑ and ☐ stand beside the label in Word, PDF forms, HTML and Markdown, also when nobody ticked them (Setuju: ☐). The same for ticks of the font Wingdings. Boxes, rings and strokes that are only drawn come under principle 3. Signatures and other drawings of remarks go to ocr as pictures, or count in drawings_not_read.
- Forms in HTML: a select or textarea belongs to its label like an input. The words on a button are a paragraph of their own when a field stands beside them.
- Subtitles: a cue whose times cannot be read, are missing, cut off, reversed or stand elsewhere is read all the same. A time line that is not whole stays in its text, and the times are then an estimate from its neighbours.
- A chart or diagram whose part is missing, or that has a text which was not read, counts in text_not_read, as does a value on a sheet that is in no cell. An Office file whose list of parts has a name that is cut off is refused (file_damaged).
- PDF: a file whose parts are not where it says, do not unpack or do not hang together is read as far as possible, with file_repaired.
- New warnings, serious: text_not_read {count}; cues_damaged {count, lines} (lines of the file, from 1); drawings_not_read {pages}; file_repaired (no params). New, for information: descriptions_not_read {count} (descriptions of pictures, hints in empty fields, messages of cells, the title in the browser, words on buttons that send or clear a form); list_numbers_not_read {count} (numbers that Word or a browser would make itself and that could not be worked out).
- Limits: signs of Wingdings on slides and sheets come out as the letters that are stored (ü for a tick). In a PDF that is not packed, one changed byte can make another file that is just as valid; no reader can tell.

**A translated file shows every word once**
- What a translation cannot change, such as the answer in a field, stays where it is, in HTML, Word (fields of forms and letters), PowerPoint and Excel by one and the same check (documents/changes.py, passage). It is compared whole, with its sign, its decimals and its tick: RM500 is not found in RM500.50, and ☐ is not ☑. A ready translation that has all of these answers is put around them, so none stands there twice. One that lacks one or says something else is not written: a machine's line that was ready is made again, and when a new one does not fit the line stays in the source language, lines_not_translated {count, lines} (serious). A person's line comes under corrections_not_written with its full text.
- There is one check for this (documents/markers.py, fits), on the line as it will stand in the file, for all formats, for persons and machines. The line is taken apart like figures are: every number, date and time that an answer is a part of has to be the same expression as in the source, with its sign, currency, unit, limit and part of the day (RM500 000, − RM500, ( RM500 ), RM500 - and more than RM500 are not RM500), and no sign, currency or digit may stand beside it that was not there. A currency in the text beside a field belongs to its figure (RM and a field with 500 can become RM500). No figure of a field may be in the line more often than in the source: "Balance RM500 RM500" can be two balances. Amounts are counted so in every language, also in those whose words are not known.
  Signs of a choice stay in the order of the source, so that the first one belongs to the first answer. What the answers mean when they are translated is not judged by a list of words. A line with two or more signs whose answers are in other words, or with one sign whose answer is not known to say the same, is written and named: ticks_to_compare {count, lines} (serious), and the file itself lists the place and says "Compare the ticks with the original". Only what says the opposite for certain is refused: an answer that became its own opposite (agree, disagree, do not agree, decline, refuse, enggan, menolak, tidak bersedia, true, not true, yes, no, in Malay and English, also behind a pronoun; a yes or no before or behind the answer, with a comma or in brackets, is read by itself: "No, I disagree" and "No (I disagree)" are a no, "No, I agree" says two things and is refused; each statement counts by itself, so "I do not agree and will not sign" is a no, and an answer with several statements of which one is negative, or with two negatives in one statement, is written only with ticks_to_compare), a "not" that went from one answer to another, or the answer of another sign.
  Without markers, two answers in fields may not change their places either ("Balance RM600, fine RM500"), since only the text says which is which. So a good translation that has to turn the order round is quoted and not written.

**Figures are the same only when all of it can be shown to be the same**
- workers/echoes_worker/figures.py takes each line apart into amounts (value, sign, currency, unit, side of the account), dates, times with seconds, ranges, fractions and calculations. Whole expressions may stand in another order, but not in a row of an account: a line with bars, with columns, or with two amounts side by side has to keep the order of its amounts, and one with clear distances also that of its whole numbers (Bayaran  500  1000). Within one nothing may move: 10/20 is not 20/10, RM500 - RM600 is not RM600 - RM500 and not RM500 + RM600, DR RM500 CR RM400 is not DR RM400 CR RM500. Whatever cannot be taken apart in full counts as different. Single digits count too, written as figures or as words; this replaces the line above that leaves them out.
- In a range the currency or unit is taken from the other end only where one end has none (RM500 to 600). Two that contradict each other are a difference.
- Everything that is recognised beside a figure has to be on both sides: currency (USD500 is not $500), unit, also of time (12 hari is not 12), limit (at least, ke atas), side of the account (also in a line without an amount, such as the head of a column), operation, seconds (10:15:00 is not 10:15). "RM500 ke atas" is a limit, but not before a name or a person (denda RM500 ke atas Syarikat X). 14 working days are not 14 days. S1 and J1 at the beginning of a line are Q1 and A1, and are compared by themselves: "S12: Jam 9 pagi" is "Q12: 9 am". Only "about" may be missing. Minus and tolak are a subtraction, to and hingga a range; the sign - can be either.
- Numbers in words are figures: two to the hundred thousands, dozen and half, in Malay and English. "One", satu and a are not, for they say much else; but one hour, sejam, a day, seminggu and the like need the same unit on the other side. Days, months, parts of the day, noon and midnight, places in a row (ketiga, third), half and "hundreds" need a word or figure of the same meaning on the other side, as often as they are there. This holds for Malay, English, Tamil and Chinese; in Tamil and Chinese only tens and small numbers are known as words, and days and parts of the day in Tamil only answer for those of the other text.
- 60 for 0 at the beginning of a number counts as the same only when the words beside it name a telephone on both sides, or nothing on either (a + alone says nothing). When one side names an account, a card, a receipt, a case or only "No.", it does not. All other long numbers are compared digit for digit.
- A date or time that lacks a part the other has is a difference: day, month, year, seconds, half of the day (8 pagi is not 8, with pukul or without; "2 malam" are two nights only behind a number of days or a word such as selama; a clock of 24 hours says it itself: 08:00, 10:15, 14:00).
- A word that belongs to a figure is bound to one figure and used once: a unit, half, a part of the day, a month, a side of the account. Debit RM500 and RM600 names a side for one amount only. The same holds for a word that stands for a whole figure (noon, midnight, one, five): "noon" once answers for one 12 tengah hari and not for two, and "first" for pertama and not for a 1 as well. In Malay only se with a word for counting (seorang, sepucuk) is one, and "an officer" for seorang pegawai does not answer for "1 surat" as well. A word for one that stands behind at, to, di or kepada does not answer for a 1 that stands in front of it: "accounts at a bank" for "1 akaun di bank" is a difference. Two numbers with nothing but a tab or a wide gap between them keep their order. A word that is left over on one side, or that cannot be bound for certain, is a difference. Half an hour is 30 minutes and a quarter of one 15; half a day, week, month or year keeps its unit. One and a half and one and a quarter are 1.5 and 1.25 of their unit in every order (satu jam setengah, satu setengah jam, sejam setengah, one and a half hours, an hour and a half). Seconds that are written count, also as :00 at noon and at midnight.
- Known to be harmless, and no difference (the list and its tests are in tests/test_made_figures.py, PERMITTED): RM500 and RM500.00; RM050.00 and RM50.00; RM1,200,000 and RM1.2 juta; -RM500 and (RM500); RM500 (DR) and RM500 debit; 14:00, 2 pm and pukul 2 petang; 12 pm and noon; jam 2230 and 10.30 pm; 01/12/2026, 01/12/26, 1 Disember 2026 and December 1, 2026; 12/2026 and Disember 2026;
  1/3, 1 of 3 and 1 daripada 3 for pages and counts; <RM500 and less than RM500; 500+ and more than 500; minus, tolak and -; numbers in words (dua puluh lima, 25; 5 saksi, five witnesses; ke-2, second); pukul dua setengah petang and half past two in the afternoon; the same in Tamil and Chinese.

**Tables of a PDF, and raised figures**
- A table comes out row by row, one segment for each row, with the locator pageN/tN/rN@box and its cells from left to right between bars: `05/03/2026 | Transfer |  | 500.00 | 1,200.00`. Nothing between two bars is an empty cell. The lines of one cell belong together. A bar that is printed on the page is written `\|` and is no border. A form with labels and values beside each other has the same form: `Name | Tan Mei Ling`.
  Word, PowerPoint and Excel keep one segment for each cell, and so does CSV (between commas, semicolons, tabs or bars, as most rows have it). 17,462.58 without quotes is one cell where the row has one cell too many. What is written back is quoted where it needs to be, and all that stands between the cells is copied. A file in which most rows have no such sign is read line by line.
- The columns come first from a grid that is drawn, then from the heads and from edges that repeat under each other, and last from the room between them. The heads Debit, Kredit, Credit, Baki and Balance never share a column, and a head without any entry keeps its own. The head of a table is its first row, on each page where it is printed. Where a table goes on over a page without its head: table_continues {pages} (for information), and the columns are those of the page before, also one in which the page has nothing. Text in two columns is no table and is read column by column.
- Two columns of a page (from 0.3.1 on) are told by a strip that stays free, on each part of a page that it divides. The left side is read down before the right one when the numbers go on from the end of the left side to the start of the right one, when both sides are lists with points, or when paragraphs of one side begin beside the middle of a paragraph, or between two lines, of the other. What stands above, below and across stays there.
  When short paragraphs stand line beside line without numbers, nobody can tell them from a table: the reading stays as it is and the page is named with tables_unsure. So is one where the last line on the left could belong below both columns. Amounts, crosses, labels with a colon, two names below two lines to sign on, and rows with three cells or more are a table.
- A PDF does not say where a table has its rows and columns, so they can be read wrongly. A page is named, tables_unsure {pages} (serious), when anything does not fit together: a head over a column without entries beside amounts without a head, two amounts or two heads in one cell, amounts of one column that end at different places, a wrapped line that could belong to the row above or below it, a row that a page cuts in two, lines beside the table that fit none of its columns, a table that changes its columns. The cells of such a page stand as they were read and are to be compared with the original. The words are all there; which column or row they belong to is not certain.
- No table makes a reading fail. When no columns are found for lines that look like rows, or the reading of a table ends with an error, its lines stay whole, each from left to right in one cell, and the page is named with tables_unsure.
- ocr (instructions version 4) writes tables, forms and raised figures of scans and pictures in the same form; their locators stay pageN/pN.
- translate and translate_file send each cell that has words as a line of its own, and put the answers back between the same bars. numbers_differ compares cell with cell, so an amount in another column is a difference.
- The bilingual PDF draws the cells side by side. A table whose first row names its columns repeats that row, in both languages, on each page that it goes over (from 0.3.1 on). When a row or its translation has another number of cells than the table, for example after a correction, the text of a person stands as it was written, and the whole row is shown as one line with its bars: no cell moves to another column in silence.
- A small raised figure behind a word or a number, such as the mark of a footnote, is written with ^ (RM12,000^1), in PDF, HTML, Word and scans. When Word and HTML files are translated the sign is taken out again and the figure stays raised. PowerPoint and Excel are not covered.
- A page that stands on its head goes to ocr, with its picture turned. On a page that also goes to ocr because of drawn boxes, words that its text has already are not taken a second time, except beside a sign of a choice.
- Limits: a page of a PDF that is turned is not read by rows. Pages whose stored text cannot be trusted are read by ocr, so their rows are those of the model.

**Measured**
- Tables made by chance (7200 PDFs, six seeds with 1200 each; widths, alignments, rules, fonts, wrapped lines, columns with few entries and page breaks by chance, many of them tighter than ordinary papers): 5119 right, 1766 wrong and named with tables_unsure, 304 right and named without need, 11 wrong without a warning. Of 180,134 rows 159,007 (88.3 %) and of 880,826 cells 794,959 (90.3 %) came out right. The rules were made with the first three seeds, where none is wrong without a warning; the 11 are in the other three, which were new to them (0.3 % of those), so other papers can have such a fault too. Among them: the first line of a wrapped cell read into the head when lines and rows stand equally close; two heads, or a number and an amount, less than about a letter apart read as one column; a head that runs over a drawn line into the next cell; and the sentence below a table read as a row.
- Pages in two columns made by chance (1200, three seeds; paragraphs of one to thirty words, with numbers, letters, points or nothing before them, headings, a bar or a box, unequal lengths, a letterhead above, a line below): 801 right, 110 right and named, 286 wrong and named, 3 wrong without a warning. In the third seed, which was new to the rules, none of 400 was wrong without a warning; version 0.3.0 had 209 there (639 in all three). Nearly all that are named are short paragraphs without numbers, line beside line.
  Of 1200 tables of two columns of words from the same three seeds 27 were wrong without a warning (0.3.0: 173), nearly all with the last lines of a cell read after its row, and 169 were named though they were right: a table of two equal columns of words looks like such a page.
- Workbooks made by chance with formulas of many kinds, conditional formats and filters over words (2100 workbooks, worked out before and after the translation by a small calculator of the test, as no spreadsheet program is at hand): of 60,838 results none changed, with 49,993 texts translated; without these rules 2013 of 8618 did.
- The 145 papers of an auditor (few entries, page breaks, wrapped and compact columns): all right, 3926 rows, none named. The 150 pages with text of a tester: 5 named without need. Of 120 small drawn grids with words by chance (tests/test_round6_worker.py) 1 was named without need.
- Tables of PDFs, with the 120 ordinary PDFs of an independent tester that have text (statements, invoices, payslips, schedules, forms; three programs): of 2008 rows 1959 (97.6 %) came out with every cell in its column; 40 of the other 49 stand on two pages that are turned, and 9 are on pages in Tamil and Chinese that go to ocr. The same papers before: 1792 rows torn. No newsletter, letter or article became a table.
- With all 258 papers of the same tester (tests/test_round8.py has a test for each repair): good translations of whole files had a needless hint on none of about 10,400 lines (before: 76, on 43 papers). Of 11,740 lines with two amounts changed about 512 (4.4 %) got no hint, such as lines of a payslip in plain text with words between the amounts (before: 84.8 %); debit and credit changed about always got one. Names, and a "not" that is missing, are not checked.
- Figures (tests/test_made_figures.py; Malay against English, 9 seeds with 5000 pairs each, both directions; numbers and names in words on either side, and one currency, unit, half, limit, side, month, part of the day, operation, seconds, label or name left out or bound to the other figure), after the sixth round, 7 seeds with 3000 pairs each: changed lines without a hint 0 of 42,000; lines that say the same with a needless hint 6 of 42,000. The test allows none of the first and 0.5 % of the second.
  80 sentences as they stand in statements and letters, with good translations (tests/test_ordinary_sentences.py), get no hint; the test allows 3 %. These counts hold for the kinds that the generator knows. A comparison without a figure is not checked.
- Page warnings in PDFs (tests/test_round6_worker.py, ECHOES_ROUNDS=2100, seed 78): of 2100 pages with a curve, a ring of short lines or a slanting line of any size, colour and distance, also in tables and rows, all were named; of 2100 tables of level lines and plain boxes, none. Of 2100 pages with a word that was covered, pale or plain to see, in colours, widths and orders by chance, none was read wrongly.
  After the seventh round (tests/test_round7_worker.py, ECHOES_ROUNDS=2100, seeds 11 and 12): of 4200 texts that were covered and written anew, in four fonts, 0.6 to 1.8 times as large, moved, letter by letter, upright, sideways and upside down, all were told apart, with the page named and read from its picture; of 4200 texts drawn two or three times to look bold, none was doubled or named.
  Of 48 print-outs of ordinary papers (18 of ours, each by two programs, and 12 of the auditor's: letters, statements, payslips, invoices, lists, reports) 6 were named (13 %), all by the rule about curves and single boxes: a status and a frame with round corners by each program, a list with rings as points, and one small shaded cell without a word. A letterhead with a drawn logo is named on each page that has it; a logo that is a picture is not.
- Number formats in Excel (the same): of 2100 cells with words, colours, empty parts, conditions and signs in the format all were named, with the stored value; of 2100 with a plain format none. After the seventh round (tests/test_round7_worker.py, seed 78): of 2100 values below, at and above zero in formats with one to four parts, where each odd part has a word of its own, all showed the right part and only that one, and were named when that part is odd and only then.
- Fixed parts in translations (the same): of 2100 lines whose sign, currency, digits or limit beside a fixed part were changed or not, and 2100 with signs of a choice in any order, none was written that says something else, and none refused that says the same. After the seventh round (tests/test_round7_worker.py, seed 78): of 2100 pairs of answers, straight, turned round and in another order, and 2100 lines with an amount once to four times, none that was turned round or says it more often was written, and no straight one refused. Of 2100 lines with one to three times, days and amounts, one of them left out, in both directions, all had the hint, and none that was whole.
  In HTML, of the same 30 papers 7 were named (23 %): those with a colour, columns, a frame around words or a drawn logo. Pages captured from the web nearly always are.
- Reading (tests/test_made_documents.py; a word of its own in every place that can be seen; in every other file the words are numbers; seeds 4, 5 and 6 with 8 rounds each): 312 whole files in 13 kinds, no word missing without its warning.
  One line, tag or attribute changed: 7680 files (DOCX, PPTX, XLSX, HTML, SRT, VTT, MD, TXT), none lost a word in silence. One byte changed on the disk: 2880 Office files, none; 960 packed PDFs, 2 (0.2 %; the test allows 1 %); 960 PDFs with forms that are not packed, 8 (0.8 %; the test allows 5 %). HTML with six more seeds: 1920 files, none.
- There and back: 384 translated files, made anew or from ready translations, had each word as often as the source.
- In the damaged files, places where the change itself takes the word off the page count as nothing lost: a paragraph without the class for which the style sheet adds words, a cell without its number format, a list without its form.
- Both generators are part of the tests with a fixed seed and a moderate size. ECHOES_SEED, ECHOES_PAIRS and ECHOES_ROUNDS try others.

## 37. The web app: what a device keeps, the end of a session, typing, offers, large letters (added after the full audit; takes precedence over earlier sections)

### N. The web app: what stays on a device, when a page closes itself, and what it says about contradictions (takes precedence over earlier sections)

**What the browser keeps belongs to an account**
- Kept are: recordings and their pieces, half-sent files, the key of the device, the place and title chosen for a recording (IndexedDB echoes-recordings); echoes.owner (the id of the account that was signed in last), echoes.used (that id and a time), echoes.alive and the id of a running recording (only times, removed when it ends), language, theme and whether the keys of the player are on (localStorage); which signature somebody was waiting for, with the account it belongs to (sessionStorage); the files of the app itself (Cache, never anything under /api or /verify).
- Every access to a recording or a half-sent file names the account and is checked in one place (lib/vault.ts, own): list, open, read, place, continue, send, close, delete. It is checked again in the transaction that writes, and before each upload with GET /me while the hold on the recording is kept, because all tabs share one session.
- For another account there is only a number, and "This recording belongs to someone else" at an address that names one. No title, no length, no time. It stays until its owner signs in here.
- Each entry of the browser's history bears the id of the account. An entry of another account leads to the start page.
- The language, theme and layout of the last person are the only things that the next one gets.
- Limit: this protects against whoever uses the app. Whoever can use the tools of the browser or the disk of an unlocked device can reach recordings that were not sent yet. The page says so.

**The end of a session without a word from the server**
- A page counts 29 minutes 30 seconds from the moment when it asked for the last thing that a person wanted and got (no X-Echoes-Background, no /status, /setup, /auth). The half minute is the step in which the server renews last_seen_at. It counts by the clock on the wall and by the browser's own, and the longer time holds: sleep counts, and setting the clock back wins nothing. A time from the future counts as none.
- Then it covers everything, stops all sound, forgets what it had loaded and asks for a sign-in. Typed text stays in the page for the same account; another account starts anew. It looks once a second, and at the first key, touch, focus, or return to the tab, before anything is shown.
- All tabs of an account share the time through echoes.used. Signing out, another account in another tab, or cleared storage closes the others at once.
- Handover: from the ends_at of the server, and at the latest half an hour after the handover and again after the signature. Emergency access: at its end. If the server cannot be asked then, the page closes.
- A recording that runs goes on and is kept.

**Typing while something is saved**
- What can be saved again takes typing on (passages, translated lines, statements, titles, names, templates). The answer counts only for what was sent; the rest stays as not saved, on the new revision. No page writes "changed by somebody else" about one's own save.
- What goes on record with the request (signature, read-back, reasons, certifying, disposal, sending) takes no typing until the answer is there.

**When the thing that is being typed in goes away**
- Typed words never go without a question or a copy that can still be reached. This holds for whatever replaces a text: translating again, processing again, joining, a newer version, reading back, sending back, certifying, destroying, a role that is taken away; by this person or another.
- What this person starts asks first: "Translate again", "Process again" and "Destroy" say that something is not saved; Cancel, Escape and leaving the page ask.
- A correction of a translation moves to the same passage of the newer translation and stays open there, with the new line beside it (pages/item/lines.ts). It is saved only when the person says so.
- Words without a place are shown at the top of the page with "Copy my words" and "Drop them" until they are dropped or the page is left (ui/kept.tsx). That includes what was typed in a dialog that closed by itself; passwords and codes are never kept. They are in the memory of the page only, for this person and this page (lib/aside.ts).
- A statement whose version rose while every word stayed the same (sent back, for example) is saved on the new version by itself. No action of the API writes a draft again in a statement that exists; should one come, the typed words are kept like the others.

**Names**
- Names, titles, file names, terms, addresses and places may be 120 characters and more without a space. The page breaks them anywhere (overflow-wrap on body), ordinary words never. tests/browser/tour.ts, sceptic "names", looks at every page and its dialogs with such names at 320 and 1440 px.

**After a break of the line**
- Events that were missed are not repeated (section 17), so the page then loads everything again that events keep current: items, jobs, statements, translations, reports and alerts. The stand-in of web/mock answers the same way.

**Storage that fails**
- Every error of the storage reaches the person in words, with "Try again" where that helps. Nothing is tried again by itself, except once when the browser had closed the database.
- The key of a device is made once, written, and read back. When that fails no recording begins. Only when another tab has written one first is that one used.
- A device that is full can still send what is on it.

**Days**
- A day without a time is a day in Malaysia. The page never makes it from a moment in the zone of the device. "Keep until" a day is its last second in Malaysia (T23:59:59+08:00).

**Out-of-date translations**
- With rendition.stale the page makes no file before the person has ticked "Make the file with the out-of-date translation all the same"; only then it sends allow_stale true. An out-of-date translated file has no download button, but a link that says what it is (?allow_stale=true). Lines with stale true are marked.
- Lines named in corrections_left are listed as places above a new translation and marked, until a person has corrected them again: there the correction of a person was not taken over, because the original has changed since.
- Lines named in numbers_differ are marked until a person has corrected them, and listed as places above the translation, unless the warning of the translated file names them already. The same marks and lists stand on an earlier version, about its own lines and leading to them, also when the transcript was made again since. A line can carry several marks at once; what is open is loaded again when transcript_version changes. A field that is missing says nothing, and so does the page. invented of a summary or extraction is said above its entries, like discarded.

**Signatures**
- The page looks at the picture by the rule of the server (lib/visible.ts, the same test pictures as picture.rs) before "Sign" can be pressed. A photograph is made smaller until it has at most 1 MB. Whoever changes the rule changes it in both places.
- A kept picture that cannot be opened is shown as "The picture cannot be shown".

**Records and audit log**
- A pack has one of five results (lib/pack.ts, packResult), in the order of the checkers: unreadable (audit_check or record_check has a wrong form, null included), failed (a log), contradicted (problems), incomplete (not_checked is not empty, or a member is missing), passed. Only passed says nothing. incomplete is amber, the others red. One notice, at the download and in the list, with what the checker will say and every reason. crates/api/tests/pack_checks.json holds the cases for the web app as well; whoever changes the rule changes it in all three places.
- The API sends null in a Job for what a pack does not say. The page reads such a null as missing (resultOf), never as passed. The answer would be exact if the API left the member out.
- Check a file names the seven answers of the checkers.
- The sentences of the server are translated in lib/differs.ts. A new sentence is shown in English until it is added there.
- Item.disposal with valid false: the problems, and no button for the certificate. files_removed false: "The files are not all removed yet".

**People**
- Outside the administration of the system no page lists accounts. An administrator of a department types the complete address. For an answer with pending: true the page says that the access was offered, until when, and that Echoes does not tell whether there is such an account; the list shows the offer, and it can be taken back there. An offer names nobody:
  it is in no list of people (who may certify, who may open an item).
- An offer with waits: "invitation_seen" says who has seen the invitation, and has a button Confirm (POST /grants/{id}/confirm). Before it the page asks to speak to the person, because the confirmation is an answer for who uses the account. The page says when the matter settles itself: a password that was changed after signing in with a mailed code, or set through a mailed link. A changed password alone is not named as enough.
- email is null for whoever gives no access there: the pages leave the address out, and the column when no address of another person is known. Accounts of other systems are told by user.service, never by the form of their address.

**Lists that the server keeps short**
- A page that shows fewer than total or jobs_total says so (GET /break-glass, /access-restorations, /webhooks/{id}/deliveries, POST /verify-file, the files of an item). For the items due for disposal the page takes overdue + due_30_days. The reviewers of a dashboard are at most 50, and reviewers_total counts all (0 for those who do not see who did how much).

**Alerts, waits, checkers**
- The bell shows unacknowledged of GET /alerts, or counts by itself when the server does not send it. record_differs is acknowledged with what was found and done.
- The texts of settings_changed and of every trouble with the backup or its copy (section 35) are translated by the sentences of the server (lib/format.ts); a new sentence gets the general text of its kind in Malay.
- Job.waits_until: "Waiting for the AI provider until <time>. It goes on by itself."
- Beside each evidence pack, on Check a file and on Governance stands the address /verify/ and that the fingerprint has to reach the recipient another way too. The service worker of the app leaves /verify/ alone.

**Menu, letters and keyboard**
- The foot of the menu says who is signed in, as text. My account and Sign out are rows of the menu. The second line of My account names only what that page has for this person: no password with single sign-on.
- Widths at which the layout changes, and the heights of bars that stay, are in em and rem: letters twice as large get the layout of a narrower screen. What has the focus is never under a bar (scroll-padding of html). tests/browser/tour.ts sceptic checks both on every page.

### Words that somebody gives, what they typed, and older files (after the fourth audit)

**A word holds for exactly one thing**
- Agree (ui/kit.tsx) is the only kind of tick with which a person vouches for something. It gets everything its sentence speaks of (useAgreed). When any of that changes the tick is taken back and a visible sentence says so. A question whose one button is the word gets `to`: the button then waits until "I have looked again" is pressed.
- The sentence of a read-back names who read, in which language, through which interpreter, and how many corrections there were.
- A signature belongs to the name and the way of signing with which it was given. Another name or way takes the picture and the consent back.
- The word to use an out-of-date translation holds for that choice. Whoever chooses something else and comes back gives it again.

**What was in front of the person (section 39)**
- The fields of section 39 come from what the page held when the editing or the question began, or when the person last pressed "I have looked again". No page asks for a newer state just before it sends, and a request that was refused is never sent again by itself. One exception, because there is nothing to look at: a version of a statement whose words, particulars, places and state are all the same as before.
- Correcting a translation: the original beside the line is kept with the draft. When it changes, the change stands under the box, and Save waits for "I have looked again". What was typed stays.
- Another speaker for a passage: kept as he was called when he was chosen. The same rule. Whoever changed only the words follows what others say of the speaker. After a conflict the speaker of both sides is shown.
- "Make a new one" at an older file never repeats an agreement that is gone: with an out-of-date translation it is there only while the tick for that translation stands.
- What was sent counts as saved once it is answered. What was typed since is something new on top of it, in every form and dialog, and nobody leaves it without being asked.
- Names of the speakers: a name that nobody touched here follows what others save. For one that was touched here and changed elsewhere the person chooses his own or theirs before anything is sent.
- A statement: each answer keeps the passages it rests on, as they were when it was opened or linked. When one changes, the change stands under the answer. An answer that was changed here is not saved, also not by itself, until the person has looked. A passage that is gone can stay where it was cited before and is taken out where it was cited anew.
- Certifying: when nothing but a settled word or the division has changed, it is refused, said, and asked again. An answer to a warning that came while the question was open stands in the question.
- Submitting, handing over and locking: when a newer version has the same words but other places, another settled speaker or another state, nothing is done; the page says what is different, and the person does it again.
- Every item that is not a recording says beside its text that Echoes reads the words, and that ticks, circles, strikes and colours can carry meaning; the question at Certify says it again. Nothing has to be ticked for it.
- A translation, summary, list of facts or translated file with earlier: true (section 38) is called one of an earlier transcript, and the page says that its text, warnings and certificate are not about it. A translation is then shown by itself, not beside the present text, and cannot be corrected; places in the source and warnings of the file are left out. No file is offered, also not all the same, only a new one.
- Many files (section 40): from 10 files on, chosen, dropped or in a folder, the page to add them sends one batch and opens its page. Fewer go one by one as before. Files that Echoes cannot read and empty ones are left out before anything is sent, and named; more than 1,000 are refused with the advice to send several batches. The page gives each batch a random reference and keeps it while the same request is tried again.
- The page of a batch lists what failed, with the reason, above everything else. Files chosen again are matched by their place in the folder, otherwise by name and size, and only when a single file of the batch has both; when it is not clear which one is meant, nothing is sent and the page asks for the folder. Three files are sent at the same time. The SHA-256 of each is worked out just before it is sent. A file that is refused with too_many_uploads goes to the end, and each of the others is tried once: one that was begun before has its space. The next round begins at once when something has arrived, otherwise after 6 seconds, then 12, up to 60.
- Interrupted batches: the first page and the page to add files ask GET /batches?unsent=true and follow the cursor to the end; files chosen anew are compared with all of these batches in the case that is chosen, again whenever another is chosen, and until that is done they cannot be sent as new. Without a case nothing is offered. Names and sizes repeat between cases, so before anything is sent the page names the case and the classification of the files, and says when it is not the one chosen there; when several batches fit, the person chooses. The page of a batch names both before it takes files, the first page names the case. Whether files are asked for again depends on counts.missing and send_again of the batch, not on the rows shown. A stopped batch with something to send offers only "Carry on" (retry with state stopped, also when it changes nothing).
- Several tabs: one tab of a browser sends a batch (Web Lock echoes-batch-<id>). The others say so and do not ask for the files; one that got them waits and sends what is left when the first is closed. Between devices the server decides: an answer with item_id, or 409 upload_complete, counts as sent; 404 for a part means that another version is being sent from elsewhere, which is said and not tried again by itself.
- Whoever comes back after the browser was closed is told on the first page and in the case that files are missing, and also when the same files are chosen on the page to add them.
- The tabs for translation, summary and facts let the person choose among all results that were made, by date (Made on). The address holds the id (version=), and links to a translation name it, so a new one or a reload does not put another in its place. One that is not the newest is called so, stands by itself, cannot be corrected, and no file is offered for it there.
- A 409 seen_changed is shown with what has changed. An out-of-date translation, summary or file is called so without saying that it was the words: it can also be the speaker, a settled word, the division or a missing line.

**Every check box and dialog**
The table is compared with the source by tests/unit/asks.test.ts: a new one has to be entered here. The third column is the English title or label ("-": it is made elsewhere), the last says what takes the word back, or why nothing has to.

| File | Kind | Words | What takes it back |
|---|---|---|---|
| pages/account.tsx | Dialog | Use an authenticator app | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/account.tsx | StepUp | Confirm with your old method | confirmed with a fresh code for exactly what the title says; it holds what was entered before |
| pages/account.tsx | Dialog | Change password | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/add.tsx | Check | Have a second model check the first | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/add.tsx | input | - | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/departments.tsx | Dialog | Add a department | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/departments.tsx | Check | Use AI in this department | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/departments.tsx | Check | Describe pictures automatically | sent only with the department settings form |
| pages/item/pictures.tsx | Dialog | - | shows a larger copy only |
| pages/item/pictures.tsx | Dialog | Correct | asks before changes are dropped, saves against the revision shown |
| pages/item/pictures.tsx | Confirm | Start a new set of reviews? | a change of set or review count requires another look |
| pages/departments.tsx | Check | Second model checks every recording | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/departments.tsx | Check | Allow people to certify their own edits | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/emergency.tsx | StepUp | Open emergency access | confirmed with a fresh code for exactly what the title says; it holds what was entered before |
| pages/glossary.tsx | Confirm | Remove this term | about one entry that does not change while it is open; the server refuses when it is gone |
| pages/glossary.tsx | Dialog | Add a term | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/integrations.tsx | Confirm | Unblock | about one entry that does not change while it is open; the server refuses when it is gone |
| pages/integrations.tsx | Confirm | Cancel this key | about one entry that does not change while it is open; the server refuses when it is gone |
| pages/integrations.tsx | Confirm | Remove access to | about one entry that does not change while it is open; the server refuses when it is gone |
| pages/integrations.tsx | Dialog | Connect a system | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/integrations.tsx | StepUp | Make a key | confirmed with a fresh code for exactly what the title says; it holds what was entered before |
| pages/integrations.tsx | Dialog | Make a key for | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/integrations.tsx | Check | - | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/integrations.tsx | Dialog | Give access to | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/integrations.tsx | Check | - | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/integrations.tsx | Confirm | Remove this notice | about one entry that does not change while it is open; the server refuses when it is gone |
| pages/integrations.tsx | Dialog | Deliveries | asks nothing |
| pages/item/details.tsx | Confirm | Lift the legal hold | the hold, the date or the title: the button waits until somebody has looked again |
| pages/item/details.tsx | Confirm | Reopen for changes | status or certificate (its id is sent): the button waits |
| pages/item/details.tsx | Dialog | Title and classification | a setting: a newer value of somebody else is taken over where this person touched nothing, and only what was touched is sent |
| pages/item/details.tsx | Dialog | Who can open this item | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/item/details.tsx | Check | Only the people named here | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/item/details.tsx | Check | - | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/item/details.tsx | Dialog | Keep until | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/item/details.tsx | Dialog | Process again | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/item/details.tsx | Check | Have a second model check the first | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/item/details.tsx | StepUp | Dispose of this item | anything in the item (Item.state is sent), or something unsaved: back to the first step, which says so; the reason stays |
| pages/item/details.tsx | Dialog | Dispose of this item | the first step of the same: see the line before |
| pages/item/evidence.tsx | Agree | old-translation | another translation, or another version of the text |
| pages/item/item.tsx | Confirm | Certify this text | the version that was read, the number of marked words, the answers to warnings, something unsaved: the tick below goes, or without marked words the button waits |
| pages/item/item.tsx | Agree | certify | the version that was read, the number of marked words, or something unsaved |
| pages/item/playerbar.tsx | Dialog | Keyboard shortcuts | asks nothing |
| pages/item/playerbar.tsx | input | - | works at once |
| pages/item/speakers.tsx | Dialog | Who is speaking? | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/item/tabs.tsx | Check | Write a first draft from the recording | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/item/warnings.tsx | Confirm | Acknowledge this warning | the warning, or what somebody said about it: the button waits |
| pages/monitoring.tsx | Confirm | The audit log failed its check | what the alert says, such as how many items were opened: the button waits |
| pages/people.tsx | Confirm | Let this group in | about one entry that does not change while it is open; the server refuses when it is gone |
| pages/people.tsx | Dialog | - | asks nothing |
| pages/people.tsx | Confirm | - | about one entry that does not change while it is open; the server refuses when it is gone |
| pages/people.tsx | Dialog | Invitation sent | asks nothing |
| pages/people.tsx | Dialog | Invite someone | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/reports.tsx | Confirm | Stop this schedule | about one entry that does not change while it is open; the server refuses when it is gone |
| pages/settings.tsx | Agree | local-ai | changing the model, name, address or network |
| pages/settings.tsx | Check | Our own network | removing the endpoint or leaving without saving |
| pages/settings.tsx | StepUp | Save text AI settings | a fresh code for the settings on the page, cleared on closing |
| pages/settings.tsx | Check | Use AI in this system | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/settings.tsx | StepUp | Save the new key | confirmed with a fresh code for exactly what the title says; it holds what was entered before |
| pages/settings.tsx | StepUp | Approve the email settings | the settings, or who changed them: the button waits until somebody has looked again |
| pages/settings.tsx | StepUp | Save email settings | confirmed with a fresh code for exactly what the title says; it holds what was entered before |
| pages/settings.tsx | Dialog | Email settings | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/settings.tsx | Check | Also email alerts to the people who can act on them | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/settings.tsx | Check | System administrators must use an authenticator app | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/settings.tsx | Check | Passwords only for marked accounts | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/settings.tsx | Check | Allow notices | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/sign.tsx | Agree | sign | name, way of signing, sentence of consent or text; the signature goes too when the name or the way changes |
| pages/statement.tsx | Confirm | Send back for changes | the version of the statement: the button waits |
| pages/statement.tsx | Dialog | Where in the recording was this said? | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/statement.tsx | Check | - | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/statement.tsx | Agree | readback | version, way of reading, language, interpreter, corrections, or a speaker who is not known any more; the sentence says all of them |
| pages/statement.tsx | Confirm | Add a further statement | the locked statement cannot change |
| pages/templates.tsx | Dialog | Change the form | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/templates.tsx | Check | Must be filled in | a choice for what comes next: sent only with the form, and the page says what it means |
| pages/workspace.tsx | Dialog | Change this case or project | a setting: a newer value of somebody else is taken over where this person touched nothing, and only what was touched is sent |
| pages/workspace.tsx | Check | Sealed | a setting: a newer value of somebody else is taken over where this person touched nothing, and only what was touched is sent; a notice says that it was changed |
| pages/workspace.tsx | Check | Closed | a setting: a newer value of somebody else is taken over where this person touched nothing, and only what was touched is sent; a notice says that it was changed |
| pages/workspaces.tsx | Dialog | New case or project | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| pages/workspaces.tsx | Check | Seal it | a choice for what comes next: sent only with the form, and the page says what it means |
| ui/changes.tsx | Dialog | - | asks nothing |
| ui/code.tsx | Dialog | - | the window of every StepUp |
| ui/device.tsx | Confirm | Delete this recording | about one entry that does not change while it is open; the server refuses when it is gone |
| ui/export.tsx | Confirm | Stop this work? | the piece of work: the button waits |
| ui/grants.tsx | Confirm | Confirm the access of | about one entry that does not change while it is open; the server refuses when it is gone |
| ui/grants.tsx | Confirm | Take back the offer | about one entry that does not change while it is open; the server refuses when it is gone |
| ui/kit.tsx | input | - | the box of Check itself |
| ui/kit.tsx | Dialog | Drop your changes? | about what stands in the window under it |
| ui/kit.tsx | Check | - | the box of Agree itself: goes, with a visible word, when what it is given in useAgreed changes |
| ui/kit.tsx | Dialog | - | the window of every Confirm |
| ui/languages.tsx | input | - | a choice for what comes next: sent only with the form, and the page says what it means |
| ui/leave.tsx | Dialog | What you typed is not saved | asked anew each time it is opened |
| ui/leave.tsx | Dialog | You are still signed in | asked anew each time it is opened |
| ui/noadmin.tsx | Confirm | Object to this | person or department: the button waits |
| ui/noadmin.tsx | Confirm | Approve the new admin | person, or who has to approve: the button waits |
| ui/restore.tsx | Confirm | Restore access for | about one entry that does not change while it is open; the server refuses when it is gone |
| ui/secret.tsx | Dialog | - | asks nothing |
| ui/sendback.tsx | Confirm | Send back for changes | version or signatures: it says that the statement changed, and cannot be sent any more |
| ui/sendback.tsx | Dialog | did not sign | not a word about something: nothing stands confirmed until it is sent; asks before what was entered is dropped |
| ui/speaker.tsx | Confirm | Who said part | see its tick |
| ui/speaker.tsx | Agree | speaker | version of the statement, question, answer, or the words of the recording |
| ui/trace.tsx | Confirm | Lock the statement | see its tick; without one the button waits |
| ui/trace.tsx | Agree | lock | version, status, signatures, or anything that is listed above it, such as another open statement |

**Nothing that was entered is dropped without a question**
- Dialog and Form (ui/kit.tsx) look at their own controls. Escape, Close, every button in .dialog-actions that sends nothing, Back and leaving the page ask first when something was typed or chosen that was not sent. A click beside a dialog does nothing. A form in a tab asks before another tab is opened.
- For what no control shows there is `held`. A button that takes over what was entered and is no submit button has data-goes. Controls that work at once stand in data-now. `asks` false is for pages where nobody is signed in.
- tests/dialogs.ts says how to get to each dialog; tests/browser/agreed.ts opens them all and tries every way out. The unit test fails when a dialog is in neither list there.

**Older files**
- Everything that can be downloaded and was made from something shows outdated and differs (section 38): the file just made, the list of earlier files, statement as PDF, evidence pack, Section 90A sheet, certificate of disposal, translated file. "Make a new one" repeats the same request. null is shown as "it was not recorded". A name in differs that the page does not know is "something else".
- Reports are as of the time that stands on them and have no mark. The activity page has no downloads.

**A file that was not found**
- The page says only that no file was found that this person may open, and that this alone does not show that it is false. It lists what else can explain it.

**Boxes in a text**
- ☐ ☑ ☒ ✓ ✗ are drawn, with a name for those who listen (ticked, not ticked, ...). The letter stays in the text, so that it is found and copied.

**Sentences with only, never, nothing, always**
- They were held against the code. Changed: what the main switch of AI stops (content to a model, not everything); that web imports send an address; that the log can be changed by nobody in Echoes, and a check is there for the database; that emergency access records the items that are opened; that an AI call names its instruction only when it uses one; that whoever has an invitation link can use it; what the search looks through (titles and original text) and that it lists 5 passages of each item.

### Sound that is missing: when the web app notices, and what a place means (takes precedence over sections 29 and 31)

- A piece of sound comes in 0.06 to 0.1 s after the clock (measured in Chromium: calm, 20 times slower, with another tab in front, for three minutes). Sound counts as lost when it is more than 1.5 s behind at the moment a piece comes in, plus a ten-thousandth of the time for clocks that drift apart, and stays so for 2 s of sound.
  Before, it was 3 s. Less than that is lost without a warning; docs/PILOT.md says so. What was called missing and comes in after all is taken back from the report before it is sent. "No sound is being stored" still comes after 3 s.
- The device cannot tell one hole from many pieces of some hundredths of a second, as a busy computer loses them. So at_ms of a stretch that is not microphone_muted is where the loss was **noticed**: all of it was lost before that, and after the last such place before it. The length is what is missing in all, about.
  The form of the report is as before. Every sentence about it says this: the web app, the exports and the two checkers of a pack.


## 38. Files that are older than what they were made from (added after the fourth audit; takes precedence over earlier sections)

**The mark**
- When the work for a file is handed out, the API keeps with the job a digest of each part that goes into the file (jobs.made_from, keyed with the key of the item, no content). For an evidence pack it is taken again when the pack is put together. Answers compare it with the parts as they are now. Nothing is made again by itself.
- Fields: outdated: bool or null, and differs: [string], the parts that have changed. null: the file is from before this was noted, so it is not known; differs is then empty.
- crates/api/tests/api/made_from.txt says for every change and every kind of file whether it gets older, and why. A test does all of it, and asks for an answer for every new route.
- Parts: transcript (its words, how they are divided, and which words in dispute are settled), speakers (who speaks, and names), particulars (title, file name, classification, workspace, department, organisation, report of the device), notices (warnings about the source and what was said about them), certification, translation (another translation exists; a summary, an extraction or a translated file is none), corrections (lines that a person corrected in a translation), statement (text, state, read-back, signatures, what was sent back, lock), evidence (number of model calls and revisions, models and hosts), disposal (whether the files are removed), and of a translation missing (it has no line for a part of the transcript, though nothing has changed). A page shows a name that it does not know as "something else".
- Transcript as docx, pdf, txt, json, srt, vtt: transcript, speakers, particulars, notices, certification; with a translation also corrections. Statement as PDF: statement, particulars, notices, and transcript as far as the places that it cites have moved. Section 90A sheet: transcript, particulars, notices, certification, evidence. Evidence pack: all but disposal. Certificate of disposal: disposal. Translated file: transcript, speakers, notices, translation, corrections.
- A pack does not get old because the audit log goes on. A statement keeps the template that it was made with, so a later change of the template makes no paper old.
- A counter stands for the words (items.words_version) and one for who speaks which part (items.speakers_version); a change of both raises both, and keeping the words in dispute raises only the first. A change that is taken back is therefore still a change. The names of speakers are compared themselves.
- People count by their account, not by its name: renaming an account makes no file old.
- Files that were made before migration 0019 are not known: it takes away the marks of 0018, which were another comparison.

**Where**
- RenditionSummary and Rendition always have both fields. For a translation, summary or extraction outdated is the same as stale, and differs holds transcript, speakers or both, what has changed since it was made, or is empty. For one from before this was noted transcript stands for either.
- A translation is stale as soon as one of its lines is, or one is missing, for whatever reason, so also when somebody has only kept the words in dispute (this takes the place of the count of the text in section 34). A line is stale when the part that it translates has another revision, or was joined to another part: one rule, the same for lists, lines, exports and packs. It does not say what was changed, so neither do the answers and papers: they name all that it can be (words, speaker, settled readings, division, a missing line) and ask the reader to compare. A summary or extraction is stale once the words or who speaks them have changed, not when words in dispute are kept.
- Job has them for an export whose file exists (Item.jobs, GET /jobs/{id}, the event job), otherwise they are left out. A report has neither: it states its period and the time it was made.
- A translated file is stale when the transcript has changed in any way, and when a line of its translation was corrected after it was made. GET /renditions/{id}/file answers 409 rendition_stale then, as for a changed transcript, and with allow_stale the name begins with OUT-OF-DATE. The other parts do not hold it back.
- An export made with allow_stale from a rendition that is stale has a name that begins with OUT-OF-DATE, and keeps it.
- What was made from an earlier pass of the transcript is not given out, in no format and also not with allow_stale: POST /items/{id}/exports and GET /renditions/{id}/file (translated files) answer 409 earlier_transcript, "This belongs to an earlier transcript. Make a new one.", and a job that was asked for before fails with that code. The same holds when the pass is not known (renditions.pass null: made before migration 0021, unless the file was read once, the text is the present one, or its lines tell). Echoes still shows it: earlier: true in RenditionSummary and Rendition, always together with stale. A page names it as earlier and does not show the certificate, or the warnings of the present pass and their answers, as if they were about it. An evidence pack holds the passes as history, each with its number, and no translation, summary or extraction. A part of the present pass that was joined to another since stands beside its line as it last was. Lines and source are matched by segment_id, never by their position.
- PATCH /segments/{id} with accept_words where nothing is in dispute changes nothing: the answer is the segment as it is, with the same revision, and no file gets older.
- POST /items/{id}/exports with rendition_id takes docx, pdf, txt, json, and of a translation srt and vtt. With statement_id, or for section90a_pdf or evidence_pack, it answers 400 invalid_request: such a paper holds no translation, and would bear a wrong name.
- GET /exports/{job_id}/file is never refused for this: an export stands for its moment. The audit entries export.download and rendition.download have differs.

**Checking a file**
- POST /verify-file also finds the stored files of reports that this person may have: type "report", item_id null, report_id (null for the others), title the name of the report, name the file name. searched: ["originals", "exports", "translated_files", "reports"].
- No match means only that none was found among those that this person may open and that still exist. A CSV or JSON of somebody else's report is built again for each download and not kept, so it is not found.

**Read-back**
- POST /statements/{id}/readback needs expected_version, and 409 version_conflict is the answer when the statement has another version. Corrections, method, interpreter and language come in the same request as confirmed; that the confirmation was given after the last of them is for the page to see to.

## 39. What the person has seen (added after the sixth audit; takes precedence over earlier sections)

**The rule**
- Whoever saves something about a thing that others can change names the state in which he saw it, both of what he changes and of what he refers to. When one of them is no longer the present one the answer is 409 and nothing is saved. A field that is missing gives 400 invalid_request.
- The values are those of the page that the person had before him. A page must not fetch newer ones by itself just before it sends: it shows what has changed and lets him look again.
- 409 seen_changed is the one code for a thing that is referred to; the message says which. What is changed itself keeps its codes: revision_conflict, version_conflict, transcript_changed.
- crates/api/tests/api/seen.txt has every route: what is referred to, the fields, the answer. A test leaves out each field, lets somebody else change the thing, and sends the old request. Every route that changes something stands there or in the list below it with the reason why it says nothing about such a thing.

**Fields**
- PATCH /renditions/{id}/segments/{segment_id}: expected_source_revision, Segment.revision of the part shown beside the line, besides expected_revision of the line. A part that is no longer in the transcript: 409 seen_changed. The audit entry rendition.edited has source_revision.
- PATCH /segments/{id}: expected_speaker_revision, needed when the speaker becomes another one: revision of that speaker in Item.speakers.
- POST /segments/{id}/merge-next: next_id and expected_next_revision, the part after it.
- PUT /items/{id}/speakers: expected_revision in each entry, from Item.speakers. It is compared for the entries that change something.
- PUT /statements/{id} and POST /statements/{id}/confirm-speaker: seen_segments {segment_id: revision}, the transcript as the page shows it; it may have more parts than are cited. Compared for blocks whose words or places change, and for the block that is confirmed. A place that was cited before and is no longer in the transcript may stay, and is then left out of seen_segments.
- POST /statements/{id}/lock and /return: expected_signatures, how many signatures of this version the person saw. return also needs expected_version.
- POST /items/{id}/certify: warnings_read [id], all acknowledged warnings in Item.warnings, whose notes he has read. Speakers, words and settled readings are in expected_transcript_version.
- POST /items/{id}/reopen: expected_certification_id, id in Item.certification.
- POST /items/{id}/dispose: expected_state, state of the Item. It is another one as soon as anything in the item has changed (text, names, translations, statements, signatures, certification, warnings, title, classification, hold, retention, restriction, who may open it). It is looked at before the code of the step-up is used.

**New in answers**
- Item.state: string, only to be sent back. Item.speakers[].revision: int; it rises with another name or role and with every new pass. Item.certification.id.

**What names nothing, and why**
- Reading back, submitting, signing and handing over name the version of the statement, which is all that they are about. A warning never changes: a new pass gives new ones (404 for the old), and one that is answered gives 409 already_acknowledged. An offer, a proposal or a group rule never changes either, another one has another id. The mail settings have changed_at. Summaries and extractions are corrected by nobody: no route does that.
- PATCH of an item, a template, a workspace and so on, and the list of who may open an item, put their own value in the place of another. The last one holds, and the log has both.

## 40. Large batches of files (version 0.3.0; takes precedence over earlier sections)

The jobs table in PostgreSQL stays the only queue. A batch is a list of files that belong together. Each file becomes an ordinary item with everything that holds for one; nothing of a batch is certified, signed or exported in one go.

### Who is next

1. What a person asked for goes first, then urgent batches, then ordinary automatic work, then the other batches, then automatic picture descriptions.
2. Within each of these the departments take turns, and within a department its people and its batches: next is the one that was served longest ago.
3. Whoever has waited 10 minutes without being served moves up one step, and another after each further 10 minutes, so nothing waits for ever.

- jobs.class: 0 asked (a single file, reading again, an export, a paper, a report, a draft, a translation that somebody asked for, also about an item of a batch), 1 urgent batch, 2 by itself (translations that follow a single file, scheduled reports), 3 batch, 4 automatic describe_pictures. A picture run requested by a person has class 0. Ordinary automatic translations of a batch keep its class. Automatic pictures keep class 4 even for an urgent batch. The same waiting credit and batch pauses apply. A worker finishes its current job before claiming another.
- jobs.lane: whose turn it is, the batch for classes 1 and 3 and its automatic pictures in class 4, otherwise the person who asked. "Served" is the start of a job (jobs.started_at), counted for each lane in its class, and for a department over all classes. In a lane the job goes first that has been ready longest (run_after).
- There is no setting for this. A job that is tried again keeps its class and lane.
- Claiming stays one short transaction with FOR UPDATE SKIP LOCKED. Workers choose one after the other, under one lock (pg_advisory_xact_lock 22), so that two that ask at the same moment serve two lanes; what a job needs is gathered after that, outside the lock. It looks at the lanes, not at the jobs, so what counts is how many people and batches wait and hardly how many jobs. docs/DEVELOPMENT.md has the measured times.
- The queue's oldest wait (GET /system/health queue.oldest_wait_s, the dashboards, the alert queue_stalled, /metrics) is from now on the longest time for which a lane with work that could start was not served. A batch of which files keep starting is not stuck, however long its last file waits. Batches that wait (below) do not count.

### Several workers

- ECHOES_WORKERS=N in .env, or docker compose up -d --scale worker=N until the next up. Bare metal: echoes-worker@NAME.service beside echoes-worker.service; they start and stop with it. Nothing has to be told to the API.
- Workers may share ECHOES_WORK_DIR. The folder of each job is locked by the worker that uses it. Folders whose worker is gone are removed by any other one, at its start and every 5 minutes, also while it works on a job, because files of a killed worker must not lie about. The sign of life is ECHOES_WORK_DIR/alive-ID, one for each worker.
- The id of a worker is ECHOES_WORKER_ID, or else the name of its machine or container, so it is the same after a restart.
- **ECHOES_GOOGLE_PARALLEL** (API, default 4, 1 to 64): calls to Google at the same time, for all workers together. ECHOES_TRANSCRIBE_PARALLEL (worker) stays: how many parts of one recording a worker sends at once. A call waits for its place in the API, in the order in which calls came, for at most 2 minutes; then the answer is 503 model_busy with Retry-After, and an attempt that ends so does not count. The body of the call is read only when it has its place, so that memory does not grow with the number of workers.
- When Google answers 429, no call of any worker is sent until the time that Google named has passed, or 15 seconds when it named none.
- A worker that is stopped in order says so in its last claim ({worker_id, kinds: [], stopping: true}, answer 204) and is forgotten. When the API is already gone, as in every update, it leaves a note gone-<worker_id> in the work folder, and the next worker with this folder says it for it. The alert worker_missing is critical when no worker is connected, as before, and a warning when one of several has been silent for 3 minutes without having said so; the warning ends when it is back, or after a day.

### Tables (migration 0022)

- batches: id, department_id, workspace_id, name_sealed, reference_digest?, request_digest, urgent, created_by, key_id?, created_at, finished_at?, stopped_at?. Name sealed with the department's key; the digests are keyed with it.
- batch_files: id, batch_id, department_id, n (from 1, in the order of the list), size, kind, mime, classification, client_sha256?, language_hints, item_id?, detail_sealed ({filename, title, reference}). Sealed with the department's key until the file has arrived, then with the key of its item, so a disposal takes these names with it. The name and reference of a batch are not disposed of with its items, like the names of cases: do not put names of persons there.
- uploads.batch_file_id?. A unique index (uploads_one_for_a_file) allows one upload for a file until its bytes have been put together and checked, so a file never gets two items, however many send it. jobs.class, jobs.lane, and jobs.department_or_nil, worked out from department_id for the indexes.
- Row-level security as for every table with rows of departments. **The state of a file is stored nowhere**: it is read from its item and the last job that reads it.

### States of a file

| State | When |
|---|---|
| missing | it has not arrived whole |
| received | it has arrived and waits for its turn, or is being checked or tried again |
| working | a worker is reading it |
| ready | it has been read: item needs_review or certified |
| failed | item failed. send_again: true when the file did not arrive as it was sent (hash_mismatch, upload_damaged), so that trying again needs the file |
| stopped | it was stopped before it was read, or had not arrived when the batch was stopped |
| disposed | its item was disposed of |

A batch is finished when no file is missing, received or working. finished_at is set within 15 seconds after that, together with the webhook, and is null again as soon as files are tried again or one arrives, also one that arrives after a stop. stopped_at stays until somebody lets the batch carry on; what arrives before that is stopped.

### Routes

| Route | Who | API key |
|---|---|---|
| POST /batches NewBatch -> Batch | operator of the workspace | items:write |
| GET /batches?workspace_id=&department_id=&unsent=&cursor=&limit= -> {items: [Batch], next} | viewer, newest first | items:read |
| GET /batches/{id} -> Batch | viewer | items:read |
| PATCH /batches/{id} {name?, urgent?} -> Batch | operator; urgent needs a workspace admin, because it goes before the work of others | no |
| GET /batches/{id}/files?state=&cursor=&limit= -> {items: [BatchFile], next} | viewer, in the order of the list; limit 100, at most 1000 | items:read |
| GET /batches/{id}/files.csv | viewer; the same list, whole, in UTF-8 with BOM | items:read |
| POST /batches/{id}/files/{file_id}/upload {sha256?} -> Upload or UploadDone | whoever made the batch | items:write |
| POST /batches/{id}/stop -> BatchDone | operator | no |
| POST /batches/{id}/retry {state: "failed" or "stopped"} -> BatchDone | operator | no |

- NewBatch = {workspace_id, name (1 to 200), reference?, classification, language_hints?: [..], options?: as in POST /uploads, files: [{filename, size, title?, classification?, language_hints?, reference?, sha256?}]}. What a file leaves out comes from the batch, the title from the file name. reference (at most 200): what the sender calls it. For a file the web app puts the path in the folder there.
- **Sending it again**: reference of the batch is optional and is the sender's own number for it, unique for the person or service account in that workspace for good. The same request with the same reference answers with the batch that exists; another request with it: 409 batch_conflict. A sender that wants to be safe against a lost answer always gives one, for example a random UUID that it keeps. Idempotency-Key is not used here.
- Everything in the list is checked before anything is stored. An error names the file by its number, never by its name: error {code, message: "File 12: ...", file: 12}. An empty file is 400 invalid_request, a type that Echoes does not read 400 unsupported_type, a file that is too large 413 too_large.
- Batch = {id, workspace_id, department_id, name, urgent, created_by: Person, created_at, finished_at|null, stopped_at|null, files: int, size: int, counts: {missing, received, working, ready, failed, stopped, disposed}, send_again: int, cost_usd: number, estimate_usd: number|null, waits: {reason: "cost_cap"|"provider", until: time}|null, can_send: bool, my_role}. can_send: I made it. send_again: how many of the failed ones need the file again.
  - unsent=true gives the batches that I made and that still have a file which only I can send: missing, stopped before it arrived, or failed with send_again. Finished and stopped ones are among them.
  - cost_usd: all model calls about the items of the batch. estimate_usd: what the batch may come to in all, by the cost per byte of what has been read so far, for recordings and for other files apart; null while there is no read file of a sort that is still to come. It is rough, and a page says so.
- BatchFile = {id, n, state, item_id|null, hidden: bool, filename|null, title|null, reference|null, size, kind, classification, language_hints, sha256|null (as given), error: {code, message}|null, stage|null, progress|null, send_again: bool}. hidden: the item is for named people only and I am not one of them; then item_id, filename, title, reference and error are null. title is the present title of the item.
- **Sending a file**: POST .../upload gives the upload of this file, with state, id, part_size and received as in section 14. When there is an unfinished one it is that one, so whoever comes back after days asks for each missing file and sends the parts that are not in received. Parts go to PUT /uploads/{id}/parts/{n}. **With the last part the upload completes itself**: the answer then is UploadDone with item_id. POST /uploads/{id}/complete does no harm. A file that has arrived answers UploadDone.
  sha256 is for a sender that did not know it when it announced the batch; it is checked at the end like one in the list. When the unfinished upload has another one or none, its parts are dropped and a new one begins, because the file has changed; whoever still sends the earlier one gets 404 not_found for its next part and does not begin again by itself. Several senders of the same file share one upload: when one has sent the last part, the others get UploadDone too. When the list has one, another one is refused with 400 hash_mismatch.
  A file in state failed with send_again: true is sent the same way: a new upload begins, and with its last part the file has a new item and is received again. The failed item stays in the case.
  A small file so takes two requests. 409 batch_stopped when the batch was stopped. These uploads do not count towards the 5 unfinished ones of a person, or interrupted files would keep the others of their batch from being sent. The other limits hold: 48 hours, and the unfinished bytes of a department (409 too_many_uploads).
  Choosing the same files again: compare name (or reference) and size with the files in state missing, and send those only.
- BatchDone = {changed: int, send_again: int, not_allowed: int, batch: Batch}. changed: files that were stopped or are waiting again. send_again: failed ones that need the file. not_allowed: items that I may not change.
- stop: files that wait become stopped, missing ones too; what a worker is reading goes on. A file that was on its way is kept and then stopped. retry with "stopped" takes this back, for missing files as well, and lifts the stop also when no file is stopped any more (changed: 0). What happens later counts: a stop while files are just being tried again holds for the rest of them.
- urgent holds for what has not begun as well as for what is still to arrive.
- GET /items takes batch_id=, together with its other filters.
- ItemSummary and the live event item have batch_id: uuid|null. There is no event of its own for a batch: a page reads the batch again, at most every few seconds, when an item with its batch_id changes.

### Limits

| Limit | Answer |
|---|---|
| 1,000 files in a batch, at least one | 400 invalid_request |
| ECHOES_MAX_UPLOAD_MB for each file | 413 too_large, with its number |
| free space for all files of the list together | 507 storage_full, before anything is sent |
| 50 unfinished batches for each person or service account | 409 too_many_batches |
| 300 requests a minute for each API key, as before | 429 rate_limited with Retry-After |

**Costs and the provider.** Paid batch jobs wait when the department reaches its daily cost limit, until the next day or until the limit is raised. Local jobs continue. A provider pause longer than a minute holds jobs for that provider. Affected batch jobs already under way go back into the queue without counting as an attempt. Individual paid calls are refused at the limit. One exception: a file that has used up the whole limit of a day by itself fails with policy_denied, or it would do so every day.

### Log and webhook

- Audit, in the log of the department, object batch: batch.created {workspace_id, files, size}, batch.changed {name?: "changed", urgent?: [before, after]}, batch.stopped {files}, batch.retried {state, files, send_again}, batch.finished {counts} (by the system), batch.view (the list of files, once in five minutes), batch.list_downloaded. upload.started, item.created and upload.expired have batch_id. For each file item.*, job.retried and job.cancelled are entered as for a single one. Never a name, title or reference.
- Webhook event **batch.finished**: {batch_id, department_id, counts}. It comes again when files were tried again, or arrived after a stop, and the batch is finished again. The last one counts.

### tools/echoes-import

A ready script (Python, standard library only) that sends a folder: tools/echoes-import FOLDER --server URL --workspace ID --classification public|internal|confidential|highly-confidential. The service key (scopes items:read and items:write) comes from ECHOES_API_KEY or --key-file, never from the command line. It keeps the numbers of its batches in a state file outside the folder, makes several batches when there are more than 1,000 files, and may be interrupted and started again at any time: what has arrived is not sent again. A file goes out only while its size and its time (in nanoseconds) are those that were announced, looked at before and after each reading; a changed one goes into a batch of its own. A folder or file that cannot be read is named, counts as not sent and ends the script with 1; the rest is sent. A batch that was stopped in Echoes, also while it is being sent, is named and ends the script with 1; the other batches go on. What is announced is sent before the next batch is announced. When Echoes takes no more batches (too_many_batches), the script says how many files wait and ends with 1; the next run goes on with them. Every run asks about each batch again until Echoes has checked all of its files.

The state file belongs to one folder, one server and one workspace and says so (since version 0.3.1). With another of these the script sends nothing, says what the file belongs to and what to do, and ends with 3. A state file of 0.3.0 says none of this: before anything is sent, the script asks Echoes for the workspace of every batch in it, and ends with 3 when it is another one or a batch is not found. Its folder cannot be checked; the script says so and writes down the present one. Another classification than that of an announced batch also ends with 3 while files of that batch have not all arrived and been checked. After that it holds for new files only, and the script says so.

## 41. The documentation in the app (version 0.3.0)

- GET /docs = {items: [{id, title, audience}]} and GET /docs/{id} = {id, title, audience, text}. text is the file as Markdown, in English. The ids: pilot (docs/PILOT.md), operation (docs/OPERATIONS.md), developers (docs/DEVELOPMENT.md), contract (this file). Another id is 404 not_found.
- For every person who is signed in, whatever their access; 401 without a session, 403 handed_over while the device is with a witness, and no API key opens them. Reading them is not in the audit log: they hold nothing about the installation.
- The texts are built into the program, so they need no network and always belong to the version that runs. They are not in the files of the web app, which anybody can load without signing in; a test looks for them there. The image and the installation without Docker both build from the repository, and .dockerignore lets exactly these files through.
- Not served: any other file of the repository.
- The web app shows them at /docs and /docs/{id}, with ?at=<heading> for a place in the text. One link for everybody stands in the menu directly above the name, with an icon of its own, and stays in sight however long the menu is and however low the screen; a second one is at the top of the settings of the system. The app makes elements of the text itself, never HTML; a link to a file that is not served is plain text.
- A new document needs its line in crates/api/src/routes/docs.rs, in the Dockerfile, in .dockerignore, in web/src/lib/markdown.ts and web/src/pages/docs.tsx, and in the stand-in. What these files use of Markdown is what the app can show: headings, paragraphs, lists, tables, code, bold and links. A test reads all of them and fails when a sign is left over.

## 42. Pictures (0.4.0)

- describe_picture version 1 takes {mime,image_base64,language} through the OCR broker. Only the clean picture and language reach the model. Output {kind,title,description} has nonblank title and description for content, both empty for decoration and text_only. Limits are 120 and 1500 characters.
- Ingest with a nonblank picture and no words succeeds with zero segments and serious no_words_found. A refusal still takes precedence. No words and no picture is no_text.
- The separate describe_pictures job opens the source in the sandbox again. It reports places, tiny count, original SHA-256 (null for PDF renders), clean PNG or JPEG, size and one outcome per picture. Blank, repeated, page scans with 200 letters or digits, linked, unreadable and over-limit pictures need no call. Ordinary limits are 100 and 200 for PDF. The finder determines page_scan and over_limit before drawing. These entries have places and reasons with null clean hash, size and blob. An embedded image can have an original stream hash. Inventory applies EXIF orientation independently of OCR. A failed call leaves a reason, never its error text.
- Departments get describe_pictures true and picture_language en even when the saved settings are older. The languages are en and ms. Settings omitted by an older client keep their stored values. After each successful ingest_document or ingest_web the API queues describe_pictures when enabled. If an earlier run is in progress the new job waits its turn. No recording jobs. Manual runs are independent of the automatic switch. The ordinary AI policy, cost limit, call register and store false apply.
- The job context gives the source blob, its SHA-256, MIME type and filename, language, page_counts (letters and digits of machine readings by PDF page) and, for a single picture, index, places and clean_sha256 if available. The sandbox opens the source again using the document readers. Pictures in a captured HTML file are local only. An external link is never followed. Only the first frame of a moving picture is considered. No title, file name, case, page counts or surrounding text goes to the model.
- Job result {tiny, pictures}, each with index, places, original_sha256, width, height, blob_id, outcome, reason, model_call_id and, when described, title and description. The clean copy is a picture blob. For a single embedded PDF image the original hash is of its encoded image stream. A drawing, composite or whole page render has no separate original hash. On a refused or failed request the worker can send input_sha256 to match the call register without returning error text. The API takes the clean hash from the blob. Repeated uses share an entry. An uploaded still image has no page text test. Outcomes are described, decoration, text_only, blank and not_described. The last gives ai_off, policy, over_limit, unreadable_format, linked_only, repeated, page_scan or failed.
- Successful model answers are cached under the item key in picture_answers for the job and exact input hash. A retry can reuse a committed answer. A response lost before that commit can cost another call. Publishing deletes the cache. Failed attempts publish no partial set. A failed picture job makes no change to the item or its warnings. Live job events give progress.
- GET /items/{id}/pictures gives the latest completed set, including an empty one, tiny count, unreviewed count, automatic setting and running flag. Each entry has revisions in ascending order with state, by, at, reason, title and description. The machine has null by and reason. An undescribed entry has an empty list. Only the item view exposes these histories. GET /pictures/{id}/image gives the PNG or JPEG, private and no-store, nosniff. Both require viewer access and use the transcript read scope and view throttle. The ordinary department, classification, restriction, hold, emergency access and disposal rules apply.
- POST /items/{id}/describe-pictures and POST /pictures/{id}/describe return job_id. Both take Idempotency-Key. Concurrent runs give 409 pictures_running. A single request must match the latest set, source SHA-256, index, places and any existing clean SHA-256. The worker draws just that entry, including on demand for page_scan and over_limit. The published set keeps that copy. Every other picture keeps all revisions, resealed under fresh row ids with original author and time. pictures.completed reports the number of human revisions in reviews_carried. A full run starts a fresh set of reviews. The page asks for confirmation with the number of existing reviews before starting it. Earlier sets remain in history.
- PATCH /pictures/{id} takes expected_revision and state confirmed, corrected or rejected. A correction gives title and description, optionally reason. Rejection requires reason. A stale revision or set gives 409 revision_conflict. All three writes need operator access like a segment correction and refuse API keys. They can happen after certification because the transcript does not change.
- picture_sets, pictures and picture_revisions are append only. Revision 1 of a description is the machine answer. Every review adds a revision with author and time. Titles, descriptions, places and reasons are sealed to the item and row. The audit records ids, state and counts only. The pictures mark under section 34 covers item.json picture_history, a SHA-256 commitment to all set, picture and revision rows including sealed fields. The commitment uses a sorted list of explicitly named fields in fixed order, times as epoch seconds and byte strings in hex. Columns from later migrations have no effect. Both offline checkers compare the commitment with the audit log. verify-audit recomputes it from the database and reads the clean blobs of live items. Disposal destroys the keys and files.
- Descriptions never enter the transcript, search, translations, summaries, extracted facts, statement drafts, transcript files or certified hash. The certify dialog gives the unchecked count of a completed set or states that the pictures have never been described, are being described or could not be loaded. None of these stops certification. No words allows an empty transcript, including PDF, Word, text and JSON. Subtitles need times. Renditions and AI drafts require words.
- An evidence pack with a set includes pictures.pdf, pictures.json and available copies under pictures/. Each entry names its places, hashes, outcome and reason. Confirmed and corrected text gives the reviewer and time. A correction also shows the machine reading. Rejected text is withheld, with the reviewer and time still shown. Unreviewed text is withheld. The first page counts the unreviewed descriptions. The manifest moment.pictures records whether a set exists and whether a run was under way. Without a set there are no picture files. An active run is excluded from the paper's call count by job id, with calls still in the register. A set change during rendering makes the pack try again under the existing snapshot rule.

## 43. Translation choices (0.4.0)

- The web app offers ms, en, zh and ta first. Other (Lain-lain) contains id, vi, th, tl, hi, bn, ne, my, ur, ar, ja, ko, zh-Hant, fr, de, es, pt, it, nl, ru, uk, pl, cs, ro, hu, el, tr, sv, da, no and fi, sorted by the displayed name in the page language. tl and fil both mean Filipino. Old yue translations remain readable. zh-Hant means Traditional Chinese.
- Also translate into keeps up to eight selected languages visible and removable. Into offers one target. The other language choices, including speech hints, read-back, statements, summaries and pictures, are unchanged. Only options.translate_to carries the extra upload choices.
- The English advice reads “Echoes was tested most with Malay, English, Mandarin and Tamil. Have a speaker of this language check the translation.” The Malay text reads “Echoes paling banyak diuji dengan bahasa Melayu, Inggeris, Mandarin dan Tamil. Minta penutur bahasa ini menyemak terjemahan.”
- Translation lines in Arabic and Urdu read from the right in the page, PDF and Word. The target controls Word language tags. Plain text and subtitles retain Unicode in logical order. Section 36 comparisons also recognise local day-month-year forms in French, German, Spanish, Portuguese, Russian and Turkish, decimal commas and grouped thousands, and 24-hour times. A changed amount still raises a warning.
- Section 38 still applies to every target. A correction belongs to the language and source revision it was made against. Search still covers titles and the original transcript. File names and the OUT-OF-DATE rule are unchanged.

## 44. Masking text (0.5.0)

- The private pii service takes POST /find with a Bearer secret and texts containing id, text and optional language. It returns version and texts with id and spans. Each span gives start and exclusive end in Unicode code points, kind, score and rule. GET /healthz and /readyz give version, queue and last duration in seconds after a sample passes. One model runs with four waiting places. Limits are 1 MiB, 1024 texts, 64000 characters and 90 seconds.
- Names, MyKad, passports, phones, email addresses, accounts including cards and plates are candidates. Sound, scans and pictures go directly to the model, as does the vocabulary accompanying sound. Organisation names, places, dates, times and amounts are outside the default rules. Detection can miss values.
- Department setting mask_before_ai defaults to true. After the policy gate, the broker checks translation, summary, extraction and statement draft strings, including the glossary. It keeps ids, language and style. The service is not asked for refused calls or when masking is off. A missing service, timeout, oversize request or malformed answer stops the call with 503 protection_unavailable.
- Item codes are append-only in item_masks under forced department row security. The item key seals each spelling and kind and supplies a derived lookup key. Destroying that key makes them unreadable. Literal codes get their own replacements. An unknown code invalidates an answer. A translation line whose code counts differ from its source is omitted for the ordinary missing-line retry. Restoration is local and uses a glossary translation where applicable.
- POST /departments/{id}/mask-rules requires a department admin. An empty object reads the rules. Supply rules with always and patterns mapping words and Rust regular expressions to kinds and never listing exceptions. At most 200 words, 20 patterns, 512 bytes each and 256 KiB per compiled pattern. A sample previews without saving. Otherwise the rules are sealed to the department and the log records counts and a keyed fingerprint.
- POST /items/{id}/masks requires operator access, a session and expected_version of the transcript. Optional rendition_id includes a current translation. A new value with kind asks to mask it, without kind to leave it visible. Both changes require the returned version. The response gives enabled, version, values with counts and preview. A version conflict gives 409.
- POST /items/{id}/exports takes redacted true, mask_version from the review and optionally kinds. Only PDF, DOCX, TXT, JSON, SRT and VTT transcripts with or without a current translation qualify. A new check is made before rendering. Only the reviewed lines, times and the number of hidden values go to the redacted renderer. It gives a bilingual warning and no certificate. A redacted copy may still reveal identities.
- The masking object on a model call records whether protection ran and, if so, counts, finder version and a department rule fingerprint. The request digest covers the bytes sent. The call mark includes the object when present. Earlier calls without it keep their prior mark. The list of spellings is excluded from packs.
- No database connection or department lock is held during detection. Before sending, the broker rechecks policy and spending, compares the outgoing strings including glossary entries with the examined strings, and applies current rules and spellings under the item lock. Review and redacted exports also check the text again after detection.
- The service keeps at most 20,000 span lists in memory, indexed by HMAC-SHA-256 of the text with a random process key. It evicts the least recently used first. It keeps no text in this cache.
- We wrote and used the 350 lines in `pii/tests/speech.txt` during development. Each language group has 30 lines with one name and 40 ordinary lines without private information. A correct hit requires both boundaries and the kind to match. A partial match counts as a miss and an extra span. Any span on an ordinary line counts as a change. Real recordings are harder.

| Language | Exact names / 30 | Extra spans on name lines | Ordinary lines changed / 40 |
|---|---|---|---|
| Malay | 30 | 0 | 2 |
| English | 30 | 0 | 0 |
| Chinese | 28 | 0 | 0 |
| Tamil | 29 | 0 | 0 |
| Mixed | 30 | 0 | 0 |

The separate regression set in `pii/tests/examples.jsonl` uses repeated sentence patterns. Each group also has four plain controls. Each numeric or address column below has ten labelled examples per language. No extra pattern hits occurred. There are no labelled passport, plate or non-card account examples in this set.

| Language | Exact names / 40 | Extra name spans | MyKad | Phone | Email | Card |
|---|---|---|---|---|---|---|
| Malay | 40 | 0 | 10 | 10 | 10 | 10 |
| English | 40 | 0 | 10 | 10 | 10 | 10 |
| Chinese | 40 | 0 | 10 | 10 | 10 | 10 |
| Tamil | 39 | 1 | 10 | 10 | 10 | 10 |
| Mixed | 35 | 3 | 10 | 10 | 10 | 10 |

**Masking check boxes**

| File | Kind | Words | What clears it |
|---|---|---|---|
| pages/departments.tsx | Check | Mask names and numbers before sending text to AI | Closing the settings or loading the department again |
| ui/masks.tsx | Check | - | Closing the item details or a new transcript version |

## 45. Search

- search_summaries holds one derived Bloom filter per live item. Format 1 seals it with the item key and binds the generation and transcript_version. It is outside records, marks and evidence. Size rounds up in 256 byte steps to 256 KiB. Seven probes and ten bits per distinct piece target about one false positive in a hundred before the cap. Saturation costs time only.
- Pieces are all adjacent pairs and triples of Unicode scalar values within each current original line and the title. NFKC, lowercase, single spaces, straight quotes and ordinary hyphens are used throughout. Invisible spacing controls and soft hyphens drop out. Corrections can add bits until half are set. Missing, unreadable or stale filters require a scan. Idle background work fills gaps. Platform health shows missing items and counts failed builds and damaged filters since startup.
- POST /search keeps its scope, access checks and size-only audit. It uses one read snapshot, newest first across all accessible live items. Each item must contain every space-separated piece, in any order and on any lines or in the title. Double quotes keep a phrase together on one line. Only the stored text confirms a hit. Titles and current original lines alone count.
- Exact substring hits come first. With fewer than five exact passages or title hits, similar items follow, with similar true. An unquoted word of four to seven letters allows one insertion, deletion or substitution anywhere, longer words two. Tamil vowel signs and other marks belong to the word and count separately after normalization. Han characters require exact pieces. At most five passages per item and fifty hits in all. truncated signals a limit and unsearched counts accessible items left at the eight second cutoff.
- In the browser MiniSearch loads on demand. Cases, case item titles, people and loaded glossary terms use local filters. Find in a transcript counts matching lines, including the displayed translation and lines outside the visible window. Enter and Shift+Enter move forward and back without seeking the player. Escape closes find. Exact pieces come before word prefixes and spelling suggestions. Intl.Segmenter separates words where available. The fallback keeps Tamil marks and uses overlapping Han pairs. These indexes live only in the mounted page.

## 46. Text AI (0.6.0)

- Google remains the default for every job and the only option for speech, second readings, OCR and picture description. The API alone contacts the model. Text jobs can run without a Google key.
- GET /settings/ai additionally gives platform administrators endpoints. PATCH /settings/ai with endpoints replaces the list and requires platform admin and step_up. Each entry has a unique name, url (origin only), model, local, confirmed (default false), usd_per_million (positive for outside), purposes and an optional write-only api_key. Omit to retain at the same name and origin, send an empty string to clear. has_key and revision are server-managed. A purpose occurs at most once across the list. Only translate (including translate_file), summary, extract (job extraction) and statement_draft are allowed.
- POST /settings/ai/test?endpoint=name runs GET /v1/models and POST /v1/chat/completions with synthetic input for each assigned purpose. No query keeps the Google key test. GET /me includes text_ai with name, local, confirmed and purposes. GET /system/health includes endpoints with name, ok and last_call_at. The Google status refers only to Google or its stand-in.
- settings.text_ai stores metadata and a separately sealed map of keys. jobs.endpoint is the public snapshot at enqueue, null for Google including older jobs. Manual retries take the current assignment. Automatic retries keep the snapshot. Check the assignment and revision at every call and after masking. On a change refuse the job, never substitute a provider. The installation and department switches cover all providers. Each department has max_ai_classification for outside AI including Google and max_local_ai_classification for its own network, both default internal. Apply the same gate to glossary terms. Restricted local content also requires confirmed. Only Google has the free-tier gate.
- Own network requires the exact host in ECHOES_LOCAL_AI_HOSTS and private addresses outside Echoes services. Only those hosts may use HTTP. Outside requires public HTTPS. Resolve and check all addresses again for each call, pin the connection, disable redirects and proxies. Mask text before building messages. Use the registered prompt and response_format json_schema. Require finish_reason stop, no refusal and a matching JSON answer. Keep the translation worker's missing-line retries.
- Register openai_local or openai_outside with the actual origin in host and the configured model. Hash the exact body bytes, including the empty body for models. Policy refusals have no request hash because nothing was sent. Tests have no department or job. Count local calls at zero cost. Charge outside calls in USD for combined prompt and completion tokens, estimating from body size when usage is absent. Google and all outside endpoints share one daily department cap. Local calls are exempt. Concurrent places and back-off are independent per origin. A batch reports a wait only when all queued destinations are paused.
