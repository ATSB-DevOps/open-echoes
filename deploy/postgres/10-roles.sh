#!/bin/sh
# Runs once, when the database volume is first created.
set -eu
owner_pw=$(cat /run/secrets/db_owner_password)
app_pw=$(cat /run/secrets/db_app_password)
psql -v ON_ERROR_STOP=1 --username "$POSTGRES_USER" --dbname postgres -v owner_pw="$owner_pw" -v app_pw="$app_pw" <<'SQL'
CREATE ROLE echoes_owner LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB PASSWORD :'owner_pw';
CREATE ROLE echoes_app   LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB PASSWORD :'app_pw';
CREATE DATABASE echoes OWNER echoes_owner;
REVOKE ALL ON DATABASE echoes FROM PUBLIC;
GRANT CONNECT ON DATABASE echoes TO echoes_app;
SQL
if [ -s /run/secrets/authentik_db_password ]; then
  psql -v ON_ERROR_STOP=1 --username "$POSTGRES_USER" --dbname postgres -v pw="$(cat /run/secrets/authentik_db_password)" <<'SQL'
CREATE ROLE authentik LOGIN NOSUPERUSER NOCREATEROLE NOCREATEDB PASSWORD :'pw';
CREATE DATABASE authentik OWNER authentik;
REVOKE ALL ON DATABASE authentik FROM PUBLIC;
SQL
fi
