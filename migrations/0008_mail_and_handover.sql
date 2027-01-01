-- Mail settings that a second person has not confirmed, departments that lost their administrators, who saw an
-- invitation, and sessions handed to a witness. See CONTRACT sections 21 and 22.

-- Changes made in the web app that decide who receives the mail. A row counts as open until it is confirmed or the
-- settings go back to those of the server. Reset links and codes sent while one was open prove nothing about the mailbox.
CREATE TABLE mail_changes (
  id uuid PRIMARY KEY,
  changed_by uuid NOT NULL REFERENCES users,
  changed_at timestamptz NOT NULL DEFAULT now(),
  confirmed_at timestamptz,
  -- Null when it was confirmed on the server.
  confirmed_by uuid REFERENCES users,
  ended_at timestamptz,
  CHECK (confirmed_by IS NULL OR confirmed_at IS NOT NULL)
);
CREATE INDEX mail_changes_time ON mail_changes (changed_at);
GRANT SELECT, INSERT ON mail_changes TO echoes_app;
GRANT UPDATE (confirmed_at, confirmed_by, ended_at) ON mail_changes TO echoes_app;

-- Settings entered before this rule existed have to be confirmed as well.
SELECT set_config('app.platform', 'on', true);
INSERT INTO mail_changes (id, changed_by, changed_at)
SELECT gen_random_uuid(), u.id, s.updated_at
FROM settings s CROSS JOIN LATERAL (
  SELECT u.id FROM users u
  LEFT JOIN LATERAL (SELECT max(a.seq) AS seq FROM audit_log a WHERE a.chain = '00000000-0000-0000-0000-000000000000' AND a.action = 'settings.mail' AND a.actor = 'user:' || u.id) a ON true
  WHERE a.seq IS NOT NULL OR EXISTS (SELECT 1 FROM grants g WHERE g.user_id = u.id AND g.scope = 'platform' AND g.role = 'admin')
  ORDER BY a.seq DESC NULLS LAST, u.created_at LIMIT 1) u
WHERE s.key = 'mail' AND s.value->>'provider' IN ('postmark', 'smtp');

-- When a platform administrator's action last took away a department's last administrator.
ALTER TABLE departments ADD COLUMN admins_lost_at timestamptz, ADD COLUMN admins_lost_by uuid REFERENCES users;

-- Who was shown the invitation link of an account, until its owner has chosen a password that nobody else could set.
ALTER TABLE users ADD COLUMN invite_seen_by uuid REFERENCES users;

-- A sign-in that has to be a new one at the provider, because the browser is in a witness's hands.
ALTER TABLE oidc_flows ADD COLUMN fresh_after timestamptz;

-- A session that an officer has handed to a witness. The ids carry no foreign key: statements are under row-level security.
ALTER TABLE sessions
  ADD COLUMN handover_statement uuid,
  ADD COLUMN handover_department uuid,
  ADD COLUMN handover_version int,
  ADD COLUMN handover_role text CHECK (handover_role IN ('witness', 'interpreter')),
  ADD COLUMN handover_at timestamptz,
  ADD COLUMN handover_signed_at timestamptz,
  ADD CHECK ((handover_at IS NULL) = (handover_statement IS NULL) AND (handover_at IS NULL) = (handover_department IS NULL)
    AND (handover_at IS NULL) = (handover_version IS NULL) AND (handover_at IS NULL) = (handover_role IS NULL));
