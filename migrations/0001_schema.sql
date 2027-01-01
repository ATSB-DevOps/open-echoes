-- Echoes schema. Applied by the API at start as role echoes_owner.
-- The roles echoes_owner and echoes_app are created by the deployment, never here.

GRANT USAGE ON SCHEMA public TO echoes_app;

-- Row-level security context, set locally in every transaction by the API.
CREATE FUNCTION app_departments() RETURNS uuid[] LANGUAGE sql STABLE PARALLEL SAFE AS
$$ SELECT coalesce(string_to_array(nullif(current_setting('app.departments', true), ''), ',')::uuid[], '{}'::uuid[]) $$;
CREATE FUNCTION app_platform() RETURNS boolean LANGUAGE sql STABLE PARALLEL SAFE AS
$$ SELECT coalesce(current_setting('app.platform', true), '') = 'on' $$;

CREATE FUNCTION forbid_change() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN RAISE EXCEPTION '% is append-only', TG_TABLE_NAME USING ERRCODE = 'EC001'; END $$;

-- People, sessions and access (no department content; no row-level security)

CREATE TABLE settings (
  key text PRIMARY KEY,
  value jsonb,
  sealed bytea,
  updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE users (
  id uuid PRIMARY KEY,
  kind text NOT NULL DEFAULT 'person' CHECK (kind IN ('person', 'service')),
  email text NOT NULL,
  display_name text NOT NULL,
  description text NOT NULL DEFAULT '',
  password_hash text,
  mfa_method text NOT NULL DEFAULT 'email' CHECK (mfa_method IN ('email', 'totp')),
  totp_sealed bytea,
  totp_pending_sealed bytea,
  totp_last_step bigint NOT NULL DEFAULT 0,
  local_allowed boolean NOT NULL DEFAULT false,
  locale text NOT NULL DEFAULT 'en' CHECK (locale IN ('en', 'ms')),
  oidc_issuer text,
  oidc_subject text,
  disabled boolean NOT NULL DEFAULT false,
  created_at timestamptz NOT NULL DEFAULT now(),
  last_sign_in_at timestamptz,
  UNIQUE (oidc_issuer, oidc_subject)
);
CREATE UNIQUE INDEX users_email ON users (lower(email));

CREATE TABLE sessions (
  id uuid PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  token_hash bytea NOT NULL UNIQUE,
  sso boolean NOT NULL DEFAULT false,
  ip text NOT NULL,
  user_agent text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  last_seen_at timestamptz NOT NULL DEFAULT now(),
  expires_at timestamptz NOT NULL,
  revoked_at timestamptz
);
CREATE INDEX sessions_user ON sessions (user_id);

-- A started sign-in or step-up: what is proved so far, and the code that must follow.
CREATE TABLE auth_tickets (
  token_hash bytea PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  purpose text NOT NULL CHECK (purpose IN ('sign_in', 'step_up')),
  method text NOT NULL CHECK (method IN ('email', 'totp', 'enrol_totp')),
  session_id uuid REFERENCES sessions ON DELETE CASCADE,
  enrol_sealed bytea,
  code_hash bytea,
  code_expires_at timestamptz,
  last_sent_at timestamptz,
  sso boolean NOT NULL DEFAULT false,
  attempts int NOT NULL DEFAULT 0,
  expires_at timestamptz NOT NULL
);
-- Failed passwords, counted by address whether or not the account exists, so that a lock tells nothing.
CREATE TABLE sign_in_failures (
  email_hash bytea PRIMARY KEY,
  failures int NOT NULL,
  locked_until timestamptz,
  updated_at timestamptz NOT NULL DEFAULT now()
);
-- Invitation and password reset links.
CREATE TABLE user_links (
  token_hash bytea PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  kind text NOT NULL CHECK (kind IN ('invite', 'reset')),
  created_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  expires_at timestamptz NOT NULL,
  used_at timestamptz
);
-- Outgoing mail. Address and text are sealed, and removed once the message is sent or given up.
CREATE TABLE mail_outbox (
  id uuid PRIMARY KEY,
  user_id uuid REFERENCES users ON DELETE CASCADE,
  kind text NOT NULL,
  sealed bytea,
  status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'sent', 'failed', 'expired')),
  attempts int NOT NULL DEFAULT 0,
  next_attempt_at timestamptz NOT NULL DEFAULT now(),
  expires_at timestamptz NOT NULL,
  provider_message_id text,
  error text,
  created_at timestamptz NOT NULL DEFAULT now(),
  finished_at timestamptz
);
CREATE INDEX mail_outbox_due ON mail_outbox (next_attempt_at) WHERE status = 'pending';
CREATE TABLE oidc_flows (
  state_hash bytea PRIMARY KEY,
  binding_hash bytea NOT NULL,
  nonce text NOT NULL,
  verifier text NOT NULL,
  expires_at timestamptz NOT NULL
);

