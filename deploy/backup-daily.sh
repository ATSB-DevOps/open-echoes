#!/usr/bin/env bash
# The daily backup: makes one, copies it to another place, and removes old ones. For a timer: see docs/OPERATIONS.md, "Backups by themselves".
# Usage: deploy/backup-daily.sh        settings: /etc/echoes/backup.env, or the file that ECHOES_BACKUP_SETTINGS names
# It removes something old only after the new backup and its copy have succeeded, and only when it knows everything that is there.
# Echoes hears of every end without a good backup and a good copy, from the first line on, and raises an alert. When it cannot be told,
# or this never starts, it does so by itself: 26 hours after the last good backup began, and 6 hours after one whose copy did not arrive.
set -euo pipefail; shopt -s inherit_errexit; unset CDPATH      # with it cd may go somewhere else
trap 'echo "THE DAILY BACKUP DID NOT START, AND ECHOES COULD NOT BE TOLD. It raises an alert by itself 26 hours after the last good backup began." >&2' EXIT
here=$(dirname "$0"); root=$(cd "$here/.." && pwd)
# The settings say whether this is an installation without Docker. Until they are read, Echoes is told in the way of what is on this machine.
bare=""; [ ! -f /etc/echoes/echoes.env ] || bare=1; given=${ECHOES_BARE+set}; asked=${ECHOES_BARE-}
mode() { if [ -n "$1" ]; then export ECHOES_BARE=1; else unset ECHOES_BARE; fi; }
no_bare="It has to be 1 for an installation without Docker, where there is a file /etc/echoes/echoes.env, and must not be there for one with Docker."
settings=${ECHOES_BACKUP_SETTINGS-/etc/echoes/backup.env}; [ -z "$settings" ] || settings=$(realpath -m -- "$settings"); cd "$root"
mode "$bare"
. deploy/backup-lib.sh
stage=backup; keys=""
finish() {
  code=$?; trap - EXIT; trap '' INT TERM HUP; set +e; [ -z "$keys" ] || rm -rf "$keys"
  case $stage in
    busy) echo "The backup before this one still runs, or something else holds $folder/.lock. Nothing was started." >&2;;
    backup) tell "$(date -u +%Y-%m-%dT%H:%M:%SZ)" false 0 as_before as_before; echo "THE DAILY BACKUP FAILED. Nothing old was removed." >&2;;
    copy) tell "$at" true "$bytes" false as_before; echo "THE COPY AT THE OTHER PLACE COULD NOT BE CONFIRMED, OR NONE IS SET UP. The backup itself is good. Nothing old was removed." >&2;;
    old) tell "$at" true "$bytes" "$copied" false; echo "TODAY'S BACKUP IS GOOD, BUT THE OLDER ONES ARE NOT IN ORDER. Look at the lines above." >&2;;
    telling) echo "TODAY'S BACKUP IS GOOD, and so are the older ones. Only Echoes may not know it." >&2;;
    done) exit 0;;
  esac
  [ $code -ne 0 ] || code=1
  exit $code
}
trap finish EXIT; trap 'exit 130' INT TERM HUP

[ -z "$given" ] || { [ "$asked" = 1 ] && [ -n "$bare" ]; } || { echo "ECHOES_BARE is '$asked' for this command. $no_bare" >&2; exit 1; }
[ -f "$settings" ] && [ -r "$settings" ] || { echo "The settings '$settings' cannot be read. Make them from deploy/backup/backup.env.example." >&2; exit 1; }
said=$(cat "$settings")
[[ $said != *$'\r'* ]] || { echo "$settings has Windows line ends, which would become a part of every value. Remove them: sed -i 's/\r$//' $settings" >&2; exit 1; }
# What is set to nothing is a mistake. Only what is not there at all counts as not wanted.
unset nothing "${!ECHOES_BACKUP_@}"; mode "$given"; set -a; . "$settings"; set +a; set -euo pipefail; shopt -s inherit_errexit
[ -z "${ECHOES_BARE+set}" ] || { [ "$ECHOES_BARE" = 1 ] && [ -n "$bare" ]; } || { echo "ECHOES_BARE in $settings is '$ECHOES_BARE'. $no_bare" >&2; mode "$bare"; exit 1; }
for name in "${!ECHOES_BACKUP_@}"; do
  case $name in ECHOES_BACKUP_DIR | ECHOES_BACKUP_PASSPHRASE_FILE | ECHOES_BACKUP_KEEP | ECHOES_BACKUP_COPY | ECHOES_BACKUP_CHECK) ;; *) echo "There is no setting $name. Correct the name in $settings, or take the line out." >&2; exit 1;; esac
