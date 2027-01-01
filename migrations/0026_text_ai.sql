-- Public endpoint configuration only. Keys live in settings.sealed.
INSERT INTO settings (key, value) VALUES ('text_ai', '[]');
-- NULL keeps all previously queued work on Google.
ALTER TABLE jobs ADD COLUMN endpoint jsonb;
-- The second ceiling lives alongside max_ai_classification in departments.settings.
DROP INDEX jobs_queue;
CREATE INDEX jobs_queue ON jobs (class, department_or_nil, lane, (coalesce(endpoint->>'url','')), kind, run_after) WHERE status = 'queued';
