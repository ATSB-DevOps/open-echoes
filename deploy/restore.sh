#!/usr/bin/env bash
# Restores a backup into an EMPTY installation. Refuses to touch one that already holds data, or a database that Echoes did not make.
# It removes no database but those that it made itself. The unused one that was here before is kept under a name with the date.
# Usage: deploy/restore.sh <backup-folder> <passphrase-file>      (Docker, default)
#        ECHOES_BARE=1 deploy/restore.sh <backup-folder> <passphrase-file>     after deploy/bare-metal/install.sh
# Put the original master key in place first: secrets/master_key, or ECHOES_MASTER_KEY in /etc/echoes/echoes.env.
#
# It goes through three phases, and the same command goes on in each of them:
#   1. Checks. Nothing is stopped or changed.
#   2. Loading, into databases with names of their own, which .restore-state remembers. The restored database takes its place in the
#      last step of this phase. Until then the installation stays an unused one. The same command loads again from the start.
#   3. Starting and checking the audit logs. The same command does only this again, and loads nothing.
set -euo pipefail; shopt -s inherit_errexit; unset CDPATH      # with it cd may go somewhere else
keys=""; step=checking; state=.restore-state; left_out=""
finish() {
  code=$?; set +e; [ -z "$keys" ] || rm -rf "$keys"
  [ $code -ne 0 ] || return 0
  case $step in
    checking) echo "RESTORE NOT STARTED. Nothing was stopped, and no data was changed." >&2;;
    stopping) echo "RESTORE NOT FINISHED. The restored data is not in place. Nobody confirmed that Echoes is stopped: it may still run, or a part of it. Start the same command again: it begins the loading anew." >&2;;
    loading) echo "RESTORE NOT FINISHED. The restored data is not in place, and Echoes is stopped. Start the same command again: it begins the loading anew." >&2;;
    unsure) echo "IT IS NOT KNOWN WHETHER THE DATA IS IN PLACE: the database server stopped answering at the last step. Echoes is stopped. Start the same command again: it finds out, and goes on from there." >&2;;
    placed) echo "THE DATA IS IN PLACE, but nobody confirmed that Echoes runs and that its audit logs check out. If a message above names the master key, put the original one back. Then start the same command again: it only starts Echoes and checks the audit logs." >&2;;
    sso) echo "ECHOES IS RESTORED AND CHECKED, but nobody confirmed that single sign-on runs. Start the same command again: it goes on from here." >&2;;
    finished) echo "ECHOES IS RESTORED AND CHECKED. Only the notes about the restore may still be there. Start the same command again, or go on: they do no harm." >&2;;
  esac
}
trap finish EXIT; trap 'exit 130' INT TERM HUP
[ $# -eq 2 ] || { echo "Usage: deploy/restore.sh <backup-folder> <passphrase-file>" >&2; exit 2; }
from=$(realpath "$1"); pass=$(realpath "$2")
here=$(dirname "$0"); root=$(cd "$here/.." && pwd); cd "$root"
exec 9< deploy/restore.sh; flock -n 9 || { echo "Another restore is running, or this one could not make sure that none is." >&2; exit 1; }
umask 077; keys=$(mktemp -d)
die() { echo "$*" >&2; exit 1; }
. deploy/backup-lib.sh

if [ -n "${ECHOES_BARE:-}" ]; then
  heads=$(service_folder /etc/echoes/echoes.env ECHOES_HEADS_DIR)
  bare_setting ECHOES_BIND > /dev/null      # needed at the end, when a mistake would come too late
  load() { in_postgres pg_restore -d "$1" --exit-on-error "${@:2}"; }
  halt() { systemctl stop echoes-worker echoes-api; }
  as_echoes() { as_api "$@"; }
  # A backup of an older version needs the database changes since then. Docker makes them by itself at every start.
  start() { env -i PATH="$PATH" "$(cat /etc/echoes/owner.env)" /opt/echoes/bin/echoes-api migrate; systemctl start echoes-api echoes-worker; bare_ready; systemctl is-active echoes-worker > /dev/null; }
  check() { systemd-run -q --pipe --wait -p User=echoes -p EnvironmentFile=/etc/echoes/echoes.env /opt/echoes/bin/echoes-api verify-audit; }
else
  heads=/heads
  load() { in_postgres pg_restore -U postgres -d "$1" --exit-on-error "${@:2}"; }
  halt() { docker compose stop api worker; }
  as_echoes() { docker compose run --rm --no-deps -T --entrypoint sh api -c "$@"; }
  start() { docker compose up -d --wait < /dev/null; }
  check() { docker compose exec -T api echoes-api verify-audit < /dev/null; }
fi
owner() { sql postgres "select pg_get_userbyid(datdba) from pg_database where datname = '$1'"; }
# What a restore wrote on a database that is its own: "echoes-restore <token> <sum of the backup>". It moves along when the name changes.
mark_of() { sql postgres "select coalesce(shobj_description(oid, 'pg_database'), '') from pg_database where datname = '$1'"; }
# Drops a database only if the restore with this mark made it. One without a mark is ours only when it is new and empty: the
# restore was cut off between making and marking it.
drop_own() { # name mark
  there "$1" || return 0
  local found; found=$(mark_of "$1")
  [ "$found" = "$2" ] || { [ -z "$found" ] && is_new "$1"; } ||
    die "There is a database $1 that this restore did not make. Look at it, and rename or remove it yourself."
  sql postgres "drop database $1 with (force)"
}

# Why the database "echoes" must not be replaced. Prints nothing when it is a new one of Echoes that nobody used.
in_the_way() {
  is_so postgres "select pg_get_userbyid(datdba) = 'echoes_owner' from pg_database where datname = 'echoes'" || { echo "The database echoes does not belong to echoes_owner, so Echoes did not make it. Rename or remove it yourself."; return; }
  ! is_new echoes || return 0
  if ! is_so echoes "select to_regclass('public.settings') is not null and to_regclass('public.users') is not null and to_regclass('public._sqlx_migrations') is not null" ||
    ! is_so echoes "select exists (select from public._sqlx_migrations where version = 1 and description = 'schema')"; then
    echo "The database echoes holds something that Echoes did not make. Rename or remove it yourself."; return
  fi
  if is_so echoes "select exists (select from public.settings where key = 'setup_done') or exists (select from public.users)"; then
    echo "This installation is already in use. Restore only into a new one."; return
  fi
  # The list has to be the one that the migrations make. Nothing is taken for harmless because nobody thought of it.
  local said more less; said=$(sql echoes "$objects") || { echo "The database server gave no answer to a question about its database echoes. Nothing is assumed, so this ends here."; return; }
  more=$(LC_ALL=C comm -13 deploy/postgres/objects.txt - <<< "$said"); less=$(LC_ALL=C comm -23 deploy/postgres/objects.txt - <<< "$said")
  if [ -n "$more" ]; then
    echo "The database echoes holds $(head -n 1 <<< "$more") ($(wc -l <<< "$more") in all), which this version of Echoes does not make. Rename or remove that database yourself."; return
  elif [ -n "$less" ]; then
    echo "The database echoes lacks $(head -n 1 <<< "$less") ($(wc -l <<< "$less") in all), which this version of Echoes makes. If an older version made it, start this version once, and then the same command again. Otherwise rename or remove it yourself."; return
  fi
  said=$(sql echoes "$rows" 2>&1) || { said=$(sed -n 's/^ERROR: *//p' <<< "$said"); echo "${said:-The database echoes could not be looked at.}"; }
}
# The same for the database "authentik" of single sign-on. Authentik fills a new one by itself: its first administrator, the account for
# visitors, and one for each outpost, the only ones of that type. Everybody else was entered by a person.
sso_in_the_way() {
  there authentik || return 0
  is_so postgres "select pg_get_userbyid(datdba) = 'authentik' from pg_database where datname = 'authentik'" || { echo "The database authentik does not belong to the role authentik. Rename or remove it yourself."; return; }
  ! is_new authentik || return 0
  is_so authentik "select to_regclass('public.authentik_core_user') is not null" || { echo "The database authentik holds something that Authentik did not make. Rename or remove it yourself."; return; }
  ! is_so authentik "select exists (select from public.authentik_core_user where username not in ('akadmin', 'AnonymousUser') and type <> 'internal_service_account')" ||
    echo "Single sign-on is already in use here: its database authentik holds people. A restore would put them out of service. Use a new installation, or rename this database yourself."
}
# Echoes writes into these tables before anybody has set it up. Any other row stops the restore.
rows=$(cat <<'SQL'
do $body$
declare t text; n bigint;
begin
  for t in select c.oid::regclass::text from pg_class c where c.relkind = 'r' and c.relnamespace = 'public'::regnamespace and c.relname not in ('settings', '_sqlx_migrations', 'templates',
      'system_events', 'worker_heartbeats', 'audit_log', 'audit_checkpoints', 'audit_marks', 'alerts', 'mail_outbox', 'sign_in_failures', 'auth_tickets', 'oidc_flows', 'backup_holds') loop
    execute format('select count(*) from (select 1 from %s limit 1) x', t) into n;
    if n > 0 then raise exception 'The table % in the database echoes already holds data. Restore only into a new installation.', t; end if;
  end loop;
end $body$
SQL
)

# Phase 1. Everything that can be wrong shows here, before anything is touched.
whole "$from" || die "The backup $from $why. Use another one."
opens "$from/database.gpg" || die "The passphrase does not open this backup, or its database is damaged."
unseal "$from/files.gpg" | tar --numeric-owner -tvf - > "$keys/there" || die "The files in this backup are damaged."
sso=""
if [ $with_sso = with ]; then
  if [ -n "${ECHOES_BARE:-}" ]; then echo "This backup also holds the accounts of the single sign-on that comes with the Docker installation. There is none here, so they are left out."
    left_out+="NOT RESTORED: the accounts of single sign-on. This installation has none of its own. "
  else
    opens "$from/sso-database.gpg" && unseal "$from/sso-secret.gpg" > "$keys/sso-secret" && [ -s "$keys/sso-secret" ] ||
      die "The part for single sign-on in this backup is damaged."
    sso=1; secrets=$(secrets_folder) || die "It is not known where the secrets are."; [ -d "$secrets" ] && [ -w "$secrets" ] || die "The folder of the secrets, $secrets, is missing or cannot be written."
  fi
fi
[ -n "${ECHOES_BARE:-}" ] || docker compose up -d --wait postgres < /dev/null
unseal "$from/database.gpg" | named_files > "$keys/named" || die "The database in this backup is damaged."
missing_files "$keys/named" "$keys/there" > "$keys/missing"
if [ -s "$keys/missing" ]; then
  echo "This backup is not whole. $(wc -l < "$keys/missing") files that its database names are not in it:" >&2; head -n 20 "$keys/missing" >&2
  [ "${ECHOES_INCOMPLETE:-}" = 1 ] || die "Use another backup. If there is none, set ECHOES_INCOMPLETE=1 to restore this one all the same: these files stay lost."
  echo "ECHOES_INCOMPLETE=1 is set, so it is restored all the same. These files are lost." >&2
  left_out+="NOT RESTORED: $(wc -l < "$keys/missing") files that were missing in the backup. What they belong to cannot be opened. "
fi
sum=$(sha256sum < "$from/SHA256SUMS" | cut -c1-64)
is_so postgres "select count(*) = 2 from pg_roles where rolname in ('echoes_owner', 'echoes_app')" || die "The roles of Echoes are missing in this database server. Install Echoes first."

holds="the database, the files, and the accounts and the key of single sign-on"; [ $with_sso = with ] || holds="the database and the files, and nothing of single sign-on"
echo "This backup, ${from##*/}, holds $holds."
[ -n "$noted" ] || echo "Version 0.1.0 made it, which did not write down whether single sign-on belongs to a backup. So this goes by the files that are there."
token=""; placed=""
if there echoes; then
  found=$(mark_of echoes)
  [[ $found =~ ^echoes-restore\ ([0-9a-f]{32})\ ([0-9a-f]{64})$ ]] && [ "$(owner echoes)" = echoes_owner ] && [ "${BASH_REMATCH[2]}" = "$sum" ] && placed=1 token=${BASH_REMATCH[1]}
  if [ -z "$placed" ]; then reason=$(in_the_way); [ -z "$reason" ] || die "$reason"; fi
fi
if [ -n "$sso" ] && [ -z "$placed" ]; then
  is_so postgres "select exists (select from pg_roles where rolname = 'authentik')" || die "The role authentik is missing in this database server. deploy/postgres/10-roles.sh shows how it is made."
  reason=$(sso_in_the_way); [ -z "$reason" ] || die "$reason"
fi

# Phase 2.
if [ -n "$placed" ]; then
  echo "This backup is already in place. It is started and checked."
else
  if [ -f $state ]; then
    [[ $(cat $state) =~ ^([0-9a-f]{32})\ ([0-9a-f]{64})$ ]] || die "$state is damaged. If no database is called echoes_restore_..., remove it."
    token=${BASH_REMATCH[1]}; mark="echoes-restore $token ${BASH_REMATCH[2]}"
    drop_own "echoes_restore_$token" "$mark"; drop_own "echoes_restore_sso_$token" "$mark"
  fi
  # A new name each time. It is written down before the database is made.
  token=$(openssl rand -hex 16); mark="echoes-restore $token $sum"; new="echoes_restore_$token"; new_sso="echoes_restore_sso_$token"
  # What is here now is kept under these names. A look at it can miss something, so none of it is ever removed.
  aside="_before_$(date -u +%Y%m%dt%H%M%S)_${token:0:8}"
  for name in "$new" "$new_sso" "echoes$aside" "authentik$aside"; do ! there "$name" || die "There is already a database $name."; done
  echo "$token $sum" > $state.new; sync $state.new; mv $state.new $state
  step=stopping; halt < /dev/null; step=loading
  # Somebody may have set it up in the meantime.
  if there echoes; then reason=$(in_the_way); [ -z "$reason" ] || die "$reason"; fi
  sql postgres "create database $new owner echoes_owner"
  sql postgres "comment on database $new is '$mark'; revoke all on database $new from public; grant connect on database $new to echoes_app"
  unseal "$from/database.gpg" | load "$new"
  if [ -n "$sso" ]; then
    sql postgres "create database $new_sso owner authentik"
    sql postgres "comment on database $new_sso is '$mark'; revoke all on database $new_sso from public"
    unseal "$from/sso-database.gpg" | load "$new_sso" --no-owner --role=authentik
  fi
  # What the old server knew about its last backup says nothing about this one, which has made none yet.
  unseal "$from/files.gpg" | as_echoes 'tar -C "$0" -xf - && rm -f "$0/last_backup.json"' "$data"

  # An installation that ran here before with another key has left signed heads of its own. They say nothing about the restored log and
  # would raise an alarm for ever. They are kept, but aside. As the Echoes user, who owns the folder: root must not follow links in it.
  signer=$(sql "$new" "select value->>'fingerprint' from settings where key='signing_key'")
  [ -z "$signer" ] || as_echoes '
    cd "$0" || exit 1
    if [ -L before-restore ] || { [ -e before-restore ] && [ ! -d before-restore ]; }; then
      echo "before-restore in the folder of the audit heads is not a folder. Look at it before you go on." >&2; exit 1
    fi
    to="before-restore/$(date -u +%Y%m%dT%H%M%SZ)"; n=0; mkdir -p before-restore || exit 1
    for f in heads-*.json; do
      if [ ! -f "$f" ] || [ -L "$f" ]; then continue; fi
      said=$(cat "$f") || { echo "$f in the folder of the audit heads cannot be read." >&2; exit 1; }
      case $said in
        *"\"key_fingerprint\": \"$1\""*) ;;
        *"\"key_fingerprint\": \""*)
          # The folder has to be a new one, so that nothing in it is replaced.
          if [ $n = 0 ]; then mkdir "$to" || exit 1; fi
          mv "$f" "$to/" || exit 1; n=$((n + 1));;
      esac
    done
    [ $n = 0 ] || echo "$n files of audit heads signed by another installation were moved to $to."
  ' "$heads" "$signer" < /dev/null

  # Echoes writes this into its audit log when it starts.
  sql "$new" "insert into settings (key, value) values ('restored', jsonb_build_object('at', to_char(now() at time zone 'utc', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'), 'backup_sha256', '$sum')) on conflict (key) do update set value = excluded.value"
  # The hold of the backup that this is a copy of.
  if is_so "$new" "select to_regclass('public.backup_holds') is not null"; then sql "$new" "delete from backup_holds"; fi

  # All names change in one transaction: the restored databases are in place completely or not at all. The mark moves along and says
  # from here on that this backup is in place, but not checked yet.
  swap=""
  if there echoes; then swap="alter database echoes rename to echoes$aside; "; fi
  if [ -n "$sso" ]; then
    docker compose --profile sso stop authentik-server authentik-worker < /dev/null
    # Somebody may have been entered in the meantime.
    reason=$(sso_in_the_way); [ -z "$reason" ] || die "$reason"
    if there authentik; then swap+="alter database authentik rename to authentik$aside; "; fi
    swap+="alter database $new_sso rename to authentik; "
  fi
  # The answer can get lost after it was done. Then only a look can tell.
  step=unsure
  if ! sql postgres "${swap}alter database $new rename to echoes"; then
    found=""; if there echoes; then found=$(mark_of echoes); fi
    [ "$found" = "$mark" ] || { step=loading; exit 1; }
  fi
