# Reads settings from .env (Docker Compose reads it as well) and /etc/echoes/echoes.env (systemd does). Not a program of its own.
# shellcheck shell=bash

# Whether a value is plain: not empty, no blank at either end, and nothing in it that Compose, systemd or a shell would read in its own way.
plain() { [[ $1 =~ ^[^[:space:]]$|^[^[:space:]].*[^[:space:]]$ ]] && [[ $1 != "~"* ]] && [[ ! $1 =~ [\$\\\"\'\`[:cntrl:]] ]]; }
# Prints one setting, or nothing when nobody mentions it in the file. Compose and systemd each have ways of their own to let a line belong to the
# one before it, and then a setting that seems to be there is none. So every line has to be plain, also those that are not asked for here:
# empty, a comment, or NAME=value without a blank beside the =, and a value in quotes ends with the line. Everything else stops here.
setting() { # file name
  local LC_ALL=C text line value="" number=0 found="" any="(^|[^A-Za-z0-9_])$2([^A-Za-z0-9_]|$)" empty=$'^[ \t]*(#.*)?$'
  # Three kinds of values: without any quote; in "", where \" is a quote; in ''. A backslash before the last quote is read in different ways.
  local good='^[A-Za-z_][A-Za-z0-9_]*=(([^"'\'$' \t''][^"'\'']*)?|"(([^"\\]|\\.)*([^"\\]|\\[^\\]))?"|'\''([^'\'']*[^'\''\\])?'\'')$'
  [ -e "$1" ] || [ -L "$1" ] || return 0
  text=$(cat -- "$1") || { echo "$1 cannot be read." >&2; return 1; }
  wrong() { echo "Line $number of $1 $3. Write $2 once, as $2=value from the start of the line, with nothing behind it (in quotes if there are blanks in it), or take the line out." >&2; }
  while IFS= read -r line; do
    number=$((number + 1))
    [[ $line != *\\ ]] && [[ $line != *$'\r'* ]] && [[ $line =~ $empty || $line =~ $good ]] || {
      echo "Line $number of $1 cannot be read for certain. Every line has to be empty, a comment that begins with #, or NAME=value: no export, no blank beside the =, quotes only around the whole value and closed on the same line, no comment behind them, and no backslash or Windows line end at the end." >&2; return 1; }
    [[ ! $line =~ $empty ]] && [[ $line =~ $any ]] || continue
    [ -z "$found" ] || { wrong "$1" "$2" "names $2 again, after line $found"; return 1; }
    found=$number; value=${line#"$2="}
    case $value in \"*\" | \'*\') value=${value:1:${#value}-2};; *[[:space:]#]*) value="";; esac
    [ "$line" != "${line#"$2="}" ] && plain "$value" || { wrong "$1" "$2" "does not say plainly what $2 is (a blank, a comment, or nothing at all counts as well)"; return 1; }
  done <<< "$text"
  printf '%s\n' "$value"
}
# What is set for the command counts, then what is in the file, then the usual value. Set to nothing is a mistake, not the usual value.
chosen() { # name file usual
  local value
  if [ -n "${!1+set}" ]; then
    plain "${!1}" || { echo "$1 is set for this command, but it is empty or not plain. Give it a value, or do not set it." >&2; return 1; }
    printf '%s\n' "${!1}"
  else
    value=$(setting "$2" "$1") || return 1
    printf '%s\n' "${value:-$3}"
  fi
}
# A folder of an installation without Docker. The service reads the file and nothing else, so nothing is guessed, and nothing else counts.
service_folder() { # file name
  local value; value=$(setting "$1" "$2") || return 1
  [[ $value == /* ]] || { echo "$2 has to be in $1, as a folder that begins with /. Found there: ${value:-nothing}. The service would take another folder than this script." >&2; return 1; }
  [ -z "${!2+set}" ] || [ "${!2}" = "$value" ] || { echo "$2 is '${!2}' for this command, and '$value' in $1, which is what the service goes by. Do not set it for the command." >&2; return 1; }
  printf '%s\n' "$value"
}
# Whether there is a command in a text: not only blanks, empty lines and comments.
has_command() {
  local line
  while IFS= read -r line; do
    line=${line#"${line%%[![:space:]]*}"}
    case $line in "" | "#"*) ;; *) return 0;; esac
  done <<< "$1"
  return 1
}
