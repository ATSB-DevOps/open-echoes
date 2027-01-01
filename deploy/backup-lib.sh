# What backup.sh, backup-daily.sh and restore.sh share. Not a program of its own.
# Before use: $root is the folder of Echoes, $pass the passphrase file, $keys an empty folder of its own.
# shellcheck shell=bash

seal() { gpg --homedir "$keys" --quiet --batch --pinentry-mode loopback --passphrase-file "$pass" --symmetric --cipher-algo AES256 -o "$1"; }
unseal() { gpg --homedir "$keys" --quiet --batch --pinentry-mode loopback --passphrase-file "$pass" -d "$1"; }
opens() { local got; got=$(unseal "$1" | { head -c 5; cat > /dev/null; }) && [ "$got" = PGDMP ]; }

. "$root/deploy/settings.sh"
# These would lead psql to another server, and tar to other files.
unset TAR_OPTIONS "${!PG@}"
case ${ECHOES_BARE-1} in 1) ;; *) echo "ECHOES_BARE is '$ECHOES_BARE'. It has to be 1 for an installation without Docker, and not set for one with it." >&2; exit 1;; esac

# One of the settings of an installation without Docker. Nothing when it is not set.
bare_setting() { setting /etc/echoes/echoes.env "$1"; }
# Whether that Echoes answers that it is ready. systemd is content with a program that has begun, and with one that ends right after.
bare_ready() {
  local at; at=$(bare_setting ECHOES_BIND) || return 1; at=${at:-0.0.0.0:8400}; case $at in 0.0.0.0:* | "[::]:"*) at=127.0.0.1:${at##*:};; esac
  at=$(tr -d '[]' <<< "${at%:*}")/${at##*:}
  for _ in $(seq 60); do
    ! timeout 5 bash -c 'exec 3<> "/dev/tcp/$0" && printf "GET /readyz HTTP/1.0\r\nHost: localhost\r\n\r\n" >&3 && read -r _ code _ <&3 && [ "$code" = 200 ]' "$at" 2> /dev/null || return 0
    sleep 1
  done
  echo "Echoes does not get ready at $at. See: journalctl -u echoes-api" >&2; return 1
}

if [ -n "${ECHOES_BARE:-}" ]; then
  known=$(service_folder /etc/echoes/echoes.env ECHOES_DATA_DIR); data=$known
  in_postgres() { runuser -u postgres -- "$@"; }
  as_api() { runuser -u echoes -- sh -c "$@"; }
else
  data=/data
  in_postgres() { docker compose --project-directory "$root" exec -T -u postgres postgres "$@"; }
  as_api() { docker compose --project-directory "$root" exec -T api sh -c "$@"; }
fi
sql() { in_postgres psql -v ON_ERROR_STOP=1 -qd "$1" -Atc "$2" < /dev/null; }
# Asks a question that a database answers with true or false. Without such an answer the script ends here, also inside an "if" or a "!":
# that nothing was heard must never be taken for "there is nothing".
is_so() { # database question
  local said; said=$(sql "$1" "$2") || said=""
  case $said in t) return 0;; f) return 1;; esac
  echo "The database server gave no answer to a question about its database $1. Nothing is assumed, so this ends here." >&2; exit 1
}
there() { is_so postgres "select exists (select from pg_database where datname = '$1')"; }
# Everything that anybody made in a database, whatever its kind.
objects=$(cat "$root/deploy/postgres/objects.sql")
is_new() { is_so "$1" "select not exists (select from ($objects) x)"; }

