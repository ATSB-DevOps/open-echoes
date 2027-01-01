-- Marks that went, speakers named under a statement, reports of recorders that came with an earlier upload, addresses
-- that a sign-in service has not confirmed. See CONTRACT section 31.

-- Who gave a speaker to words of an unknown speaker while an unlocked statement rested on them. Whoever did has worked
-- on that statement. Labels only, never a name.
CREATE TABLE statement_speaker_namings (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  statement_id uuid NOT NULL REFERENCES statements,
  version int NOT NULL,
  segment_id uuid NOT NULL REFERENCES segments,
  block_ids text[] NOT NULL,
  speaker text NOT NULL,
  named_by uuid NOT NULL REFERENCES users,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX statement_speaker_namings_statement ON statement_speaker_namings (statement_id, created_at);

-- One row for every report of an interruption, from the moment an upload begins. It outlives an upload that was given up.
-- Numbers and hashes only: the digest is keyed with the department's key.
CREATE TABLE capture_reports (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL REFERENCES departments,
  upload_id uuid UNIQUE,
  whole_sha256 text,
  first_part_sha256 text,
  digest text NOT NULL,
  missing int NOT NULL,
  missing_ms bigint NOT NULL,
  ended_by_itself boolean NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX capture_reports_whole ON capture_reports (department_id, whole_sha256);
CREATE INDEX capture_reports_first ON capture_reports (department_id, first_part_sha256);
-- What the log says about the report, so that giving up an upload can say it too. Codes and counts only.
ALTER TABLE uploads ADD COLUMN capture_log jsonb;

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['statement_speaker_namings', 'capture_reports'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY department ON %I USING (department_id = ANY ((SELECT app_departments())::uuid[])) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]))', t);
  END LOOP;
END $$;
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON statement_speaker_namings FOR EACH ROW EXECUTE FUNCTION forbid_change();
CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON statement_speaker_namings FOR EACH STATEMENT EXECUTE FUNCTION forbid_change();
CREATE TRIGGER locked BEFORE INSERT ON statement_speaker_namings FOR EACH ROW EXECUTE FUNCTION guard_statement_child();
GRANT SELECT, INSERT ON statement_speaker_namings, capture_reports TO echoes_app;
-- The hash of the first part is known only when that part has arrived.
GRANT UPDATE (whole_sha256, first_part_sha256) ON capture_reports TO echoes_app;

-- A warning that no job raised stays for good, and an acknowledgement is not taken back.
CREATE POLICY keep_source ON item_warnings AS RESTRICTIVE FOR DELETE USING (job_id IS NOT NULL);
CREATE POLICY stay_acknowledged ON item_warnings AS RESTRICTIVE FOR UPDATE USING (true) WITH CHECK (acknowledged_at IS NOT NULL);

-- Whether somebody has shown that the address of an account is theirs: an invitation that was accepted, a password that
-- was set through the mailbox, or a sign-in service that says it checked. Accounts that only single sign-on ever opened
-- have to show it at their next sign-in.
ALTER TABLE users ADD COLUMN email_unverified boolean NOT NULL DEFAULT false;
UPDATE users SET email_unverified = true WHERE oidc_subject IS NOT NULL AND password_hash IS NULL AND kind = 'person';
-- A sign-in that also joins the account to the sign-in service once its second step has been passed.
-- The groups wait with it: before that step nobody gets anything from them.
ALTER TABLE auth_tickets ADD COLUMN link_issuer text, ADD COLUMN link_subject text, ADD COLUMN link_groups text[],
  ADD CHECK (num_nulls(link_issuer, link_subject, link_groups) IN (0, 3));
