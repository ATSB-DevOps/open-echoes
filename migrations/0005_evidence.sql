-- Evidence rules of CONTRACT section 18.
-- The tables below are under forced row-level security, which binds this role too, so existing rows are only visible with every department named.
SELECT set_config('app.platform', 'on', true), set_config('app.departments', coalesce((SELECT string_agg(id::text, ',') FROM departments), ''), true);

-- The end of each audit chain

ALTER TABLE audit_checkpoints ADD COLUMN number bigint, ADD COLUMN entries bigint, ADD COLUMN prev_hash text;
-- The furthest each chain ever got. Written with every entry and never lowered, so a chain that lost its end is shorter than its mark.
CREATE TABLE audit_marks (
  chain uuid PRIMARY KEY,
  department_id uuid REFERENCES departments,
  entries bigint NOT NULL,
  head_hash text NOT NULL,
  checkpoints bigint NOT NULL DEFAULT 0,
  -- Set for good when an entry was added to a chain that had lost its end.
  problem text,
  CHECK (chain = coalesce(department_id, '00000000-0000-0000-0000-000000000000'))
);
INSERT INTO audit_marks (chain, department_id, entries, head_hash, checkpoints)
  SELECT DISTINCT ON (chain) chain, department_id, seq, entry_hash, (SELECT count(*) FROM audit_checkpoints c WHERE c.chain = a.chain) FROM audit_log a ORDER BY chain, seq DESC;
CREATE FUNCTION guard_mark() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN
  IF NEW.chain <> OLD.chain OR NEW.entries < OLD.entries OR NEW.checkpoints < OLD.checkpoints OR (OLD.problem IS NOT NULL AND NEW.problem IS DISTINCT FROM OLD.problem) THEN
    RAISE EXCEPTION 'audit marks only move forward' USING ERRCODE = 'EC001';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER forward_only BEFORE UPDATE ON audit_marks FOR EACH ROW EXECUTE FUNCTION guard_mark();
CREATE TRIGGER append_only BEFORE DELETE ON audit_marks FOR EACH ROW EXECUTE FUNCTION forbid_change();
CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON audit_marks FOR EACH STATEMENT EXECUTE FUNCTION forbid_change();

-- Certificates

