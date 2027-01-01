#!/usr/bin/env bash
# Creates secrets and .env for a new installation. Never overwrites anything that exists.
# Usage: deploy/init.sh <host> [https://<address that people type>]
# The second one is needed when it is not https://<host>:8443, for example behind a router that forwards port 443.
set -euo pipefail; shopt -s inherit_errexit; unset CDPATH      # with it cd may go somewhere else
here=$(dirname "$0"); cd "$here/.."      # in two steps: if the first one fails, "/.." would be the root of this machine
. deploy/settings.sh
stop() { echo "$*" >&2; exit 1; }
# Everything that is there already is looked at first. If something is not right, nothing is made.
if [ -e .env ] || [ -L .env ]; then [ -s .env ] || stop ".env is there, but it is empty. Put the right one back. If this installation was never used, remove it and start again."; fi
is_port() { [[ $1 =~ ^[1-9][0-9]{0,4}$ ]] && [ "$1" -le 65535 ]; }
port=$(chosen ECHOES_HTTPS_PORT .env 8443); is_port "$port" || stop "ECHOES_HTTPS_PORT is '$port'. It has to be the number of a port, from 1 to 65535."
host="${1-localhost}"; public="${2-https://$host:$port}"; public="${public%/}"
[[ $host =~ ^[A-Za-z0-9.:-]+$ ]] && [[ $public =~ ^https://[][A-Za-z0-9.:-]+$ ]] || stop "Usage: deploy/init.sh <host> [https://<address that people type>]"
[[ ! ${public#https://} =~ :([^]:]*)$ ]] || is_port "${BASH_REMATCH[1]}" || stop "The address $public ends with a port that there is not. It has to be from 1 to 65535."
DB_HOST="${DB_HOST-postgres:5432}"; [[ $DB_HOST =~ ^[][A-Za-z0-9.:_-]+$ ]] || stop "DB_HOST is '$DB_HOST'. It has to be <host>:<port>, or must not be set."
# The same folders that Compose takes. Another one would get a master key of its own, and nobody would know which one counts.
S=$(chosen ECHOES_SECRETS_DIR .env secrets); H=$(chosen ECHOES_HEADS_FOLDER .env ./audit-heads); is=$(setting .env ECHOES_PUBLIC_URL)
# Compose takes a folder without ./ or / in front for the name of a volume, and a colon for the end of the name.
[[ $H != *:* ]] || stop "ECHOES_HEADS_FOLDER is '$H'. There must be no colon in it."
case $H in /* | ./* | ../*) ;; *) [ -n "${ECHOES_HEADS_FOLDER+set}" ] || stop "ECHOES_HEADS_FOLDER in .env is '$H'. Write ./$H, or Compose takes it for the name of a volume."; H=./$H;; esac
rest="authentik_secret_key setup_token master_key database_url database_owner_url"
names="db_admin_password db_owner_password db_app_password worker_secret pii_secret metrics_token oidc_client_secret authentik_db_password authentik_admin_password grafana_admin_password"
# These two folders get other rights. So they have to be new or empty, or hold something that this script or Echoes put there.
for d in "$S" "$H"; do
  [ -e "$d" ] || [ -L "$d" ] || continue
  [ -d "$d" ] || stop "$d is not a folder."
  [ "$d" = "$S" ] || [ "$(stat -c %u "$d")" != 10001 ] || continue
  has=$(find "$d/" -mindepth 1 -maxdepth 1 -printf '%f\n') || stop "$d cannot be listed."
  # Whole names only: the secrets, what this script and a restore leave beside them, other master keys (see below), and the files of heads.
  ours="$names $rest"; ours="${ours// /|}"; ours="$ours|\.($ours)\.[A-Za-z0-9]{6}|master_key\..*|authentik_secret_key\.([A-Za-z0-9]{6}|before-[0-9a-f]{32}(\.new)?)"
  [ "$d" = "$S" ] || ours='before-restore|heads-[0-9]{4}-[0-9]{2}-[0-9]{2}(-[0-9]{9})?\.json'
  [ -z "$has" ] || grep -qxE "$ours" <<< "$has" || stop "The folder $d holds other things, and nothing of Echoes. Nothing in it was changed. Name one that Echoes has for itself."
done
for s in $names $rest; do
  [ -e "$S/$s" ] || [ -L "$S/$s" ] || continue
  value=$(cat "$S/$s") || stop "$S/$s cannot be read."
  [[ $value =~ ^[^[:space:]]+$ ]] || stop "$S/$s is there, but it is empty or has blanks or Windows line ends in it. It was not changed. Put the right one back. Only if this installation was never used, remove the file and start again."
done
# Without its key what is stored cannot be read. A new one beside an old one would look as if all were well.
if [ -d "$S" ] && [ ! -e "$S/master_key" ]; then
  others=$(find "$S" -maxdepth 1 -name 'master_key.*')
  [ -z "$others" ] || stop "$S/master_key is missing, but there are others:" $others "- put the one in use back under that name."
fi
umask 077
mkdir -p "$S"
fresh=""; trap '[ -z "$fresh" ] || rm -f "$fresh"' EXIT
rnd() { openssl rand -hex "${1:-24}"; }
# Only what is missing is made, and it gets its name only when it is complete. An empty value means that the program that should make it failed.
place() { sync "$fresh"; mv -nT "$fresh" "$1" || true; [ ! -e "$fresh" ] || stop "$1 could not be put in place, or somebody else made it in the meantime. Start again."; fresh=""; }
put() {
  [ ! -e "$S/$1" ] || return 0
  [ -n "$2" ] || stop "$S/$1 could not be made. Is openssl installed?"
  fresh=$(mktemp "$S/.$1.XXXXXX"); printf '%s' "$2" > "$fresh"; place "$S/$1"
}
for s in $names; do put "$s" "$(rnd)"; done
put authentik_secret_key "$(rnd 40)"
put setup_token "$(rnd 12)"
put master_key "$(openssl rand -base64 32)"
app=$(cat "$S/db_app_password"); owner=$(cat "$S/db_owner_password"); setup=$(cat "$S/setup_token")
put database_url "postgres://echoes_app:$app@$DB_HOST/echoes"
put database_owner_url "postgres://echoes_owner:$owner@$DB_HOST/echoes"
# The folder is closed to other users; the files are readable so that non-root containers can read their mounts.
chmod 700 "$S"; (cd "$S"; chmod 444 $names $rest)
# Daily signed heads of the audit log. The service (uid 10001) writes them; keep a copy on another machine.
mkdir -p "$H"; heads=ready
if [ "$(id -u)" -eq 0 ]; then chmod 750 "$H"; chown 10001 "$H"
elif [ "$(stat -c %u "$H")" != 10001 ]; then
  # Only root can give a folder away. An access list does as well, where there are any.
  chmod 750 "$H"; setfacl -m u:10001:rwx "$H" 2> /dev/null || heads=closed
fi
if [ ! -e .env ] && [ "$S" = secrets ]; then
  # What was set for this command only has to stand in there, or Compose would take the usual values later.
  is=$public; fresh=$(mktemp .env.XXXXXX)
  sed -e "s|^ECHOES_HOST=.*|ECHOES_HOST=$host|" -e "s|^ECHOES_PUBLIC_URL=.*|ECHOES_PUBLIC_URL=$public|" -e "s|^ECHOES_HTTPS_PORT=.*|ECHOES_HTTPS_PORT=$port|" .env.example > "$fresh"
  [ "$H" = ./audit-heads ] || printf 'ECHOES_HEADS_FOLDER="%s"\n' "$H" >> "$fresh"
  place .env
fi
if [ "${is%/}" != "$public" ]; then
  echo "NOTE: the address $public was not written down. .env is there already or belongs to another folder of secrets, and it is never changed: look at ECHOES_HOST and ECHOES_PUBLIC_URL there."
fi
echo "Setup code for the first administrator: $setup"
echo
echo "IMPORTANT: copy $S/master_key to a safe place, away from the backups."
echo "Without it nothing in Echoes can be read again. With it and a backup, everything can."
if [ $heads = closed ]; then
  echo >&2
  echo "NOT READY YET: Echoes runs as user 10001, and it is not certain that it can write into $H, where it saves the signed heads of the audit log. Run" >&2
  echo "    sudo chown 10001 '$(realpath "$H")'" >&2
  echo "and then this script again. It keeps everything that it made." >&2
  exit 1
fi