fi

# Phase 3.
step=placed
if [ -n "$sso" ] && ! cmp -s "$keys/sso-secret" "$secrets/authentik_secret_key"; then
  key="$secrets/authentik_secret_key"
  if [ -s "$key" ]; then
    # Under its name only when it is complete, and never over another one.
    if [ ! -e "$key.before-$token" ]; then cp -p "$key" "$key.before-$token.new"; sync "$key.before-$token.new"; mv -T "$key.before-$token.new" "$key.before-$token"; fi
    cmp -s "$key" "$key.before-$token" || die "$key.before-$token is not the key that is here now. Look at both before you go on."
    echo "The key of the single sign-on that was here is kept as $key.before-$token."
  fi
  fresh=$(mktemp "$key.XXXXXX"); cat "$keys/sso-secret" > "$fresh"; chmod 444 "$fresh"; sync "$fresh"; mv -fT "$fresh" "$key"
fi
start
check
if [ -n "$sso" ]; then step=sso; docker compose --profile sso up -d --wait authentik-server authentik-worker < /dev/null; fi
step=finished
kept=$(sql postgres "select string_agg(datname, ' and ' order by datname desc) from pg_database where datname ~ '^(echoes|authentik)_before_[0-9t]+_${token:0:8}$'")
rm -f $state
# The mark goes last. Until then the same command goes on, and after it there is nothing left to do.
sql postgres "${sso:+comment on database authentik is null; }comment on database echoes is null"
[ -z "$kept" ] || echo "What was here before is kept in the database $kept. Look at it, and drop it when nobody needs it."
echo "Restore finished and every audit chain was checked. Echoes has made no backup here yet: set up the daily one."
[ -z "$left_out" ] || echo "$left_out" >&2