-- transcript_version rises with every change a certificate covers; text_version only with those that make a translation out of date.
ALTER TABLE items ADD COLUMN text_version int NOT NULL DEFAULT 0;
UPDATE items SET text_version = transcript_version;
CREATE TABLE certifications (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  generation int NOT NULL,
  transcript_version int NOT NULL,
  -- Null only for certificates from before this table.
  transcript_sha256 text,
  self_certified boolean NOT NULL,
  note_sealed bytea,
  certified_by uuid NOT NULL REFERENCES users,
  certified_at timestamptz NOT NULL DEFAULT now(),
  reopened_by uuid REFERENCES users,
  reopened_at timestamptz,
  reopen_reason text,
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE UNIQUE INDEX certifications_open ON certifications (item_id) WHERE reopened_at IS NULL;
INSERT INTO certifications (id, department_id, item_id, generation, transcript_version, self_certified, certified_by, certified_at)
  SELECT gen_random_uuid(), department_id, id, generation, transcript_version, false, certified_by, certified_at FROM items WHERE certified_at IS NOT NULL AND certified_by IS NOT NULL;
CREATE FUNCTION guard_certification() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN
  IF OLD.reopened_at IS NOT NULL OR NEW.reopened_at IS NULL OR NEW.reopened_by IS NULL
     OR (to_jsonb(NEW) - 'reopened_by' - 'reopened_at' - 'reopen_reason') <> (to_jsonb(OLD) - 'reopened_by' - 'reopened_at' - 'reopen_reason') THEN
    RAISE EXCEPTION 'certifications is append-only' USING ERRCODE = 'EC001';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER close_once BEFORE UPDATE ON certifications FOR EACH ROW EXECUTE FUNCTION guard_certification();
CREATE TRIGGER append_only BEFORE DELETE ON certifications FOR EACH ROW EXECUTE FUNCTION forbid_change();
CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON certifications FOR EACH STATEMENT EXECUTE FUNCTION forbid_change();

-- What people changed

CREATE TABLE speaker_changes (
  n bigint GENERATED ALWAYS AS IDENTITY,
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  generation int NOT NULL,
  label text NOT NULL,
  name_sealed bytea,
  role text,
  author_id uuid NOT NULL REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX speaker_changes_item ON speaker_changes (item_id, n);
-- Revision 1 of a translated line is the model's, in rendition_segments. People's revisions start at 2.
ALTER TABLE rendition_segments ADD COLUMN revision int NOT NULL DEFAULT 1;
CREATE TABLE rendition_line_revisions (
  rendition_id uuid NOT NULL,
  segment_id uuid NOT NULL,
  revision int NOT NULL CHECK (revision > 1),
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  text_sealed bytea NOT NULL,
  author_id uuid REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (rendition_id, segment_id, revision),
  FOREIGN KEY (rendition_id, segment_id) REFERENCES rendition_segments (rendition_id, segment_id),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
-- Which words of which machine segments a segment holds now, as [segment id, from, to]; null means its own. No content.
ALTER TABLE segments ADD COLUMN machine_ranges jsonb;
-- Words that differ between the machine's first text and the text as it is now.
ALTER TABLE segments ADD COLUMN corrected_words int NOT NULL DEFAULT 0;
UPDATE segments s SET corrected_words = coalesce((SELECT sum(words_changed) FROM segment_revisions r WHERE r.segment_id = s.id), 0) WHERE edited;

-- Statements

ALTER TABLE statements ADD COLUMN submitted_sha256 text, ADD COLUMN lock_document_sealed bytea;

-- The register of model calls: one row before a call is sent, a second one with what came of it.

ALTER TABLE model_calls ADD COLUMN request_sha256 text, ADD COLUMN cost_estimated boolean NOT NULL DEFAULT false;
ALTER TABLE model_calls DROP CONSTRAINT model_calls_status_check;
ALTER TABLE model_calls ADD CONSTRAINT model_calls_status_check CHECK (status IN ('ok', 'error', 'refused', 'sent'));
CREATE TABLE model_call_outcomes (
  call_id uuid PRIMARY KEY REFERENCES model_calls,
  department_id uuid REFERENCES departments,
  status text NOT NULL CHECK (status IN ('ok', 'error')),
  output_sha256 text,
  input_tokens bigint,
  output_tokens bigint,
  cost_usd double precision,
  cost_estimated boolean NOT NULL,
  latency_ms bigint,
  attempts int NOT NULL,
  error_code text,
  created_at timestamptz NOT NULL DEFAULT now()
);
-- Both rows as one. A call without an outcome keeps the status "sent" and its estimated cost.
CREATE VIEW model_call_log WITH (security_invoker = true) AS
  SELECT m.id, m.department_id, m.item_id, m.job_id, m.purpose, m.provider, m.host, m.model, m.prompt_id, m.prompt_version, m.prompt_sha256,
    m.input_sha256, m.request_sha256, coalesce(o.output_sha256, m.output_sha256) AS output_sha256, coalesce(o.input_tokens, m.input_tokens) AS input_tokens,
    coalesce(o.output_tokens, m.output_tokens) AS output_tokens, m.audio_ms, coalesce(o.cost_usd, m.cost_usd) AS cost_usd,
    coalesce(o.cost_estimated, m.cost_estimated) AS cost_estimated, coalesce(o.latency_ms, m.latency_ms) AS latency_ms, coalesce(o.attempts, m.attempts) AS attempts,
    coalesce(o.status, m.status) AS status, coalesce(o.error_code, m.error_code) AS error_code, m.policy_decision, m.policy_reason, m.classification,
    m.requested_by, m.created_at, o.created_at AS finished_at
  FROM model_calls m LEFT JOIN model_call_outcomes o ON o.call_id = m.id;
ALTER TABLE glossary_terms ADD COLUMN classification text NOT NULL DEFAULT 'internal' CHECK (classification IN ('public', 'internal', 'confidential', 'restricted'));

-- Jobs: what an item was like when an evidence pack was begun, and which revision of each segment a translation was made from.
ALTER TABLE jobs ADD COLUMN snapshot jsonb;
-- Files whose rows are gone and that must still be removed from the disk. A crash leaves the row, and the next run removes the file.
CREATE TABLE blob_purges (
  blob_id uuid PRIMARY KEY,
  created_at timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE uploads ADD COLUMN join_attempts int NOT NULL DEFAULT 0, ADD COLUMN join_after timestamptz NOT NULL DEFAULT now();

-- Access that waits for a department after an administrator reset the account.
CREATE TABLE access_suspensions (
  id uuid PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users,
  department_id uuid NOT NULL REFERENCES departments,
  reason text NOT NULL CHECK (reason IN ('password_reset', 'mfa_reset')),
  reset_by uuid NOT NULL REFERENCES users,
  reset_at timestamptz NOT NULL DEFAULT now(),
  restored_by uuid REFERENCES users,
  restored_at timestamptz,
  CHECK ((restored_at IS NULL) = (restored_by IS NULL))
);
CREATE UNIQUE INDEX access_suspensions_open ON access_suspensions (user_id, department_id, reset_by) WHERE restored_at IS NULL;

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['certifications', 'speaker_changes', 'rendition_line_revisions'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY department ON %I USING (department_id = ANY ((SELECT app_departments())::uuid[])) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]))', t);
  END LOOP;
  FOREACH t IN ARRAY ARRAY['audit_marks', 'model_call_outcomes'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY department ON %I USING (department_id = ANY ((SELECT app_departments())::uuid[]) OR (department_id IS NULL AND (SELECT app_platform()))) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]) OR (department_id IS NULL AND (SELECT app_platform())))', t);
  END LOOP;
  FOREACH t IN ARRAY ARRAY['speaker_changes', 'rendition_line_revisions', 'model_call_outcomes'] LOOP
    EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON %I FOR EACH ROW EXECUTE FUNCTION forbid_change()', t);
    EXECUTE format('CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON %I FOR EACH STATEMENT EXECUTE FUNCTION forbid_change()', t);
  END LOOP;
END $$;
GRANT SELECT, INSERT ON certifications, speaker_changes, rendition_line_revisions, model_call_outcomes, audit_marks, access_suspensions TO echoes_app;
GRANT UPDATE (reopened_by, reopened_at, reopen_reason) ON certifications TO echoes_app;
GRANT UPDATE (entries, head_hash, checkpoints, problem) ON audit_marks TO echoes_app;
GRANT UPDATE (reason, reset_at, restored_by, restored_at) ON access_suspensions TO echoes_app;
GRANT SELECT, INSERT, DELETE ON blob_purges TO echoes_app;
GRANT SELECT ON model_call_log TO echoes_app;
