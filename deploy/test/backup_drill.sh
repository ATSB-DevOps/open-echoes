#!/usr/bin/env bash
# Tries backup and restore for real, in a compose project of its own (echoes-ops) that it removes again. Takes about ten minutes.
# Usage: deploy/test/backup_drill.sh <empty working folder>
#        DRILL_API and DRILL_WORKER name the images to try (echoes-api:local, echoes-worker:local). DRILL_KEEP=1 leaves everything there.
# Real are: the API, the worker, PostgreSQL, the proxy, the files, gpg, tar, and the scripts as they are.
# Stand-ins are: Google and the mail provider (tools/google-stub, tools/mail-stub), and all of Authentik: two containers that only sleep, and a
# database with one table made by hand. So it shows that the database and the key of single sign-on come back, and not that anybody can sign in
# with it. The other place is a folder of this machine. A failure of Docker, and a power failure, are imitated. smoke.py opens the case, its
# recording, text and certificate again and makes a new evidence pack, which its own verify.py has to confirm in full (exit code 0).
# Needs what smoke.py needs, and the images of the test copy.
set -euo pipefail
here="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "${1:?working folder}"; T=$(cd "$1" && pwd); [ -z "$(ls -A "$T")" ] || { echo "$T is not empty" >&2; exit 1; }
I="$T/echoes"; B="$T/backups"; mkdir "$I" "$B" "$T/bin"
export COMPOSE_PROJECT_NAME=echoes-ops COMPOSE_FILE=compose.yaml:deploy/test/compose.test.yaml:drill.yaml
export SMOKE_SITE=https://localhost:28443 SMOKE_MAIL=http://127.0.0.1:28498 SMOKE_SECRETS="$I/secrets"
tar -C "$here" -cf - compose.yaml .env.example deploy tools/mail-stub tools/google-stub | tar -C "$I" -xf -
cd "$I"
sed -e 's/localhost:18/localhost:28/; s/=18/=28/; s/^ECHOES_SECRETS_DIR=.*/ECHOES_SECRETS_DIR=.\/secrets/; s/^ECHOES_HEADS_FOLDER=.*/ECHOES_HEADS_FOLDER=.\/heads/' \
  -e 's/10\.231\.85/10.231.121/; s/10\.231\.87/10.231.122/' "$here/deploy/test/test.env" > deploy/test/test.env
cp deploy/test/test.env .env
cat > drill.yaml <<YAML
services:
  migrate: { image: "${DRILL_API:-echoes-api:local}" }
  api: { image: "${DRILL_API:-echoes-api:local}" }
  worker: { image: "${DRILL_WORKER:-echoes-worker:local}" }
  mail-stub: { ports: !override ["127.0.0.1:28498:8498"] }
  # Stand-ins for Authentik: only that they stop and start matters here. Its database is made by hand below.
  authentik-server: { image: "postgres:18.7-alpine", entrypoint: !override ["docker-entrypoint.sh"], command: !override ["sleep", "infinity"], environment: !reset {}, healthcheck: { disable: true } }
  authentik-worker: { image: "postgres:18.7-alpine", entrypoint: !override ["docker-entrypoint.sh"], command: !override ["sleep", "infinity"], environment: !reset {}, healthcheck: { disable: true } }
YAML
name=$(docker compose config --format json | python3 -c 'import json,sys; print(json.load(sys.stdin)["name"])')
[ "$name" = echoes-ops ] || { echo "the project would be $name" >&2; exit 1; }
[ -n "${DRILL_KEEP:-}" ] || trap 'code=$?; docker compose --profile sso down -v -t 5 > /dev/null 2>&1; [ $code = 0 ] && echo "DRILL PASSED" || echo "DRILL FAILED" >&2; exit $code' EXIT
say() { echo "== $*"; }
bad() { echo "NOT AS IT SHOULD BE: $*" >&2; exit 1; }
smoke() { uv run -q --no-project --with httpx python "$here/deploy/test/smoke.py" "$1" "$T/state.json"; }
sql() { docker compose exec -T postgres psql -v ON_ERROR_STOP=1 -U postgres -qd "$1" -Atc "$2" < /dev/null; }
fails() { # text command...
  local want=$1 out; shift
  if out=$("$@" 2>&1); then echo "$out"; bad "this worked: $*"; fi
  grep -qF -- "$want" <<< "$out" || { echo "$out"; bad "it did not say: $want"; }
}
runs() { [ "$(docker compose ps --format '{{.State}}' api)" = running ]; }
databases() { sql postgres "select string_agg(datname, ' ' order by datname) from pg_database where datname not in ('postgres', 'template0', 'template1')"; }
fresh() { # a new machine with the old master key
  docker compose --profile sso down -v -t 5 > /dev/null 2>&1; rm -rf secrets heads .restore-state
  deploy/init.sh localhost > /dev/null; cp -f "$T/master_key" secrets/master_key; docker compose up -d --wait > /dev/null 2>&1
}
head -c 32 /dev/urandom | base64 > "$T/pass"

