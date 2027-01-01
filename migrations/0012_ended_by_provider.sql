-- What the sign-in service calls a session, so that it can end it (OpenID Connect Back-Channel Logout). See CONTRACT section 26.
ALTER TABLE sessions ADD COLUMN oidc_subject text, ADD COLUMN oidc_sid text;
UPDATE sessions s SET oidc_subject = u.oidc_subject FROM users u WHERE u.id = s.user_id AND s.sso;
CREATE INDEX sessions_oidc_sid ON sessions (oidc_sid) WHERE oidc_sid IS NOT NULL;
CREATE INDEX sessions_oidc_subject ON sessions (oidc_subject) WHERE oidc_subject IS NOT NULL;

-- A sign-in that waits for its second step. Those begun before this change do not say where they came from.
DELETE FROM auth_tickets WHERE sso;
ALTER TABLE auth_tickets ADD COLUMN oidc_subject text, ADD COLUMN oidc_sid text, ADD COLUMN oidc_issued_at bigint,
  ADD CHECK (NOT sso OR (oidc_subject IS NOT NULL AND oidc_issued_at IS NOT NULL));

-- Emergency access ends with the session in which it was opened.
ALTER TABLE break_glass ADD COLUMN session_id uuid REFERENCES sessions ON DELETE SET NULL;

-- Each logout token counts once. A sign-in that was still under way when it came must not open a session afterwards.
CREATE TABLE oidc_logouts (
  jti_hash bytea PRIMARY KEY,
  subject text,
  sid text,
  issued_at bigint NOT NULL,
  keep_until timestamptz NOT NULL,
  CHECK (subject IS NOT NULL OR sid IS NOT NULL)
);
GRANT SELECT, INSERT, DELETE ON oidc_logouts TO echoes_app;
