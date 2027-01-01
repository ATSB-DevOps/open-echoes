CREATE TABLE item_masks (
    id uuid PRIMARY KEY,
    department_id uuid NOT NULL REFERENCES departments,
    item_id uuid NOT NULL REFERENCES items,
    lookup text NOT NULL,
    detail_sealed bytea NOT NULL,
    author_id uuid REFERENCES users,
    made_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE(item_id, lookup)
);
ALTER TABLE item_masks ENABLE ROW LEVEL SECURITY;
ALTER TABLE item_masks FORCE ROW LEVEL SECURITY;
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON item_masks FOR EACH ROW EXECUTE FUNCTION forbid_change();
CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON item_masks FOR EACH STATEMENT EXECUTE FUNCTION forbid_change();
CREATE POLICY department ON item_masks USING (department_id = ANY ((SELECT app_departments())::uuid[])) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]));
GRANT SELECT, INSERT ON item_masks TO echoes_app;
ALTER TABLE model_calls ADD COLUMN masking jsonb;
CREATE OR REPLACE VIEW model_call_log WITH (security_invoker = true) AS
  SELECT m.id, m.department_id, m.item_id, m.job_id, m.purpose, m.provider, m.host, m.model, m.prompt_id, m.prompt_version, m.prompt_sha256,
    m.input_sha256, m.request_sha256, coalesce(o.output_sha256, m.output_sha256) AS output_sha256, coalesce(o.input_tokens, m.input_tokens) AS input_tokens,
    coalesce(o.output_tokens, m.output_tokens) AS output_tokens, m.audio_ms, coalesce(o.cost_usd, m.cost_usd) AS cost_usd,
    coalesce(o.cost_estimated, m.cost_estimated) AS cost_estimated, coalesce(o.latency_ms, m.latency_ms) AS latency_ms, coalesce(o.attempts, m.attempts) AS attempts,
    coalesce(o.status, m.status) AS status, coalesce(o.error_code, m.error_code) AS error_code, m.policy_decision, m.policy_reason, m.classification,
    m.requested_by, m.created_at, o.created_at AS finished_at, m.masking
  FROM model_calls m LEFT JOIN model_call_outcomes o ON o.call_id = m.id;
ALTER TABLE departments ADD COLUMN mask_rules_sealed bytea;