ECHOES_SECRETS_DIR=./secrets ECHOES_HEADS_FOLDER=./heads
export ECHOES_SECRETS_DIR ECHOES_HEADS_FOLDER
deploy/init.sh localhost > /dev/null
docker compose up -d --wait > /dev/null 2>&1
cp secrets/master_key "$T/master_key"; cp secrets/authentik_secret_key "$T/sso_key"
smoke fill; smoke part

say "every service has a limit for its log"
docker compose --profile sso --profile monitoring config --format json | python3 -c '
import json, sys
for name, s in json.load(sys.stdin)["services"].items():
    assert s.get("logging") == {"driver": "local", "options": {"max-size": "20m", "max-file": "5"}}, (name, s.get("logging"))'

fingerprint() { curl -fsk "$SMOKE_SITE/api/v1/signing-key" | python3 -c 'import json, sys; print(json.load(sys.stdin)["fingerprint"])'; }
signer=$(fingerprint); [ ${#signer} -ge 32 ] || bad "the fingerprint of the signing key is '$signer'"

say "something is destroyed between the copy of the database and the one of the files"
real=$(command -v docker)
cat > "$T/bin/docker" <<SH
#!/bin/sh
case " \$* " in *" pg_dump -Fc echoes "*) "$real" "\$@" || exit; [ ! -e "$T/drop" ] || { rm "$T/drop"; "$T/bin/drop" >&2 < /dev/null; }; exit;; esac
exec "$real" "\$@"
SH
declare -f smoke > "$T/bin/lib"; printf '#!/usr/bin/env bash\nT=%q here=%q\n. %q\nsmoke drop\n' "$T" "$here" "$T/bin/lib" > "$T/bin/drop"; chmod +x "$T"/bin/*
touch "$T/drop"; part=$(sql echoes "select id::text from blobs where kind = 'upload_part' and deleted_at is null limit 1")
one=$(cd / && PATH="$T/bin:$PATH" "$I/deploy/backup.sh" "$B" "$T/pass")
[ ! -e "$T/drop" ] || bad "nothing was destroyed"
[ "$(sql echoes "select deleted_at is not null from blobs where id = '$part'")" = t ] || bad "the part is still there"
gpg -q --batch --pinentry-mode loopback --passphrase-file "$T/pass" -d "$one/files.gpg" | tar -tf - | grep "${part//-/}" > /dev/null || bad "the backup lacks the part"
[ "$(sql echoes "select count(*) from backup_holds")" = 0 ] || bad "the hold is still there"

say "single sign-on is in the backup"
[ ! -e "$one/sso-database.gpg" ] || bad "there was nobody in Authentik yet"
sql authentik "set role authentik; create table person (id serial primary key, name text not null); insert into person (name) values ('Amir'); create extension if not exists pg_trgm; create function f() returns int language sql as 'select 1'"
sleep 1; two=$(deploy/backup.sh "$B" "$T/pass"); grep -q sso-secret.gpg "$two/SHA256SUMS" || bad "it is not"
told() { docker compose exec -T api cat /data/last_backup.json < /dev/null | grep -E "$1" > /dev/null || bad "Echoes was told $(docker compose exec -T api cat /data/last_backup.json < /dev/null)"; }
deaf() { # text command...: the database server does not answer a question with this text in it
  printf '#!/bin/sh\ncase " $* " in *"%s"*) exit 1;; esac\nexec "%s" "$@"\n' "$1" "$real" > "$T/bin/docker"
}
for question in "datname = 'authentik'" "pg_largeobject_metadata" "to_regclass('public.backup_holds')"; do
  sleep 1; before=$(ls "$B"); deaf "$question"; PATH="$T/bin:$PATH" fails "gave no answer" deploy/backup.sh "$B" "$T/pass"
  [ "$before" = "$(ls "$B")" ] || bad "it made a backup without an answer to $question"; told '"ok":false'
done

say "a backup that lacks a file is none"
need=$(sql echoes "select replace(id::text, '-', '') from blobs where deleted_at is null order by id limit 1"); lost="${need:0:2}/$need"      # one that is not disposed of
docker compose exec -T api sh -c 'cd /data/blobs && cp "$0" /data/kept && rm "$0"' "$lost"
sleep 1; before=$(ls "$B"); fails "files that the database names are not in the storage folder" deploy/backup.sh "$B" "$T/pass"
[ "$before" = "$(ls "$B")" ] || bad "something was left behind"
docker compose exec -T api cat /data/last_backup.json | grep -q '"ok":false' || bad "Echoes was not told"
docker compose exec -T api sh -c "mv /data/kept /data/blobs/$lost"

say "the daily backup copies, removes old ones and nothing else"
day="$B/daily"; mkdir "$day" "$day/echoes-notes" "$day/echoes-20200101T000000Z.old" "$T/away"
for d in 1 2 3 4 5; do cp -r "$one" "$day/echoes-2026010${d}T000000Z"; done
printf x >> "$day/echoes-20260104T000000Z/files.gpg"; touch "$day/echoes-20260105T000000Z/notes.txt"                   # damaged, and with something else in it
mkdir "$day"/echoes-{20260106T000000Z,notesZ.unfinished,20260107T000000Z.unfinished,20260108T000000Z.unfinished,20260109T000000Z.removing}
touch "$day/echoes-20260106T000000Z"/{notes.txt,SHA256SUMS} "$day/echoes-notesZ.unfinished/notes.txt" "$day/echoes-20260107T000000Z.unfinished/notes.txt"
touch "$day/echoes-20260108T000000Z.unfinished/database.gpg" "$day/echoes-20260109T000000Z.removing/files.gpg"      # these two are ours
find "$day" -mindepth 1 -depth -exec touch -d '3 days ago' {} +
others="echoes-20200101T000000Z.old echoes-20260104T000000Z echoes-20260105T000000Z echoes-20260106T000000Z echoes-20260107T000000Z.unfinished echoes-notes echoes-notesZ.unfinished"
mkdir "$day/mine"; touch "$day/mine/notes.txt"      # its name does not begin with echoes-, so nobody looks at it
printf 'ECHOES_BACKUP_DIR=%q\nECHOES_BACKUP_PASSPHRASE_FILE=%q\nECHOES_BACKUP_KEEP=2\nECHOES_BACKUP_COPY=%q\n' "$B/daily" "$T/pass" 'exit 7' > "$T/daily.env"
export ECHOES_BACKUP_SETTINGS="$T/daily.env"
fails "COULD NOT BE CONFIRMED" deploy/backup-daily.sh
[ "$(ls "$day" | wc -l)" = 14 ] || bad "old ones were removed although the copy failed"
told '"ok":true.*"copied":false'
copy_is() { sed -i '/COPY/d' "$T/daily.env"; printf "ECHOES_BACKUP_COPY='%s'\n" "$1" >> "$T/daily.env"; sleep 1; }
copy_is 'kill -9 $PPID'; fails "" deploy/backup-daily.sh; told '"ok":true.*"copied":"pending"'      # as after a power failure: nobody could say anything
sleep 1; deploy/backup.sh "$B" "$T/pass" > /dev/null; told '"ok":true.*"copied":false'                # one by hand does not make it good
copy_is 'kill -TERM $PPID; sleep 1'; fails "COULD NOT BE CONFIRMED" deploy/backup-daily.sh; told '"ok":true.*"copied":false'
[ "$(ls "$day" | wc -l)" = 16 ] || bad "old ones were removed although the copy failed"
echo "ECHOES_BACKUP_CHECK='cd \"$T/away/\$(basename \"\$1\")\"; sha256sum *'" >> "$T/daily.env"
copy_is "mkdir $T/away/\$(basename \"\$1\"); cp \"\$1\"/*.gpg $T/away/\$(basename \"\$1\")/"; before=$(ls "$day" | wc -l)
fails "" deploy/backup-daily.sh; told '"ok":true.*"copied":false'; [ "$(ls "$day" | wc -l)" = $((before + 1)) ] || bad "a copy without SHA256SUMS counts"
rm -r "$day/$(ls "$T/away")" "$T"/away/*
copy_is "cp -r \"\$1\" $T/away/"
fails "echoes-20260104T000000Z IS DAMAGED" env -C / -i PATH="$PATH" COMPOSE_PROJECT_NAME=$COMPOSE_PROJECT_NAME COMPOSE_FILE=$COMPOSE_FILE ECHOES_BACKUP_SETTINGS="$T/daily.env" "$I/deploy/backup-daily.sh"
told '"ok":true.*"copied":true,"old_ok":false'
[ "$(ls "$T/away" | wc -l)" = 1 ] && [ "$(ls "$day" | wc -l)" = 17 ] || bad "something was removed although not everything is in order: $(ls "$day")"
for o in $others; do rm -r "${day:?}/$o"; done; sleep 1; docker compose stop api worker > /dev/null 2>&1; echo "ECHOES_BACKUP_DIR=$T/pass" >> "$T/daily.env"
fails "THE DAILY BACKUP FAILED" deploy/backup-daily.sh; docker compose up -d --wait > /dev/null 2>&1; told '"ok":false,.*"old_ok":false'   # told by a container of its own
sed -i '$d' "$T/daily.env"; (cd / && ECHOES_BACKUP_SETTINGS="$T/daily.env" "$I/deploy/backup-daily.sh" > /dev/null) || bad "all is well, and it says that it is not"
told '"ok":true.*"copied":true,"old_ok":true'
[ "$(ls "$day" | wc -l)" = 3 ] && [ -e "$day/mine/notes.txt" ] || bad "the wrong ones were removed: $(ls "$day")"

say "a restore refuses what is in use, and what Echoes did not make"
fails "already in use" deploy/restore.sh "$two" "$T/pass"; runs || bad "it stopped Echoes"
fresh
sql postgres "alter database echoes allow_connections false"; sql postgres "select pg_terminate_backend(pid) from pg_stat_activity where datname = 'echoes'" > /dev/null; sleep 1
sql postgres "alter database echoes rename to kept"
sql postgres "create database echoes owner echoes_owner"; sql echoes "set role echoes_owner; create table settings (key text, value jsonb); create table accounts (n int)"
fails "Echoes did not make" deploy/restore.sh "$two" "$T/pass"; runs || bad "it stopped Echoes"
[ "$(sql echoes "select to_regclass('accounts') is not null")" = t ] || bad "it is gone"
sql postgres "drop database echoes with (force)"; sql postgres "alter database kept rename to echoes"; sql postgres "alter database echoes allow_connections true"
sql echoes "insert into departments (id, name, wrapped_dek, settings) values (gen_random_uuid(), 'x', '', '{}')"
fails "departments in the database echoes already holds data" deploy/restore.sh "$two" "$T/pass"; sql echoes "delete from departments"
# What Echoes never makes, though it bears the name of its owner.
strange() { # says make unmake
  sql echoes "set role echoes_owner; $2" > /dev/null; fails "The database echoes holds $1" deploy/restore.sh "$two" "$T/pass"; runs || bad "it stopped Echoes"; sql echoes "$3" > /dev/null
}
strange "column public.mine.n" "create materialized view mine as select 7 as n" "drop materialized view mine"
strange "large object 4711" "select lo_from_bytea(4711, 'mine')" "select lo_unlink(4711)"
sql postgres "grant create on database echoes to echoes_owner"
strange "column mine.t.n" "create schema mine; create table mine.t (n int)" "drop schema mine cascade"
strange "column public.other.n" "create view other as select 7 as n" "drop view other"
for question in "datname = 'echoes'" "pg_largeobject_metadata" "from public.users"; do
  deaf "$question"; PATH="$T/bin:$PATH" fails "gave no answer" deploy/restore.sh "$two" "$T/pass"; runs || bad "it stopped Echoes"
done
strange "function public.mine()" "create function mine() returns int language sql as 'select 7'" "drop function mine()"
strange "collation public.mine" "create collation mine from \"C\"" "drop collation mine"
# And something in a table that Echoes fills by itself: it has to be there afterwards.
sql echoes "insert into settings (key, value) values ('mine', '7')"
# Names that an earlier version dropped without looking.
for d in echoes_restore echoes_unused; do sql postgres "create database $d"; sql $d "create table accounts (n int)"; done

say "a restore takes only a backup that is all there, and never says that something stopped when nobody confirmed it"
cp -r "$two" "$B/cut"; sed -i '4,$d' "$B/cut/SHA256SUMS"
fails "IS DAMAGED" deploy/restore.sh "$B/cut" "$T/pass"; runs || bad "it stopped Echoes"
printf '#!/bin/sh\ncase " $* " in *" stop api worker "*) exit 7;; esac\nexec "%s" "$@"\n' "$real" > "$T/bin/docker"
PATH="$T/bin:$PATH" fails "Nobody confirmed that Echoes is stopped" deploy/restore.sh "$two" "$T/pass"; runs || bad "it stopped Echoes"

say "a single sign-on in which somebody entered people is not replaced, and one that nobody used is"
sql postgres "create database authentik_other"
sql authentik "set role authentik; create table authentik_core_user (username text, type text); insert into authentik_core_user values ('AnonymousUser', 'internal'), ('akadmin', 'internal'), ('ak-outpost-1', 'internal_service_account'), ('alice', 'internal')"
was=$(databases); fails "Single sign-on is already in use here" deploy/restore.sh "$two" "$T/pass"; runs || bad "it stopped Echoes"
[ "$(databases)" = "$was" ] && [ "$(sql authentik "select count(*) from authentik_core_user")" = 4 ] || bad "it changed something: $(databases)"
sql authentik "delete from authentik_core_user where username = 'alice'"

say "a restore that is cut off goes on with the same command"
docker compose restart api > /dev/null 2>&1
cat > "$T/bin/docker" <<SH
#!/bin/sh
case " \$* " in *" pg_restore "*echoes_restore_*) if [ -e "$T/cut" ]; then rm "$T/cut"; head -c 100000 > /dev/null; exit 9; fi;; esac
exec "$real" "\$@"
SH
touch "$T/cut"; PATH="$T/bin:$PATH" fails "RESTORE NOT FINISHED" deploy/restore.sh "$two" "$T/pass"
[ -f .restore-state ] || bad "nothing remembers the names"
head -c 32 /dev/urandom | base64 > "$T/wrong"; cp -f "$T/wrong" secrets/master_key
fails "THE DATA IS IN PLACE" deploy/restore.sh "$two" "$T/pass"
cp -f "$T/master_key" secrets/master_key
said=$(deploy/restore.sh "$two" "$T/pass" 2>&1) || { echo "$said"; bad "it did not go on"; }
grep -q "already in place" <<< "$said" && grep -q "Restore finished" <<< "$said" || { echo "$said"; bad "it loaded again"; }
[ "$(databases | sed 's/_before_[0-9]*t[0-9]*_[0-9a-f]*/_BEFORE/g')" = "authentik authentik_BEFORE authentik_other echoes echoes_BEFORE echoes_restore echoes_unused" ] || bad "databases: $(databases)"
kept=$(databases | tr ' ' '\n' | grep '^echoes_before'); [ "$(sql "$kept" "select value from settings where key = 'mine'")" = 7 ] || bad "what was in the unused database is gone"
kept_sso=$(databases | tr ' ' '\n' | grep '^authentik_before'); [ "$(sql "$kept_sso" "select count(*) from authentik_core_user")" = 3 ] || bad "what was in the unused single sign-on is gone"
grep -q "$kept and authentik_before_" <<< "$said" || { echo "$said"; bad "it does not say what it kept"; }
[ ! -e .restore-state ] || bad "the note is still there"
[ "$(sql echoes_restore "select to_regclass('accounts') is not null")" = t ] || bad "a foreign database was emptied"
[ "$(sql authentik "select name || (select f()) from person")" = Amir1 ] || bad "the accounts for single sign-on are missing"
[ "$(sql authentik "select tableowner from pg_tables where tablename = 'person'")" = authentik ] || bad "they belong to somebody else"
cmp -s secrets/authentik_secret_key "$T/sso_key" || bad "the key for single sign-on is not the one of then"
ls secrets/authentik_secret_key.before-* > /dev/null
[ "$(docker compose --profile sso ps --format '{{.State}}' authentik-server)" = running ] || bad "single sign-on was not started"
smoke check
[ "$(fingerprint)" = "$signer" ] || bad "it signs with another key than before: $(fingerprint), not $signer"
! docker compose exec -T api test -e /data/last_backup.json < /dev/null || bad "it takes the backup of the old server for one of its own"
fails "already in use" deploy/restore.sh "$two" "$T/pass"

say "a backup that is not whole is refused before anything is touched"
fresh
mkdir "$T/open" "$B/short"; cp "$two"/* "$B/short/"
g() { gpg -q --batch --yes --pinentry-mode loopback --passphrase-file "$T/pass" "$@"; }
g -d "$two/files.gpg" | tar -C "$T/open" -xf -; (cd "$T/open/blobs"; rm "$(find . -type f ! -path './tmp/*' | sort | head -n 1)")
tar -C "$T/open" -cf - . | g --symmetric -o "$B/short/files.gpg"; (cd "$B/short" && sha256sum ./*.gpg | sed 's| \./| |' > SHA256SUMS)      # as version 0.1.0 wrote it
fails "This backup is not whole" deploy/restore.sh "$B/short" "$T/pass"; runs || bad "it stopped Echoes"
[ "$(databases)" = "authentik echoes" ] || bad "databases: $(databases)"
sed -i '/^#/d' "$one/SHA256SUMS"; deploy/restore.sh "$one" "$T/pass" > "$T/said" 2>&1 && grep -q "nothing of single sign-on" "$T/said" && grep -q "Version 0.1.0" "$T/said" || bad "the first backup, without single sign-on, cannot be restored"
smoke check
