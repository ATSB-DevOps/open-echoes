CREATE TABLE picture_sets (
    id uuid PRIMARY KEY,
    department_id uuid NOT NULL REFERENCES departments,
    item_id uuid NOT NULL REFERENCES items,
    finished_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    tiny integer NOT NULL CHECK(tiny >= 0)
);
CREATE INDEX picture_sets_item ON picture_sets(item_id, finished_at DESC);
CREATE TABLE pictures (
    id uuid PRIMARY KEY,
    department_id uuid NOT NULL REFERENCES departments,
    item_id uuid NOT NULL REFERENCES items,
    set_id uuid NOT NULL REFERENCES picture_sets,
    idx integer NOT NULL,
    blob_id uuid REFERENCES blobs,
    detail_sealed bytea NOT NULL,
    UNIQUE(set_id, idx)
);
CREATE TABLE picture_revisions (
    id uuid PRIMARY KEY,
    department_id uuid NOT NULL REFERENCES departments,
    picture_id uuid NOT NULL REFERENCES pictures,
    revision integer NOT NULL,
    author uuid REFERENCES users,
    made_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    detail_sealed bytea NOT NULL,
    UNIQUE(picture_id, revision)
);
CREATE UNIQUE INDEX one_picture_job ON jobs(item_id) WHERE kind='describe_pictures' AND status='running';
DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['picture_sets','pictures','picture_revisions'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON %I FOR EACH ROW EXECUTE FUNCTION forbid_change()', t);
    EXECUTE format('CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON %I FOR EACH STATEMENT EXECUTE FUNCTION forbid_change()', t);
    EXECUTE format('CREATE POLICY department ON %I USING (department_id = ANY ((SELECT app_departments())::uuid[])) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]))', t);
  END LOOP;
END $$;
GRANT SELECT, INSERT ON picture_sets, pictures, picture_revisions TO echoes_app;

-- A successful answer survives a lost lease. It is only reusable within the same job.
CREATE TABLE picture_answers (
    department_id uuid NOT NULL REFERENCES departments,
    job_id uuid NOT NULL REFERENCES jobs,
    input_hash text NOT NULL,
    answer_sealed bytea NOT NULL,
    PRIMARY KEY(job_id,input_hash)
);
ALTER TABLE picture_answers ENABLE ROW LEVEL SECURITY;
ALTER TABLE picture_answers FORCE ROW LEVEL SECURITY;
CREATE POLICY department ON picture_answers USING (department_id = ANY ((SELECT app_departments())::uuid[])) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]));
GRANT SELECT, INSERT, DELETE ON picture_answers TO echoes_app;

ALTER TABLE jobs DROP CONSTRAINT jobs_class_check,
    ADD CONSTRAINT jobs_class_check CHECK (class BETWEEN 0 AND 4);
