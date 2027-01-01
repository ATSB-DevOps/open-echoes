-- Things that went wrong with a source without stopping the job. A reviewer must see and settle the serious ones.
CREATE TABLE item_warnings (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL,
  item_id uuid NOT NULL,
  -- Set when the warning is about a translated file, not about the item itself.
  rendition_id uuid REFERENCES renditions,
  job_id uuid REFERENCES jobs,
  idx int NOT NULL,
  code text NOT NULL,
  serious boolean NOT NULL,
  -- Numbers, page and track indexes only. Never content.
  params jsonb NOT NULL DEFAULT '{}',
  acknowledged_by uuid REFERENCES users,
  acknowledged_at timestamptz,
  note_sealed bytea,
  created_at timestamptz NOT NULL DEFAULT now(),
  CHECK ((acknowledged_at IS NULL) = (acknowledged_by IS NULL)),
  FOREIGN KEY (item_id, department_id) REFERENCES items (id, department_id)
);
CREATE INDEX item_warnings_item ON item_warnings (item_id, idx);

ALTER TABLE item_warnings ENABLE ROW LEVEL SECURITY;
ALTER TABLE item_warnings FORCE ROW LEVEL SECURITY;
CREATE POLICY department ON item_warnings USING (department_id = ANY ((SELECT app_departments())::uuid[]))
  WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]));
-- What the worker reported cannot be rewritten, only acknowledged, or replaced by a new pass.
GRANT SELECT, INSERT, DELETE ON item_warnings TO echoes_app;
GRANT UPDATE (acknowledged_by, acknowledged_at, note_sealed) ON item_warnings TO echoes_app;

ALTER TABLE worker_heartbeats ADD COLUMN capabilities jsonb NOT NULL DEFAULT '{}';
