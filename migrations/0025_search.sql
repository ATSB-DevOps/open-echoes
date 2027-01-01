CREATE TABLE search_summaries (
    item_id uuid PRIMARY KEY,
    department_id uuid NOT NULL,
    format int NOT NULL,
    generation int NOT NULL,
    transcript_version int NOT NULL,
    filter_sealed bytea NOT NULL,
    FOREIGN KEY (item_id,department_id) REFERENCES items(id,department_id)
);
ALTER TABLE search_summaries ENABLE ROW LEVEL SECURITY;
ALTER TABLE search_summaries FORCE ROW LEVEL SECURITY;
CREATE POLICY department ON search_summaries USING (department_id = ANY ((SELECT app_departments())::uuid[])) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]));
GRANT SELECT, INSERT, UPDATE, DELETE ON search_summaries TO echoes_app;
