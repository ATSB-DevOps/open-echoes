-- Who hands out access, and what the running API may see of the migrations. See CONTRACT section 19.

-- The API checks at start that the schema is the one it was built for.
GRANT SELECT ON _sqlx_migrations TO echoes_app;

-- A new admin for a department that has nobody left to give access.
CREATE TABLE admin_proposals (
  id uuid PRIMARY KEY,
  department_id uuid NOT NULL REFERENCES departments,
  user_id uuid NOT NULL REFERENCES users,
  reason text NOT NULL,
  proposed_by uuid NOT NULL REFERENCES users,
  proposed_at timestamptz NOT NULL DEFAULT now(),
  -- Null while a second platform administrator has to approve it.
  takes_effect_at timestamptz,
  outcome text CHECK (outcome IN ('applied', 'stopped', 'lapsed')),
  closed_at timestamptz,
  closed_by uuid REFERENCES users,
  objection text,
  CHECK ((outcome IS NULL) = (closed_at IS NULL))
);
CREATE UNIQUE INDEX admin_proposals_open ON admin_proposals (department_id) WHERE closed_at IS NULL;
GRANT SELECT, INSERT ON admin_proposals TO echoes_app;
GRANT UPDATE (takes_effect_at, outcome, closed_at, closed_by, objection) ON admin_proposals TO echoes_app;

-- Group rules that lead into a department count only once that department agrees. Older ones have to be approved too.
ALTER TABLE oidc_group_rules
  ADD COLUMN state text NOT NULL DEFAULT 'pending' CHECK (state IN ('active', 'pending')),
  ADD COLUMN created_by uuid REFERENCES users,
  ADD COLUMN created_at timestamptz NOT NULL DEFAULT now(),
  ADD COLUMN approved_by uuid REFERENCES users,
  ADD COLUMN approved_at timestamptz;
UPDATE oidc_group_rules SET state = 'active' WHERE scope = 'platform';
ALTER TABLE grants ADD COLUMN rule_group text;

ALTER TABLE service_keys ADD COLUMN created_by uuid REFERENCES users;
ALTER TABLE users ADD COLUMN last_reset_at timestamptz;

-- How each session proved its second step: totp, email or provider. The authenticator rule for platform administrators looks at it.
ALTER TABLE sessions ADD COLUMN second_step text;
UPDATE sessions s SET second_step = CASE WHEN s.sso THEN 'provider' ELSE (SELECT mfa_method FROM users u WHERE u.id = s.user_id) END;

-- Failed sign-ins are counted in memory now.
DROP TABLE sign_in_failures;
