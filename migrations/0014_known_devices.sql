-- Browsers that have signed in to an account before. Wrong passwords from the same address do not hold them. See CONTRACT
-- section 32. The token is in a cookie and changes at every sign-in; the id stays, and the counter of wrong tries hangs on it.
CREATE TABLE known_devices (
  id uuid PRIMARY KEY,
  token_hash bytea NOT NULL,
  user_id uuid NOT NULL REFERENCES users,
  last_used_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (token_hash, user_id)
);
CREATE INDEX known_devices_user ON known_devices (user_id);
GRANT SELECT, INSERT, UPDATE, DELETE ON known_devices TO echoes_app;