CREATE TABLE departments (
  id uuid PRIMARY KEY,
  name text NOT NULL,
  wrapped_dek bytea NOT NULL,
  settings jsonb NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX departments_name ON departments (lower(name));

CREATE TABLE grants (
  id uuid PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  scope text NOT NULL CHECK (scope IN ('platform', 'department', 'workspace')),
  department_id uuid REFERENCES departments,
  workspace_id uuid,
  role text NOT NULL CHECK (role IN ('viewer', 'operator', 'admin')),
  source text NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'oidc')),
  created_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  CHECK ((scope = 'platform' AND department_id IS NULL AND workspace_id IS NULL)
      OR (scope = 'department' AND department_id IS NOT NULL AND workspace_id IS NULL)
      OR (scope = 'workspace' AND department_id IS NOT NULL AND workspace_id IS NOT NULL))
);
CREATE UNIQUE INDEX grants_once ON grants (user_id, scope, coalesce(workspace_id, department_id, '00000000-0000-0000-0000-000000000000'), source);

CREATE TABLE oidc_group_rules (
  id uuid PRIMARY KEY,
  group_name text NOT NULL,
  scope text NOT NULL CHECK (scope IN ('platform', 'department', 'workspace')),
  department_id uuid REFERENCES departments,
  workspace_id uuid,
  role text NOT NULL CHECK (role IN ('viewer', 'operator', 'admin'))
);

CREATE TABLE break_glass (
  id uuid PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users,
  department_id uuid NOT NULL REFERENCES departments,
  reason text NOT NULL CHECK (length(reason) >= 20),
  started_at timestamptz NOT NULL DEFAULT now(),
  expires_at timestamptz NOT NULL CHECK (expires_at <= started_at + interval '61 minutes'),
  ended_at timestamptz
);

CREATE TABLE service_keys (
  id uuid PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  name text NOT NULL,
  prefix text NOT NULL,
  key_hash bytea NOT NULL UNIQUE,
  scopes text[] NOT NULL,
  allowed_cidrs text[] NOT NULL DEFAULT '{}',
  created_at timestamptz NOT NULL DEFAULT now(),
  expires_at timestamptz NOT NULL,
  last_used_at timestamptz,
  revoked_at timestamptz
);
CREATE TABLE idempotency_keys (
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  route text NOT NULL,
  key text NOT NULL,
  request_hash text NOT NULL,
  object_id uuid NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (user_id, route, key)
);
CREATE TABLE worker_heartbeats (
  worker_id text PRIMARY KEY,
  last_seen timestamptz NOT NULL DEFAULT now(),
  job_kind text,
  job_id uuid
);

-- Department data (row-level security on every table below)

