-- Row-level security for the tables that say who has access, offers of access, and the change of the master key.

-- Three ways to see such a row: its department is named in the transaction, as for all other tables; the row is about the person
-- whose access is being read (db::as_person); or the transaction works for the platform (db::whole_access, Tx::manage_access).
CREATE FUNCTION app_person() RETURNS uuid LANGUAGE sql STABLE AS
$$ SELECT nullif(current_setting('app.person', true), '')::uuid $$;
CREATE FUNCTION app_whole_access() RETURNS boolean LANGUAGE sql STABLE AS
$$ SELECT coalesce(current_setting('app.access', true), '') = 'whole' $$;

-- Access that was offered to an e-mail address. Whether an account has the address is not told: it takes the offer when it
-- next signs in.
CREATE TABLE access_offers (
  id uuid PRIMARY KEY,
  email text NOT NULL,
  scope text NOT NULL CHECK (scope IN ('department', 'workspace')),
  department_id uuid NOT NULL REFERENCES departments,
  workspace_id uuid REFERENCES workspaces,
  role text NOT NULL CHECK (role IN ('viewer', 'operator', 'admin')),
  offered_by uuid NOT NULL REFERENCES users,
  offered_at timestamptz NOT NULL DEFAULT now(),
  expires_at timestamptz NOT NULL,
  closed_at timestamptz,
  outcome text CHECK (outcome IN ('taken', 'withdrawn', 'replaced', 'lapsed')),
  CHECK ((scope = 'workspace') = (workspace_id IS NOT NULL)),
  CHECK ((closed_at IS NULL) = (outcome IS NULL))
);
CREATE INDEX access_offers_open ON access_offers (email) WHERE closed_at IS NULL;
GRANT SELECT, INSERT, UPDATE ON access_offers TO echoes_app;

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['grants', 'oidc_group_rules', 'break_glass', 'access_suspensions', 'admin_proposals', 'access_offers'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY department ON %I USING (department_id = ANY ((SELECT app_departments())::uuid[]) OR (department_id IS NULL AND (SELECT app_platform())) OR (SELECT app_whole_access())) WITH CHECK (department_id = ANY ((SELECT app_departments())::uuid[]) OR (department_id IS NULL AND (SELECT app_platform())) OR (SELECT app_whole_access()))', t);
  END LOOP;
  -- Reading only: nobody gives access to himself this way.
  FOREACH t IN ARRAY ARRAY['grants', 'break_glass', 'access_suspensions'] LOOP
    EXECUTE format('CREATE POLICY own ON %I FOR SELECT USING (user_id = (SELECT app_person()))', t);
  END LOOP;
END $$;
