#!/usr/bin/env bash
# Starts (or removes, with "down") the isolated test copy at https://localhost:18443.
set -euo pipefail
here=$(dirname "$0"); cd "$here/../.."
dc() { docker compose -p echoes-test --env-file deploy/test/test.env -f compose.yaml -f deploy/test/compose.test.yaml "$@"; }
if [ "${1:-}" = down ]; then dc down -v; rm -rf secrets-test/heads; exit; fi
ECHOES_SECRETS_DIR=secrets-test ECHOES_HEADS_FOLDER=secrets-test/heads deploy/init.sh localhost >/dev/null
dc up -d --build --wait