CREATE TABLE workspaces (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL REFERENCES departments,
  name_sealed bytea NOT NULL,
  kind text NOT NULL CHECK (kind IN ('project', 'case')),
  reference_sealed bytea,
  sealed boolean NOT NULL DEFAULT false,
  closed boolean NOT NULL DEFAULT false,
  created_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (id, department_id)
);
ALTER TABLE grants ADD FOREIGN KEY (workspace_id, department_id) REFERENCES workspaces (id, department_id);
ALTER TABLE oidc_group_rules ADD FOREIGN KEY (workspace_id, department_id) REFERENCES workspaces (id, department_id);

CREATE TABLE items (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  workspace_id uuid NOT NULL,
  kind text NOT NULL CHECK (kind IN ('audio', 'video', 'document', 'image', 'web')),
  wrapped_key bytea,
  title_sealed bytea,
  filename_sealed bytea,
  url_sealed bytea,
  waveform_sealed bytea,
  mime text NOT NULL,
  size bigint NOT NULL,
  sha256 text NOT NULL,
  source text NOT NULL,
  classification text NOT NULL CHECK (classification IN ('public', 'internal', 'confidential', 'restricted')),
  status text NOT NULL CHECK (status IN ('uploaded', 'processing', 'needs_review', 'certified', 'failed', 'disposed')),
  options jsonb NOT NULL,
  language_hints text[] NOT NULL DEFAULT '{}',
  languages_detected text[] NOT NULL DEFAULT '{}',
  duration_ms bigint,
  original_blob_id uuid NOT NULL,
  playback_blob_id uuid,
  generation int NOT NULL DEFAULT 0,
  transcript_version int NOT NULL DEFAULT 0,
  restricted boolean NOT NULL DEFAULT false,
  legal_hold boolean NOT NULL DEFAULT false,
  retention_until timestamptz,
  error_code text,
  error_message text,
  created_by uuid NOT NULL REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  ready_at timestamptz,
  last_edited_by uuid REFERENCES users,
  certified_at timestamptz,
  certified_by uuid REFERENCES users,
  certify_note_sealed bytea,
  disposed_at timestamptz,
  UNIQUE (id, department_id),
  FOREIGN KEY (workspace_id, department_id) REFERENCES workspaces (id, department_id),
  CHECK (status <> 'disposed' OR (wrapped_key IS NULL AND title_sealed IS NULL AND filename_sealed IS NULL))
);
CREATE INDEX items_workspace ON items (workspace_id, created_at DESC, id DESC);
CREATE INDEX items_department ON items (department_id, created_at DESC, id DESC);

CREATE TABLE blobs (
  id uuid PRIMARY KEY,
  department_id uuid REFERENCES departments,
  item_id uuid,
  job_id uuid,
  kind text NOT NULL,
  wrapped_key bytea,
  name_sealed bytea,
  mime text NOT NULL,
  size bigint NOT NULL,
  sha256 text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  deleted_at timestamptz,
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX blobs_sha ON blobs (sha256);
CREATE INDEX blobs_item ON blobs (item_id);

-- Uploads in parts. Parts are encrypted blobs; they are joined into the item's original after the upload is complete.
CREATE TABLE uploads (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  workspace_id uuid NOT NULL,
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  key_id uuid,
  size bigint NOT NULL CHECK (size > 0),
  part_size bigint NOT NULL CHECK (part_size > 0),
  detail_sealed bytea NOT NULL,
  kind text NOT NULL,
  mime text NOT NULL,
  classification text NOT NULL,
  source text NOT NULL,
  language_hints text[] NOT NULL DEFAULT '{}',
  options jsonb NOT NULL,
  client_sha256 text,
  status text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'joining', 'done')),
  item_id uuid,
  created_at timestamptz NOT NULL DEFAULT now(),
  expires_at timestamptz NOT NULL,
  FOREIGN KEY (workspace_id, department_id) REFERENCES workspaces (id, department_id)
);
CREATE INDEX uploads_expiry ON uploads (expires_at);
CREATE TABLE upload_parts (
  upload_id uuid NOT NULL REFERENCES uploads ON DELETE CASCADE,
  n int NOT NULL,
  department_id uuid NOT NULL,
  blob_id uuid NOT NULL REFERENCES blobs,
  sha256 text NOT NULL,
  PRIMARY KEY (upload_id, n)
);

