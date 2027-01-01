-- Whose turn it is in the queue, see CONTRACT section 40. What waits during the update is served as before: as asked by people.
ALTER TABLE jobs ADD COLUMN class smallint NOT NULL DEFAULT 0 CHECK (class BETWEEN 0 AND 3),
  ADD COLUMN lane uuid NOT NULL DEFAULT '00000000-0000-0000-0000-000000000000',
  -- A column and not an expression in the indexes, because row-level security keeps PostgreSQL from looking for one in an index.
  ADD COLUMN department_or_nil uuid NOT NULL GENERATED ALWAYS AS (coalesce(department_id, '00000000-0000-0000-0000-000000000000'::uuid)) STORED;
DROP INDEX jobs_queue;
-- The lanes that have work, and the job in each that has been ready longest.
CREATE INDEX jobs_queue ON jobs (class, department_or_nil, lane, kind, run_after) WHERE status = 'queued';
CREATE INDEX jobs_running ON jobs (lease_until) WHERE status = 'running';
-- When a lane and a department were served last.
CREATE INDEX jobs_served ON jobs (class, department_or_nil, lane, started_at) WHERE started_at IS NOT NULL;
CREATE INDEX jobs_served_department ON jobs (department_or_nil, started_at) WHERE started_at IS NOT NULL;

CREATE TABLE batches (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  workspace_id uuid NOT NULL,
  name_sealed bytea NOT NULL,
  -- The sender's own number for it, and what was asked for with it, as digests under the key of the department.
  reference_digest text,
  request_digest text NOT NULL,
  options jsonb NOT NULL,
  urgent boolean NOT NULL DEFAULT false,
  created_by uuid NOT NULL REFERENCES users,
  key_id uuid,
  created_at timestamptz NOT NULL DEFAULT now(),
  finished_at timestamptz,
  stopped_at timestamptz,
  UNIQUE (id, department_id),
  FOREIGN KEY (workspace_id, department_id) REFERENCES workspaces (id, department_id)
);
CREATE UNIQUE INDEX batches_reference ON batches (created_by, workspace_id, reference_digest);
CREATE INDEX batches_list ON batches (workspace_id, created_at DESC, id DESC);
CREATE INDEX batches_unfinished ON batches (created_by) WHERE finished_at IS NULL;

CREATE TABLE batch_files (
  id uuid PRIMARY KEY,
  batch_id uuid NOT NULL,
  department_id uuid NOT NULL,
  n int NOT NULL CHECK (n > 0),
  size bigint NOT NULL CHECK (size > 0),
  kind text NOT NULL,
  mime text NOT NULL,
  classification text NOT NULL,
  client_sha256 text,
  language_hints text[] NOT NULL DEFAULT '{}',
  item_id uuid UNIQUE,
  -- Under the key of the department until the file has arrived, then under the key of its item.
  detail_sealed bytea NOT NULL,
  UNIQUE (batch_id, n),
  FOREIGN KEY (batch_id, department_id) REFERENCES batches (id, department_id),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
ALTER TABLE uploads ADD COLUMN batch_file_id uuid REFERENCES batch_files;
CREATE INDEX uploads_batch_file ON uploads (batch_file_id) WHERE batch_file_id IS NOT NULL;
-- However many send the same file at once, one upload is on its way, until its file has been put together and checked. Only
-- when that finds it damaged may another follow, so a file never gets two items.
CREATE UNIQUE INDEX uploads_one_for_a_file ON uploads (batch_file_id) WHERE status <> 'done';

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['batches', 'batch_files'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY department ON %I USING (department_id = ANY ((SELECT app_departments())::uuid[])) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]))', t);
  END LOOP;
END $$;
GRANT SELECT, INSERT ON batches, batch_files TO echoes_app;
GRANT UPDATE (name_sealed, urgent, finished_at, stopped_at) ON batches TO echoes_app;
GRANT UPDATE (item_id, detail_sealed) ON batch_files TO echoes_app;
