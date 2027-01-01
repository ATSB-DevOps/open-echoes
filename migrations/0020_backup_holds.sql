-- While a backup is made, no encrypted file is removed from the disk: the copy of the files comes after the one of the
-- database and has to hold every file that the database names. deploy/backup.sh writes the row and takes it away; one that
-- was left behind ends by itself. The key of what is disposed of goes at once all the same. See CONTRACT, "Backups".
CREATE TABLE backup_holds (
  id uuid PRIMARY KEY,
  created_at timestamptz NOT NULL DEFAULT now(),
  until timestamptz NOT NULL,
  CHECK (until > created_at AND until <= created_at + interval '24 hours')
);
-- The API only looks.
GRANT SELECT ON backup_holds TO echoes_app;