CREATE TABLE item_acl (
  item_id uuid NOT NULL,
  department_id uuid NOT NULL,
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  PRIMARY KEY (item_id, user_id),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE TABLE speakers (
  item_id uuid NOT NULL,
  department_id uuid NOT NULL,
  label text NOT NULL,
  name_sealed bytea,
  role text CHECK (role IN ('officer', 'witness', 'interpreter', 'other')),
  PRIMARY KEY (item_id, label),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);

CREATE TABLE jobs (
  id uuid PRIMARY KEY,
  department_id uuid REFERENCES departments,
  item_id uuid,
  target_id uuid,
  kind text NOT NULL,
  params jsonb NOT NULL DEFAULT '{}',
  status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'done', 'failed', 'cancelled')),
  stage text,
  progress real NOT NULL DEFAULT 0,
  attempt int NOT NULL DEFAULT 0,
  cancel_requested boolean NOT NULL DEFAULT false,
  run_after timestamptz NOT NULL DEFAULT now(),
  lease_until timestamptz,
  token_hash bytea UNIQUE,
  worker_id text,
  source_version int,
  result_blob_id uuid REFERENCES blobs,
  error_code text,
  error_message text,
  requested_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  started_at timestamptz,
  finished_at timestamptz,
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX jobs_queue ON jobs (created_at) WHERE status IN ('queued', 'running');
CREATE INDEX jobs_item ON jobs (item_id, created_at DESC);

