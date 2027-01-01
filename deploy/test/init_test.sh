#!/usr/bin/env bash
# Tries deploy/init.sh without root, as another user and with a public address of its own. Needs root and an account "nobody".
# Then what docs/OPERATIONS.md says about a new master key and about the bundle, on a fresh copy. Docker is only asked to read compose.yaml.
set -euo pipefail
here="$(cd "$(dirname "$0")/../.." && pwd)"; T=$(mktemp -d /tmp/echoes-init.XXXXXX); trap 'rm -rf "$T"' EXIT
bad() { echo "NOT AS IT SHOULD BE: $*" >&2; exit 1; }
new() { rm -rf "$T/i" "$T/bin"; mkdir "$T/i" "$T/bin"; tar -C "$here" -cf - .env.example deploy/init.sh deploy/settings.sh | tar -C "$T/i" -xf -; chmod 755 "$T"; chown -R nobody "$T/i"; }
init() { env -u ECHOES_SECRETS_DIR -u ECHOES_HEADS_FOLDER -u ECHOES_HTTPS_PORT "$@"; }
as_nobody() { init setpriv --reuid nobody --regid nogroup --clear-groups env PATH="$T/bin:$PATH" "$T/i/deploy/init.sh" "$@"; }
can_write() { setpriv --reuid 10001 --regid 10001 --clear-groups sh -c "touch '$T/i/audit-heads/x' && rm '$T/i/audit-heads/x'" 2> /dev/null; }

# Authentik opens file:// only for its own settings. Its first password, and what our blueprint reads with !Env, it takes as they stand:
# the text file:///run/... would then be the password of akadmin in every installation.
literal="AUTHENTIK_BOOTSTRAP_[A-Z_]+$(grep -oE '!Env \[?[A-Z_]+' "$here/deploy/authentik/echoes.yaml" | sed 's/.*[^A-Z_]/|/' | sort -u | tr -d '\n')"
! grep -nE "^ *($literal): *[\"']?file:" "$here/compose.yaml" || bad "Authentik does not open this file, but takes the text itself"

new; chmod 755 "$T/i"; init "$T/i/deploy/init.sh" case.example https://case.example > /dev/null
can_write || bad "as root: the service cannot save the heads"
grep -qx 'ECHOES_PUBLIC_URL=https://case.example' "$T/i/.env" || bad "the address has a port"

# Access lists do not work: it has to stop and say what to do, and go on after that.
new; chmod 755 "$T/i"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/setfacl"; chmod 755 "$T/bin/setfacl"
if said=$(as_nobody case.example 2>&1); then bad "it says that all is well: $said"; fi
grep -qF "sudo chown 10001 '$T/i/audit-heads'" <<< "$said" || bad "it does not say what to do: $said"
grep -qx 'ECHOES_PUBLIC_URL=https://case.example:8443' "$T/i/.env" || bad "the usual address changed"
key=$(cat "$T/i/secrets/master_key"); chown 10001 "$T/i/audit-heads"
as_nobody case.example > /dev/null || bad "it does not go on"
can_write || bad "the service cannot save the heads"
[ "$key" = "$(cat "$T/i/secrets/master_key")" ] || bad "the master key changed"

# Where they work, nothing has to be done. A second run must not take the right away again.
if command -v setfacl > /dev/null; then
  new; chmod 755 "$T/i"
  if as_nobody case.example > /dev/null 2>&1; then as_nobody case.example > /dev/null; can_write || bad "the access list does not reach"; fi
fi
for wrong in 'a b' 'x|y'; do new; ! init "$T/i/deploy/init.sh" "$wrong" > /dev/null 2>&1 || bad "it takes the host '$wrong'"; done

# A program that fails must not leave empty secrets, nor half a .env, that a second run would take for good.
new; printf '#!/bin/sh\nexit 1\n' > "$T/bin/openssl"; chmod 755 "$T/bin/openssl"
! PATH="$T/bin:$PATH" init "$T/i/deploy/init.sh" case.example > /dev/null 2>&1 || bad "it does not notice that openssl fails"
[ -z "$(find "$T/i/secrets" -type f)" ] || bad "it left secrets: $(ls "$T/i/secrets")"
new; printf '#!/bin/sh\nhead -c 20 .env.example; exit 1\n' > "$T/bin/sed"; chmod 755 "$T/bin/sed"
! PATH="$T/bin:$PATH" init "$T/i/deploy/init.sh" case.example > /dev/null 2>&1 || bad "it does not notice that .env was cut off"
[ ! -e "$T/i/.env" ] || bad "it left half a .env"

