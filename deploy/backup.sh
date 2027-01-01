#!/usr/bin/env bash
# Backs up the database and the encrypted files into a new folder: <target>/echoes-<time>/
# Usage: deploy/backup.sh <target-folder> <passphrase-file>      (Docker, default)
#        ECHOES_BARE=1 deploy/backup.sh <target-folder> <passphrase-file>
# With single sign-on (profile sso) its database and its key are in the backup as well.
# Everything is encrypted before it reaches the disk. The master key is deliberately NOT included. Keep it elsewhere.
# To run it every day: deploy/backup-daily.sh. That sets ECHOES_BACKUP_COPIED to what Echoes is told about the copy.
set -euo pipefail; shopt -s inherit_errexit; unset CDPATH      # with it cd may go somewhere else
[ $# -eq 2 ] && [ -n "$1" ] && [ -n "$2" ] || { echo "Usage: deploy/backup.sh <target-folder> <passphrase-file>. No backup was made." >&2; exit 2; }
here=$(dirname "$0"); root=$(cd "$here/.." && pwd)
. "$root/deploy/backup-lib.sh"
hold=""; keys=""; work=""
# From here on Echoes hears of every end without a good backup. Nothing in here may keep it from that.
finish() {
  code=$?; trap - EXIT; trap '' INT TERM HUP; set +e
  [ -z "$hold" ] || sql echoes "delete from backup_holds where id = '$hold'" || echo "The hold on the files could not be taken back. It ends by itself." >&2
  rm -rf "$keys"; [ ! -d "$work" ] || drop "$work"
  if [ $code -ne 0 ]; then tell "$(date -u +%Y-%m-%dT%H:%M:%SZ)" false 0 as_before as_before; echo "BACKUP FAILED" >&2; fi
  exit $code
}
trap finish EXIT; trap 'exit 130' INT TERM HUP
case ${ECHOES_BACKUP_COPIED-as_before} in as_before | null | '"pending"') ;; *) echo "ECHOES_BACKUP_COPIED is only for deploy/backup-daily.sh. Do not set it." >&2; exit 1;; esac
target=$1; pass=$(realpath "$2")
# gpg takes the first line only, and an empty one would be a passphrase that everybody knows.
first=""; [ ! -f "$pass" ] || first=$(head -n 1 "$pass")
[[ $first =~ [^[:space:]] ]] || { echo "The first line of the passphrase file $pass is empty, or it cannot be read." >&2; exit 1; }
[[ $first != *$'\r' ]] || { echo "The passphrase file $pass has Windows line ends, and gpg takes the invisible sign for a part of the passphrase. Keep a copy for older backups, and remove it here: sed -i 's/\r$//'" >&2; exit 1; }
mkdir -p "$target"; target=$(cd "$target" && pwd); umask 077; cd "$root"
began=$(date -u +%s); at() { date -u -d "@$began" "$1"; }
out="$target/echoes-$(at +%Y%m%dT%H%M%SZ)"
[ ! -e "$out" ] || { echo "$out is there already" >&2; exit 1; }
mkdir "$out.unfinished"; work="$out.unfinished"; keys=$(mktemp -d)
# tar answers 1 when a file changed or went away while it was read. That happens to unfinished uploads and work files. Whether anything
# that counts is missing shows below, so that alone is no reason to throw the backup away. Anything above 1 is.
copy='tar -C "$0" -cf - . || [ $? -eq 1 ]'

# From here on Echoes leaves the file of what is disposed of on the disk until this backup is done, or 12 hours at most. The key of
# such a file is destroyed at once all the same. Without this the dump could name a file that is gone when the files are copied.
if is_so echoes "select to_regclass('public.backup_holds') is not null"; then
  hold=$(sql echoes "delete from backup_holds where until < now(); insert into backup_holds (id, until) values (gen_random_uuid(), now() + interval '12 hours') returning id")
  [ -n "$hold" ] || { echo "The files could not be held back, so this backup might lack some." >&2; exit 1; }
fi
# The database goes first: files are never changed after they are written, so every file the dump names is in the later copy.
in_postgres pg_dump -Fc echoes | seal "$work/database.gpg"
if [ -n "${ECHOES_BARE:-}" ]; then sh -c "$copy" "$data" | seal "$work/files.gpg"; else as_api "$copy" "$data" | seal "$work/files.gpg"; fi
with_sso=without
# Accounts for single sign-on. Without the key Authentik would know nobody again: it goes into the name by which Echoes knows a person.
if [ -z "${ECHOES_BARE:-}" ] && there authentik && ! is_new authentik; then
  key=$(secrets_folder); key="$key/authentik_secret_key"
  value=""; [ ! -f "$key" ] || value=$(cat "$key")
  [[ $value =~ [^[:space:]] ]] || { echo "There are accounts for single sign-on, but $key is not there or empty." >&2; exit 1; }
  in_postgres pg_dump -Fc authentik | seal "$work/sso-database.gpg"
  seal "$work/sso-secret.gpg" < "$key"
  opens "$work/sso-database.gpg"; unseal "$work/sso-secret.gpg" | cmp -s - "$key"
  with_sso=with
fi

# A copy that cannot be opened again, or that lacks a file, is not a backup.
opens "$work/database.gpg"
unseal "$work/files.gpg" | tar --numeric-owner -tvf - > "$keys/there"
unseal "$work/database.gpg" | named_files > "$keys/named"
missing_files "$keys/named" "$keys/there" > "$keys/missing"
if [ -s "$keys/missing" ]; then
  echo "$(wc -l < "$keys/missing") files that the database names are not in the storage folder, or not whole:" >&2
  head -n 20 "$keys/missing" >&2
  echo "Start it again. If it says the same, no backup works until they are back: see \"A backup says that files are missing\" in docs/OPERATIONS.md." >&2
  exit 1
fi
manifest "$work" $with_sso > "$work/SHA256SUMS"
sync "$work"/* "$work"
mv -T "$work" "$out"; sync "$target"
bytes=$(du -sb "$out" | cut -f1)
tell "$(at +%Y-%m-%dT%H:%M:%SZ)" true "$bytes" "${ECHOES_BACKUP_COPIED:-as_before}" as_before || echo "The backup itself is good." >&2
echo "$out"