CREATE TABLE model_calls (
  id uuid PRIMARY KEY,
  department_id uuid REFERENCES departments,
  item_id uuid,
  job_id uuid,
  purpose text NOT NULL,
  provider text NOT NULL,
  host text NOT NULL,
  model text NOT NULL,
  prompt_id text,
  prompt_version text,
  prompt_sha256 text,
  input_sha256 text NOT NULL,
  output_sha256 text,
  input_tokens bigint,
  output_tokens bigint,
  audio_ms bigint,
  cost_usd double precision,
  latency_ms bigint,
  attempts int NOT NULL DEFAULT 0,
  status text NOT NULL CHECK (status IN ('ok', 'error', 'refused')),
  error_code text,
  policy_decision text NOT NULL CHECK (policy_decision IN ('allowed', 'denied')),
  policy_reason text,
  classification text,
  requested_by uuid,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX model_calls_department ON model_calls (department_id, created_at DESC);
CREATE INDEX model_calls_job ON model_calls (job_id);
CREATE INDEX model_calls_item ON model_calls (item_id);

CREATE TABLE segments (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  generation int NOT NULL,
  idx int NOT NULL,
  start_ms bigint,
  end_ms bigint,
  speaker text,
  language text,
  locator text,
  revision int NOT NULL DEFAULT 1,
  edited boolean NOT NULL DEFAULT false,
  flags text[] NOT NULL DEFAULT '{}',
  word_count int NOT NULL DEFAULT 0,
  disputed_words int NOT NULL DEFAULT 0,
  -- What the machine first wrote; later edits do not change these, so quality can be measured.
  machine_words int NOT NULL DEFAULT 0,
  machine_disputed int NOT NULL DEFAULT 0,
  merged_into uuid REFERENCES segments,
  derived_from uuid REFERENCES segments,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX segments_item ON segments (item_id, generation, idx);

CREATE TABLE segment_revisions (
  segment_id uuid NOT NULL REFERENCES segments,
  revision int NOT NULL,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  text_sealed bytea NOT NULL,
  words_sealed bytea NOT NULL,
  speaker text,
  source text NOT NULL CHECK (source IN ('machine', 'human')),
  action text NOT NULL CHECK (action IN ('created', 'edited', 'split', 'merged', 'accepted')),
  author_id uuid REFERENCES users,
  reason_sealed bytea,
  model_call_id uuid REFERENCES model_calls,
  second_model_call_id uuid REFERENCES model_calls,
  words_changed int NOT NULL DEFAULT 0,
  created_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (segment_id, revision),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX segment_revisions_item ON segment_revisions (item_id);

CREATE TABLE renditions (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  kind text NOT NULL CHECK (kind IN ('translation', 'summary', 'extraction', 'translated_file')),
  language text NOT NULL,
  status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'done', 'failed', 'cancelled')),
  source_version int NOT NULL DEFAULT 0,
  content_sealed bytea,
  blob_id uuid REFERENCES blobs,
  model text,
  model_call_ids uuid[] NOT NULL DEFAULT '{}',
  error_code text,
  error_message text,
  created_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (id, department_id),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX renditions_item ON renditions (item_id, created_at DESC);
CREATE TABLE rendition_segments (
  rendition_id uuid NOT NULL REFERENCES renditions,
  segment_id uuid NOT NULL REFERENCES segments,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  machine_sealed bytea,
  text_sealed bytea,
  edited boolean NOT NULL DEFAULT false,
  edited_by uuid REFERENCES users,
  edited_at timestamptz,
  source_revision int NOT NULL,
  model_call_id uuid REFERENCES model_calls,
  PRIMARY KEY (rendition_id, segment_id),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);

CREATE TABLE templates (
  id uuid PRIMARY KEY,
  department_id uuid REFERENCES departments,
  name text NOT NULL,
  language text NOT NULL,
  style text NOT NULL CHECK (style IN ('qa', 'narrative')),
  header_fields jsonb NOT NULL,
  opening text NOT NULL,
  closing text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE statements (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  template_id uuid NOT NULL REFERENCES templates,
  template jsonb NOT NULL,
  language text NOT NULL,
  status text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'in_review', 'read_back', 'signed', 'locked')),
  version int NOT NULL DEFAULT 1,
  returned_reason_sealed bytea,
  supplementary_to uuid REFERENCES statements,
  created_by uuid NOT NULL REFERENCES users,
  last_edited_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  locked_at timestamptz,
  locked_by uuid REFERENCES users,
  sha256 text,
  lock_signature text,
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX statements_item ON statements (item_id);
CREATE TABLE statement_versions (
  statement_id uuid NOT NULL REFERENCES statements,
  version int NOT NULL,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  content_sealed bytea NOT NULL,
  sha256 text NOT NULL,
  source text NOT NULL CHECK (source IN ('machine', 'human')),
  author_id uuid REFERENCES users,
  reason_sealed bytea,
  model_call_ids uuid[] NOT NULL DEFAULT '{}',
  created_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (statement_id, version),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE TABLE readbacks (
  id uuid PRIMARY KEY,
  statement_id uuid NOT NULL REFERENCES statements,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  version int NOT NULL,
  language text NOT NULL,
  method text NOT NULL CHECK (method IN ('officer_read', 'interpreter', 'self_read')),
  detail_sealed bytea NOT NULL,
  recorded_by uuid NOT NULL REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE TABLE signatures (
  id uuid PRIMARY KEY,
  statement_id uuid NOT NULL REFERENCES statements,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  version int NOT NULL,
  content_sha256 text NOT NULL,
  signer_role text NOT NULL CHECK (signer_role IN ('witness', 'officer', 'interpreter')),
  method text NOT NULL CHECK (method IN ('drawn', 'thumbprint')),
  detail_sealed bytea NOT NULL,
  recorded_by uuid NOT NULL REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);

CREATE TABLE disposals (
  item_id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  certificate text NOT NULL,
  signature text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);

CREATE TABLE glossary_terms (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL REFERENCES departments,
  language text NOT NULL,
  term_sealed bytea NOT NULL,
  translations_sealed bytea NOT NULL,
  note_sealed bytea,
  created_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE webhooks (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL REFERENCES departments,
  url text NOT NULL,
  secret_sealed bytea NOT NULL,
  events text[] NOT NULL,
  created_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  deleted_at timestamptz
);
CREATE TABLE webhook_deliveries (
  id uuid PRIMARY KEY,
  webhook_id uuid NOT NULL REFERENCES webhooks,
  department_id uuid NOT NULL,
  event text NOT NULL,
  payload text NOT NULL,
  attempt int NOT NULL DEFAULT 0,
  status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'ok', 'failed')),
  status_code int,
  error text,
  next_attempt_at timestamptz NOT NULL DEFAULT now(),
  created_at timestamptz NOT NULL DEFAULT now(),
  finished_at timestamptz
);
CREATE INDEX webhook_deliveries_due ON webhook_deliveries (next_attempt_at) WHERE status = 'pending';

CREATE TABLE report_schedules (
  id uuid PRIMARY KEY,
  department_id uuid REFERENCES departments,
  workspace_id uuid,
  kind text NOT NULL,
  cadence text NOT NULL CHECK (cadence IN ('weekly', 'monthly')),
  format text NOT NULL,
  next_run_at timestamptz NOT NULL,
  created_by uuid NOT NULL REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE report_runs (
  id uuid PRIMARY KEY,
  department_id uuid REFERENCES departments,
  workspace_id uuid,
  kind text NOT NULL,
  format text NOT NULL,
  period_from timestamptz NOT NULL,
  period_to timestamptz NOT NULL,
  job_id uuid REFERENCES jobs,
  blob_id uuid REFERENCES blobs,
  schedule_id uuid,
  run_by uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE alerts (
  id uuid PRIMARY KEY,
  department_id uuid REFERENCES departments,
  kind text NOT NULL,
  dedupe text NOT NULL,
  severity text NOT NULL CHECK (severity IN ('warning', 'critical')),
  message text NOT NULL,
  raised_at timestamptz NOT NULL DEFAULT now(),
  resolved_at timestamptz,
  acknowledged_at timestamptz,
  acknowledged_by uuid REFERENCES users,
  note text
);
CREATE UNIQUE INDEX alerts_open ON alerts (dedupe) WHERE resolved_at IS NULL;

CREATE TABLE system_events (
  id uuid PRIMARY KEY,
  created_at timestamptz NOT NULL DEFAULT now(),
  level text NOT NULL CHECK (level IN ('info', 'warn', 'error')),
  component text NOT NULL,
  event text NOT NULL,
  ids jsonb NOT NULL DEFAULT '{}',
  message text NOT NULL
);
CREATE INDEX system_events_time ON system_events (created_at DESC, id DESC);

-- Audit. chain is the department id, or the nil uuid for the platform chain.

CREATE TABLE audit_log (
  chain uuid NOT NULL,
  seq bigint NOT NULL,
  department_id uuid REFERENCES departments,
  actor text NOT NULL,
  action text NOT NULL,
  object_type text,
  object_id text,
  detail text NOT NULL,
  at_ms bigint NOT NULL,
  request_id text,
  body_hash text NOT NULL,
  prev_hash text NOT NULL,
  entry_hash text NOT NULL,
  PRIMARY KEY (chain, seq),
  CHECK (chain = coalesce(department_id, '00000000-0000-0000-0000-000000000000'))
);
CREATE INDEX audit_object ON audit_log (object_id);
CREATE INDEX audit_time ON audit_log (chain, at_ms);

CREATE TABLE audit_checkpoints (
  id uuid PRIMARY KEY,
  chain uuid NOT NULL,
  department_id uuid REFERENCES departments,
  seq bigint NOT NULL,
  entry_hash text NOT NULL,
  at_ms bigint NOT NULL,
  signature text NOT NULL,
  key_fingerprint text NOT NULL,
  CHECK (chain = coalesce(department_id, '00000000-0000-0000-0000-000000000000'))
);
CREATE INDEX audit_checkpoints_chain ON audit_checkpoints (chain, seq);