done
. deploy/backup-lib.sh
folder=${ECHOES_BACKUP_DIR:?is not set in the settings}; pass=${ECHOES_BACKUP_PASSPHRASE_FILE:?is not set in the settings}
keep=${ECHOES_BACKUP_KEEP-14}; copy=${ECHOES_BACKUP_COPY-}
[[ $folder =~ ^/.*[^[:space:]]$ ]] && [[ $pass == /* ]] || { echo "ECHOES_BACKUP_DIR and ECHOES_BACKUP_PASSPHRASE_FILE have to begin with /, and the folder must not end with a blank." >&2; exit 1; }
[[ $keep =~ ^[1-9][0-9]{0,3}$ ]] || { echo "ECHOES_BACKUP_KEEP has to be a number from 1 on." >&2; exit 1; }
umask 077; keys=$(mktemp -d); mkdir -p "$folder"; folder=$(cd "$folder" && pwd)
exec 9>> "$folder/.lock"      # added to, so that nothing goes should somebody have a file of this name
code=0; flock -n -E 75 9 || code=$?
if [ $code = 75 ]; then stage=busy; exit 1; fi
[ $code = 0 ] || { echo "$folder/.lock cannot be locked." >&2; exit 1; }

# The backup. Echoes knows from the moment it counts that its copy is still to come. Whatever cuts this off leaves that.
copied='"pending"'; [ "$copy" != none ] || copied=null
out=$(ECHOES_BACKUP_COPIED="$copied" "$root/deploy/backup.sh" "$folder" "$pass" 9>&-); newest=${out##*/}; time='[0-9]{8}T[0-9]{6}Z'
[ "$out" = "$folder/$newest" ] && [[ $newest =~ ^echoes-$time$ ]] && whole "$out" || { echo "The new backup cannot be read back as it was written." >&2; exit 1; }
echo "$out"
stamp=${newest#echoes-}; at="${stamp:0:4}-${stamp:4:2}-${stamp:6:5}:${stamp:11:2}:${stamp:13:3}"; bytes=$(du -sb "$out" | cut -f1)

# The copy. Every command in it has to succeed, not only the last one. A text without a command would succeed, too, and copy nothing.
stage=copy
[ -z "${ECHOES_BACKUP_CHECK+set}" ] || has_command "$ECHOES_BACKUP_CHECK" || { echo "ECHOES_BACKUP_CHECK in $settings is empty or holds no command. Put the command there, or take the line out." >&2; exit 1; }
[ "$copy" != none ] || [ -z "${ECHOES_BACKUP_CHECK+set}" ] || { echo "ECHOES_BACKUP_COPY in $settings is none, so there is nothing that ECHOES_BACKUP_CHECK could check. Take one of the two lines out." >&2; exit 1; }
if [ "$copy" != none ]; then
  has_command "$copy" || { echo "ECHOES_BACKUP_COPY in $settings is missing or holds no command, so this backup is on this server only. If you really want no copies, set it to none." >&2; exit 1; }
  bash -eo pipefail -c "$copy" copy "$out" 9>&-
  # Whether a command that succeeded did anything only the other place can tell: the sums of the files that are there now.
  if [ -z "${ECHOES_BACKUP_CHECK+set}" ]; then echo "Nobody checked the copy: ECHOES_BACKUP_CHECK is not set. That ECHOES_BACKUP_COPY succeeded is all that is known." >&2
  else
    there=$(bash -eo pipefail -c "$ECHOES_BACKUP_CHECK" check "$out" 9>&-)
    # Every file, SHA256SUMS too: without it nothing can be restored.
    sums=$(cd "$out" && sha256sum *); mapfile -t sums <<< "$sums"
    for sum in "${sums[@]}"; do
      [[ $'\n'$there$'\n' == *$'\n'"$sum"$'\n'* ]] || { echo "ECHOES_BACKUP_CHECK did not show ${sum:66} of $newest at the other place as it is here." >&2; exit 1; }
    done
  fi
  copied=true
fi

# The old ones. First everything whose name begins with echoes- is looked at, and each has to be one of these three:
#   a whole backup, not later than the new one, read in full just now, with nothing else in its folder;
#   the rest of one that was cut off (.unfinished, .removing), with nothing in it but files of a backup;
#   such a rest, .unfinished and from the last 24 hours, which somebody may still be making. It is left alone.
# None may have a date that there is not, or that has not come yet.
# If anything is something else, or could not be read, nothing at all is removed, and Echoes raises an alert until somebody has looked.
stage=old
listing() { find "$1" -mindepth 1 -maxdepth 1 -printf '%y%f\0' | LC_ALL=C sort -z > "$keys/list" && mapfile -d '' -t list < "$keys/list"; } # folder: type and name of all in it
only_parts() { # folder
  local list entry; why="cannot be listed or changed"
  [ -w "$1" ] && [ -x "$1" ] && listing "$1" || return 1
  why="holds something that does not belong to a backup"
  for entry in "${list[@]}"; do
    case $entry in fSHA256SUMS | fdatabase.gpg | ffiles.gpg | fsso-database.gpg | fsso-secret.gpg) ;; *) return 1;; esac
  done
}
moment() { [ "$(date -u -d "${1:0:4}-${1:4:2}-${1:6:5}:${1:11:2}:${1:13:3}" +%Y%m%dT%H%M%SZ 2> /dev/null)" = "$1" ]; } # there is no 31 February
good=(); rests=(); trouble=""
listing "$folder" || { echo "$folder cannot be listed. Nothing old was removed." >&2; exit 1; }
now=$(date -u +echoes-%Y%m%dT%H%M%SZ); yesterday=$(date -u -d '1 day ago' +echoes-%Y%m%dT%H%M%SZ)
for entry in "${list[@]}"; do
  name=${entry:1}; d="$folder/$name"; why="is not a folder with a name that a backup gets, or has a date that there is not, or one after the new backup or after now"
  [[ $name == echoes-* ]] || continue; stamp=${name#echoes-}; stamp=${stamp%%.*}
  if [[ $stamp =~ ^$time$ ]] && ! moment "$stamp"; then echo "$name $why." >&2; trouble=1
  elif [[ $entry =~ ^dechoes-$time$ ]] && [[ ! $name > $newest ]] && only_parts "$d" && whole "$d"; then good+=("$d")
  elif [[ $entry =~ ^dechoes-$time\.(unfinished|removing)$ ]] && [[ ! ${name%.*} > $now ]] && only_parts "$d"; then
    [[ $name == *.unfinished ]] && [[ $name > $yesterday ]] || rests+=("$d")
  else echo "$name $why." >&2; trouble=1; fi
done
n=${#good[@]}
[ -z "$trouble" ] && [ $n -gt 0 ] && [ "${good[n - 1]}" = "$out" ] || { echo "Nothing old was removed. Look at what is named above, and repair it or move it away." >&2; exit 1; }
for d in "${rests[@]}"; do drop "$d"; echo "removed ${d##*/}"; done
# Oldest first. Cut off in the middle, it must not look like a finished one.
for d in "${good[@]:0:n > keep ? n - keep : 0}"; do mv -T -- "$d" "$d.removing"; drop "$d.removing"; echo "removed ${d##*/}"; done

stage=telling; tell "$at" true "$bytes" "$copied" true
stage=done