# What .env says about the folders counts here, too, and there is one way to write it.
new; printf 'ECHOES_SECRETS_DIR="my keys"\nECHOES_HEADS_FOLDER=./ends\nECHOES_PUBLIC_URL=https://case.example/\n' > "$T/i/.env"
said=$(init "$T/i/deploy/init.sh" case.example https://case.example); ! grep -q NOTE <<< "$said" || bad "it does not know its own address: $said"
[ -s "$T/i/my keys/master_key" ] && [ -d "$T/i/ends" ] && [ ! -e "$T/i/secrets" ] && [ ! -e "$T/i/audit-heads" ] || bad "other folders than those of .env: $(ls "$T/i")"
refused() { # what text, and then what is said
  local said; ! said=$(init "${@:3}" 2>&1) || bad "it takes $1"; grep -qF -- "$2" <<< "$said" || bad "$1: it says $said"
}
for wrong in '=""' "=''" '=' '=" "' '=$HOME/x' "='x" '=x # y' ': x' ' = x' '=x\r'; do
  new; printf "A=1\nECHOES_SECRETS_DIR$wrong\n" > "$T/i/.env"; refused "$wrong" "Line 2 of .env" "$T/i/deploy/init.sh" case.example; [ ! -e "$T/i/secrets" ] || bad "it made secrets with $wrong"
done
new; refused "an empty setting for the command" "ECHOES_SECRETS_DIR is set" ECHOES_SECRETS_DIR= "$T/i/deploy/init.sh" case.example
new; refused "an empty host" "Usage" "$T/i/deploy/init.sh" ""
new; touch "$T/i/.env"; refused "an empty .env" "it is empty" "$T/i/deploy/init.sh" case.example; [ ! -e "$T/i/secrets" ] || bad "it made secrets beside an empty .env"

# Nothing that is there is ever replaced, also when it is empty.
new; init "$T/i/deploy/init.sh" case.example > /dev/null; cp -a "$T/i" "$T/first"
for file in "$T"/first/secrets/*; do for content in '' '\n' ' \n' 'abc\r\n'; do
  rm -rf "$T/i"; cp -a "$T/first" "$T/i"; f="$T/i/secrets/${file##*/}"; chmod 600 "$f"; printf "$content" > "$f"; was=$(cat "$T"/i/secrets/* "$T/i/.env" | sha256sum)
  refused "'$content' in ${file##*/}" "secrets/${file##*/} is there, but" "$T/i/deploy/init.sh" case.example
  [ "$was" = "$(cat "$T"/i/secrets/* "$T/i/.env" | sha256sum)" ] || bad "it changed something: '$content' in ${file##*/}"
done; done

