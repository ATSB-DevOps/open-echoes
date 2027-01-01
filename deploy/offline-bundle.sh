#!/usr/bin/env bash
# Packs everything needed to install on a machine without internet access.
# Usage: deploy/offline-bundle.sh <output.tar> [--with-sso] [--with-monitoring] [--no-build]
#   --no-build   take the Echoes images as they are instead of building them first
# On the target: tar xf output.tar && cd echoes && sha256sum -c --quiet SHA256SUMS && docker load -i images.tar \
#                && deploy/init.sh <host> && docker compose up -d --no-build --wait
set -euo pipefail; shopt -s inherit_errexit; unset CDPATH      # with it cd may go somewhere else
out=$(realpath -m "${1:?output file}"); shift
here=$(dirname "$0"); cd "$here/.."
profiles=(); build=1
for a in "$@"; do case $a in
  --with-sso) profiles+=(--profile sso);; --with-monitoring) profiles+=(--profile monitoring);; --no-build) build=;;
  *) echo "unknown option: $a" >&2; exit 1;; esac; done
[ ! -e "$out" ] || { echo "$out is there already. Remove it or give another name." >&2; exit 1; }
# Both are new and have names that nobody else has. Nothing else is ever removed.
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
part=$(mktemp "$out.XXXXXX"); trap 'rm -rf "$tmp"; rm -f "$part"' EXIT
# This machine only builds, so it needs neither secrets nor a .env. Without one the usual settings do: nothing of them is in the images.
settings="$PWD/.env"; [ -f "$settings" ] || settings="$PWD/.env.example"
echo 'services: { api: { env_file: !reset [] } }' > "$tmp/no-env.yaml"
compose() { docker compose --project-directory "$1" --env-file "$settings" -f "$1/compose.yaml" -f "$tmp/no-env.yaml" "${profiles[@]}" "${@:2}"; }
[ -z "$build" ] || compose "$PWD" build
wanted=$(compose "$PWD" config --images | sort -u)
mkdir -p "$tmp/echoes"
# The certificates folder can hold a private key, and the test files are of no use there.
tar --exclude='deploy/proxy/certs/*' --exclude=deploy/test --exclude=__pycache__ -cf - compose.yaml .env.example deploy README.md docs | tar -C "$tmp/echoes" -xf -
# Docker forgets the digest of an image that travels as a file, and would look for it on the internet.
# So the images get names of their own; SHA256SUMS guards their content.
images=()
while read -r image; do
  case $image in
    *@sha256:*)
      docker image inspect "$image" >/dev/null 2>&1 || docker pull -q "$image"
      digest=${image##*@sha256:}; name=${image%@*}; name=${name##*/}; name=${name%%:*}
      local=echoes-offline/$name:${digest:0:12}
      docker tag "$image" "$local"
      sed -i "s|${image//./\\.}|$local|" "$tmp/echoes/compose.yaml"
      images+=("$local");;
    *) images+=("$image");;
  esac
done <<< "$wanted"
asked=$(compose "$tmp/echoes" config --images | sort -u)
[ "$asked" = "$(printf '%s\n' "${images[@]}" | sort -u)" ] || { echo "compose.yaml in the bundle would ask for other images than those in it." >&2; exit 1; }
docker save -o "$tmp/echoes/images.tar" "${images[@]}"
(cd "$tmp/echoes" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS)
tar -C "$tmp" -cf "$part" echoes; chmod "$(printf %o $((0666 & ~$(umask))))" "$part"; sync "$part"
mv -nT "$part" "$out" || true
[ ! -e "$part" ] || { echo "$out was made by somebody else in the meantime." >&2; exit 1; }
echo "$out"; sha256sum "$out"
