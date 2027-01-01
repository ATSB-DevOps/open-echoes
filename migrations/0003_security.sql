-- Row-level security, append-only guards and privileges.

DO $$
DECLARE t text;
BEGIN
  -- Rows that always belong to one department.
  FOREACH t IN ARRAY ARRAY['workspaces', 'items', 'uploads', 'upload_parts', 'item_acl', 'speakers', 'segments', 'segment_revisions', 'renditions', 'rendition_segments',
    'statements', 'statement_versions', 'readbacks', 'signatures', 'disposals', 'glossary_terms', 'webhooks', 'webhook_deliveries'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY department ON %I USING (department_id = ANY ((SELECT app_departments())::uuid[])) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]))', t);
  END LOOP;
  -- Rows that belong to one department, or to the platform when department_id is null.
  FOREACH t IN ARRAY ARRAY['jobs', 'blobs', 'model_calls', 'report_runs', 'report_schedules', 'alerts', 'audit_log', 'audit_checkpoints'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY department ON %I USING (department_id = ANY ((SELECT app_departments())::uuid[]) OR (department_id IS NULL AND (SELECT app_platform()))) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]) OR (department_id IS NULL AND (SELECT app_platform())))', t);
  END LOOP;
END $$;

-- Built-in templates (department_id null) can be read by all and changed by nobody.
ALTER TABLE templates ENABLE ROW LEVEL SECURITY;
ALTER TABLE templates FORCE ROW LEVEL SECURITY;
CREATE POLICY read ON templates FOR SELECT USING (department_id IS NULL OR department_id = ANY ((SELECT app_departments())::uuid[]));
CREATE POLICY add ON templates FOR INSERT WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]));
CREATE POLICY change ON templates FOR UPDATE USING (department_id = ANY ((SELECT app_departments())::uuid[]));

ALTER TABLE system_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE system_events FORCE ROW LEVEL SECURITY;
CREATE POLICY read ON system_events FOR SELECT USING ((SELECT app_platform()));
CREATE POLICY prune ON system_events FOR DELETE USING ((SELECT app_platform()));
CREATE POLICY add ON system_events FOR INSERT WITH CHECK (true);

GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO echoes_app;
REVOKE ALL ON _sqlx_migrations FROM echoes_app;

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['audit_log', 'audit_checkpoints', 'segment_revisions', 'model_calls', 'statement_versions', 'readbacks', 'signatures', 'disposals'] LOOP
    EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON %I FOR EACH ROW EXECUTE FUNCTION forbid_change()', t);
    EXECUTE format('CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON %I FOR EACH STATEMENT EXECUTE FUNCTION forbid_change()', t);
    EXECUTE format('REVOKE UPDATE, DELETE, TRUNCATE ON %I FROM echoes_app', t);
  END LOOP;
END $$;
-- Nothing with evidential value is ever deleted as a row.
REVOKE DELETE ON items, blobs, segments, renditions, rendition_segments, statements, jobs, users, departments, workspaces, break_glass, report_runs, webhooks FROM echoes_app;

-- A locked statement never changes, whoever asks.
CREATE FUNCTION guard_statement() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN
  IF OLD.status = 'locked' THEN RAISE EXCEPTION 'statement is locked' USING ERRCODE = 'EC002'; END IF;
  IF TG_OP = 'DELETE' THEN RETURN OLD; END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER locked BEFORE UPDATE OR DELETE ON statements FOR EACH ROW EXECUTE FUNCTION guard_statement();
CREATE FUNCTION guard_statement_child() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN
  IF (SELECT status FROM statements WHERE id = NEW.statement_id) = 'locked' THEN
    RAISE EXCEPTION 'statement is locked' USING ERRCODE = 'EC002';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER locked BEFORE INSERT ON statement_versions FOR EACH ROW EXECUTE FUNCTION guard_statement_child();
CREATE TRIGGER locked BEFORE INSERT ON readbacks FOR EACH ROW EXECUTE FUNCTION guard_statement_child();
CREATE TRIGGER locked BEFORE INSERT ON signatures FOR EACH ROW EXECUTE FUNCTION guard_statement_child();

-- Legal hold wins over disposal even if the application is wrong.
CREATE FUNCTION guard_disposal() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN
  IF NEW.status = 'disposed' AND (OLD.legal_hold OR NEW.legal_hold) THEN
    RAISE EXCEPTION 'item is on legal hold' USING ERRCODE = 'EC003';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER legal_hold BEFORE UPDATE ON items FOR EACH ROW EXECUTE FUNCTION guard_disposal();