# What was set for the first run only is in .env afterwards.
new; init ECHOES_HTTPS_PORT=18443 ECHOES_HEADS_FOLDER=ends "$T/i/deploy/init.sh" case.example > /dev/null
for line in ECHOES_PUBLIC_URL=https://case.example:18443 ECHOES_HTTPS_PORT=18443 'ECHOES_HEADS_FOLDER="./ends"'; do grep -qxF "$line" "$T/i/.env" || bad "$line is not in .env"; done
said=$(init "$T/i/deploy/init.sh" case.example); ! grep -q NOTE <<< "$said" && [ ! -e "$T/i/audit-heads" ] || bad "it forgot what it wrote down: $said"
# Compose has to mount the same folder, and not a volume of that name.
cp "$here/compose.yaml" "$T/i/"; read_by_compose() { (cd "$T/i" && env -u COMPOSE_FILE -u COMPOSE_PROJECT_NAME -u ECHOES_HEADS_FOLDER docker compose -f compose.yaml config --format json) | python3 -c '
import json, sys
print(*(v["type"] + " " + v["source"] for v in json.load(sys.stdin)["services"]["api"]["volumes"] if v["target"] == "/heads"))'; }
[ "$(read_by_compose)" = "bind $T/i/ends" ] || bad "Compose mounts $(read_by_compose)"
new; for wrong in ends '~/ends' ./a:b; do echo "ECHOES_HEADS_FOLDER=$wrong" > "$T/i/.env"; refused "the folder $wrong" ECHOES_HEADS_FOLDER "$T/i/deploy/init.sh" case.example; done
[ ! -e "$T/i/secrets" ] || bad "it made secrets"
for file in "$here/.env.example" "$here/deploy/test/test.env"; do (. "$here/deploy/settings.sh"; setting "$file" ECHOES_PUBLIC_URL > /dev/null) || bad "it does not read $file"; done
sed -n '/> $new\/echoes.env <<EOF/,/^EOF/p' "$here/deploy/bare-metal/install.sh" | sed '1d;$d; s/\$[a-z]*/abc=/' > "$T/echoes.env"
[ "$(. "$here/deploy/settings.sh"; setting "$T/echoes.env" ECHOES_HEADS_DIR)" = /var/lib/echoes-heads ] || bad "it does not read what install.sh writes"
new; init ECHOES_HTTPS_PORT=65535 "$T/i/deploy/init.sh" case.example > /dev/null || bad "it refuses the port 65535"
new; for port in 0 65536 99999 443x; do refused "an address with the port $port" "port" "$T/i/deploy/init.sh" case.example "https://case.example:$port"; done
for port in '' 0 https 65536 99999 123456; do refused "the port '$port'" ECHOES_HTTPS_PORT "ECHOES_HTTPS_PORT=$port" "$T/i/deploy/init.sh" case.example; done
[ ! -e "$T/i/secrets" ] && [ ! -e "$T/i/.env" ] || bad "it made something with a wrong port"

# Folders that somebody else uses keep their rights.
for name in ECHOES_SECRETS_DIR ECHOES_HEADS_FOLDER; do
  new; mkdir "$T/i/other"; touch "$T/i/other/letter"; chmod 755 "$T/i/other"; was=$(stat -c '%a %u' "$T/i/other")
  refused "a folder of others for $name" "holds other things" "$name=./other" "$T/i/deploy/init.sh" case.example; [ "$was" = "$(stat -c '%a %u' "$T/i/other")" ] && [ ! -e "$T/i/secrets" ] || bad "it changed something"
  rm "$T/i/other/letter"; rmdir "$T/i/other"; touch "$T/i/other"; refused "a file for $name" "is not a folder" "$name=./other" "$T/i/deploy/init.sh" case.example
done
# Only whole names count. A name that begins like one of ours says nothing.
alone() { new; mkdir "$T/i/other"; echo word > "$T/i/other/$1"; chmod 755 "$T/i/other"; }
for name in master_key_notes.txt setup_token.txt database_url.old .setup_token.notes authentik_secret_key.before-me; do
  alone "$name"; refused "a folder with $name" "holds other things" ECHOES_SECRETS_DIR=./other "$T/i/deploy/init.sh" case.example; [ "$(ls -A "$T/i/other")" = "$name" ] && [ "$(stat -c %a "$T/i/other")" = 755 ] || bad "it changed something beside $name"
done
for name in heads-notes.txt heads-2026-01-02.json.old before-restore.txt; do
  alone "$name"; refused "a folder with $name" "holds other things" ECHOES_HEADS_FOLDER=./other "$T/i/deploy/init.sh" case.example; [ "$(stat -c %a "$T/i/other")" = 755 ] || bad "it changed something beside $name"
done
for name in setup_token .setup_token.aB3dE6 authentik_secret_key.aB3dE6 "authentik_secret_key.before-$(printf '%032d' 7)"; do
  alone "$name"; init ECHOES_SECRETS_DIR=./other "$T/i/deploy/init.sh" case.example > /dev/null || bad "it refuses its own folder with $name"
done
alone master_key.old; refused "a folder with master_key.old" "master_key is missing" ECHOES_SECRETS_DIR=./other "$T/i/deploy/init.sh" case.example
for name in before-restore heads-2026-01-02.json heads-2026-01-02-101500123.json; do
  alone "$name"; init ECHOES_HEADS_FOLDER=./other "$T/i/deploy/init.sh" case.example > /dev/null || bad "it refuses its own folder with $name"
done
new; (cd "$T/i"; init CDPATH=/tmp:/ deploy/init.sh case.example > /dev/null); [ -s "$T/i/.env" ] || bad "CDPATH leads it somewhere else"

# Without Docker only what the service reads counts, and nothing is guessed.
folder() { env "${@:2}" bash -c '. "$0"; service_folder "$1" ECHOES_DATA_DIR' "$here/deploy/settings.sh" "$T/echoes.env" 2>&1; }
for line in A=1 ECHOES_DATA_DIR=./storage ECHOES_DATA_DIR=storage ECHOES_DATA_DIR=; do echo "$line" > "$T/echoes.env"; ! said=$(folder x A=1) || bad "it takes $line: $said"; done
echo ECHOES_DATA_DIR=/srv/echoes > "$T/echoes.env"; [ "$(folder x A=1)" = /srv/echoes ] && [ "$(folder x ECHOES_DATA_DIR=/srv/echoes)" = /srv/echoes ] || bad "it does not take /srv/echoes"
for other in '' /srv/other ./x; do ! said=$(folder x "ECHOES_DATA_DIR=$other") || bad "it takes '$other' beside /srv/echoes: $said"; done
grep -qx WorkingDirectory=/var/lib/echoes "$here/deploy/bare-metal/echoes-api.service" || bad "the service runs in /"

# Setting up the daily backup a second time must not take the settings or the passphrase away.
setup=$(grep -E '/etc/echoes/backup(\.env|-passphrase)( |$)' "$here/docs/OPERATIONS.md" | grep 'sudo install' | sed "s|/etc/echoes|$T/etc|g; s/sudo //g"); [ "$(wc -l <<< "$setup")" = 2 ] || bad "the README changed: $setup"
mkdir "$T/etc"; cd "$here"; bash -ec "$setup"; [ -s "$T/etc/backup.env" ] && [ "$(wc -c < "$T/etc/backup-passphrase")" = 45 ] || bad "the README's lines make no settings"
echo mine >> "$T/etc/backup.env"; was=$(cat "$T"/etc/* | sha256sum); bash -ec "$setup"; [ "$was" = "$(cat "$T"/etc/* | sha256sum)" ] || bad "the second time took something away"; cd /

# Two new master keys within one second: the README's own lines may stop, but must not lose a key.
rotate=$(sed -n '/secrets\/master_key\.until-/,/^docker compose up/p' "$here/docs/OPERATIONS.md" | sed '$d'); [ -n "$rotate" ] || bad "the README changed"
mkdir -p "$T/k/secrets"; cd "$T/k"; date() { echo 2026-01-01-000000; }; export -f date
echo one > secrets/master_key; echo two > secrets/master_key.new; bash -c "$rotate"; [ "$(cat secrets/master_key)" = two ] || bad "the new key is not in place"
echo three > secrets/master_key.new; ! bash -c "$rotate" 2> /dev/null || bad "it says that it worked"
[ "$(cat secrets/* | sort | tr '\n' ' ')" = "one three two " ] || bad "a key is lost: $(cat secrets/*)"
unset -f date; cd /

# The bundle, on a copy that nobody has set up.
rm -rf "$T/i" "$T/bin"; mkdir "$T/i" "$T/bin"; tar -C "$here" -cf - compose.yaml .env.example README.md docs deploy | tar -C "$T/i" -xf -
real=$(command -v docker)
cat > "$T/bin/docker" <<SH
#!/usr/bin/env bash
case " \$* " in
  *" compose "*" config "*) [ ! -e "$T/broken" ] || exit 1; exec "$real" "\$@";;
  *" save "*) while [ "\$1" != -o ]; do shift; done; echo "\$*" > "\$2";;
esac
SH
chmod 755 "$T/bin/docker"; bundle() { env -u COMPOSE_FILE -u COMPOSE_PROJECT_NAME PATH="$T/bin:$PATH" "$T/i/deploy/offline-bundle.sh" "$@"; }
touch "$T/broken"; ! bundle "$T/none.tar" > /dev/null 2>&1 || bad "it packs although compose.yaml cannot be read"
rm "$T/broken"; bundle "$T/all.tar" --with-sso > /dev/null || bad "the bundle needs more than the README says"
[ ! -e "$T/none.tar" ] && [ ! -e "$T/i/.env" ] && [ ! -e "$T/i/secrets" ] || bad "it left something behind"
mkdir "$T/target"; tar -C "$T/target" -xf "$T/all.tar"; (cd "$T/target/echoes" && sha256sum -c --quiet SHA256SUMS)
grep -q echoes-pii:local "$T/target/echoes/images.tar" || bad "the private finder is missing"
grep -q echoes-offline/postgres "$T/target/echoes/images.tar" && ! grep -q 'image: "\?postgres' "$T/target/echoes/compose.yaml" || bad "the images are not in it"
sum=$(sha256sum "$T/all.tar"); ! bundle "$T/all.tar" > /dev/null 2>&1 || bad "it replaces a file"; [ "$sum" = "$(sha256sum "$T/all.tar")" ] || bad "the first bundle is gone"
echo "INIT PASSED"