# The files that a dumped database names, from the dump on standard input: "./blobs/<2>/<32> <bytes on the disk>" for each.
# Each piece of up to 1 MiB carries 28 bytes more on the disk (blob.rs). The rest of the dump is read, too, or its reader would fail.
named_files() {
  in_postgres sh -c 'pg_restore -a -n public -t blobs -f -; code=$?; cat > /dev/null; exit $code' | awk '
    /^COPY public\.blobs \(/ {
      list = $0; sub(/^[^(]*\(/, "", list); sub(/\).*/, "", list); n = split(list, c, ", ")
      for (i = 1; i <= n; i++) at[c[i]] = i
      if (!("id" in at) || !("size" in at) || !("deleted_at" in at)) exit
      FS = "\t"; inside = 1; next
    }
    inside && $0 == "\\." { inside = 0; whole = 1; next }
    inside && $at["deleted_at"] == "\\N" {
      id = $at["id"]; gsub("-", "", id); size = $at["size"]; pieces = int((size + 1048575) / 1048576); if (pieces < 1) pieces = 1
      printf "./blobs/%s/%s %.0f\n", substr(id, 1, 2), id, size + 28 * pieces
    }
    END { if (!whole) { print "The list of files in the database dump cannot be read." > "/dev/stderr"; exit 1 } }'
}
# Compares that list with a listing of the archive ("tar --numeric-owner -tv"). Prints the ids of files that are missing or have another size.
missing_files() {
  awk 'FILENAME == ARGV[1] { want[$1] = $2; next }
    $1 ~ /^-/ && ($6 in want) && $3 == want[$6] { delete want[$6] }
    END { for (f in want) { sub(/.*\//, "", f); print substr(f, 1, 8) "-" substr(f, 9, 4) "-" substr(f, 13, 4) "-" substr(f, 17, 4) "-" substr(f, 21) } }' "$1" "$2" | sort
}

# What SHA256SUMS of a backup has to say, made from its files as they are now. The first line says which parts belong to it, the last one
# that nothing was cut off. sha256sum -c reads over both.
manifest() { # folder with|without
  local sums files="database.gpg files.gpg"; [ "$2" = without ] || files+=" sso-database.gpg sso-secret.gpg"
  sums=$(cd "$1" && sha256sum $files) || return 1
  printf '# Echoes backup, %s single sign-on\n%s\n# complete\n' "$2" "$sums"
}
# Whether a folder is a whole backup: all of it is read now, and the two texts have to be the same, byte for byte. Otherwise $why says what is
# wrong. Sets with_sso to with|without. Version 0.1.0 wrote the sums only: noted is empty then, and either both files of single sign-on count or none.
whole() { # folder
  noted=1; with_sso=without; why="IS DAMAGED: a file is missing or cannot be read"
  if [ -e "$1/sso-database.gpg" ] || [ -e "$1/sso-secret.gpg" ]; then with_sso=with; fi
  manifest "$1" $with_sso > "$keys/is" || return 1
  if cmp -s "$keys/is" "$1/SHA256SUMS"; then return 0; fi
  noted=""; sed '1d;$d' "$keys/is" > "$keys/was" || return 1
  if cmp -s "$keys/was" "$1/SHA256SUMS"; then return 0; fi
  why="IS DAMAGED: its files are not exactly those that its SHA256SUMS names"; return 1
}
# The only way in which a backup, or a part of one, is ever removed. Files with other names stay, and then the folder stays as well.
drop() { rm -f -- "$1/SHA256SUMS" "$1/database.gpg" "$1/files.gpg" "$1/sso-database.gpg" "$1/sso-secret.gpg"; rmdir -- "$1"; }

# Tells the API what became of the backup: <time> <ok> <bytes> <copied> <old_ok>
#   copied: true, false, "pending" (a copy is to follow) or null (none is wanted). old_ok: whether the older backups are in order.
#   as_before, for both: this run says nothing about it. What was wrong before stays wrong.
# When a failure of any of the three cannot be written down (the disk is full), the last success is taken away: then Echoes says that no backup has been recorded.
report() {
  local script='umask 077; [ -d "$0" ] || exit 1; f="$0/last_backup.json"; copied=$4; old=$5; before=
    if [ -e "$f" ]; then before=$(cat "$f") || before="\"copied\":false,\"old_ok\":false"; fi
    if [ "$copied" = as_before ]; then case $before in *"\"copied\":false"* | *"\"copied\":\"pending\""*) copied=false;; *) copied=null;; esac; fi
    if [ "$old" = as_before ]; then case $before in *"\"old_ok\":false"*) old=false;; *) old=true;; esac; fi
    if printf "{\"at\":\"%s\",\"ok\":%s,\"bytes\":%s,\"copied\":%s,\"old_ok\":%s}" "$1" "$2" "$3" "$copied" "$old" > "$f.new" && sync "$f.new" && mv -f "$f.new" "$f"; then exit 0; fi
    rm -f "$f.new"; case "$2 $copied $old" in *false*) rm -f "$f" && [ ! -e "$f" ];; *) exit 1;; esac'
  as_api "$script" "$data" "$@" < /dev/null || {
    # Where the API does not run, a container of its own can write into the storage folder all the same.
    [ -z "${ECHOES_BARE:-}" ] && docker compose --project-directory "$root" run --rm --no-deps -T --entrypoint sh api -c "$script" "$data" "$@" < /dev/null; }
}
# The same, more than once. If nothing helps, the last good backup stays on the health page, and its age is what Echoes goes by.
tell() {
  local wait
  for wait in 0 3 10; do sleep $wait || true; ! report "$@" || return 0; done
  echo "ECHOES MAY NOT KNOW ABOUT THIS: it was told three times, and never confirmed. Its health page may still show what was before. It raises an alert by itself 26 hours after the last good backup began." >&2; return 1
}
# Where the secrets of the Docker installation are. Compose reads the same: what is set for the command first, then .env.
secrets_folder() {
  local s; s=$(chosen ECHOES_SECRETS_DIR "$root/.env" secrets) || return 1
  case $s in /*) echo "$s";; *) echo "$root/$s";; esac
}
