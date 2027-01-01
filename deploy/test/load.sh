#!/usr/bin/env bash
# How Echoes bears many files and several workers, with a stand-in for Google. Starts a copy of its own (project echoes-batch, ports from
# 21081 on), runs load.py in it and removes it with its data. Takes about an hour. What is behind the name goes to load.py.
# Results are printed; those that matter are in docs/DEVELOPMENT.md, "Several workers".
set -euo pipefail
here=$(dirname "$0"); cd "$here/../.."
dc() { docker compose -p echoes-batch --env-file deploy/test/load.env -f compose.yaml -f deploy/test/compose.test.yaml -f deploy/test/compose.load.yaml "$@"; }
down() { dc down -v --remove-orphans; rm -rf secrets-test/load; }
if [ "${1:-}" = down ]; then down; exit; fi
[ -n "${LOAD_KEEP:-}" ] || trap down EXIT      # LOAD_KEEP=1 leaves everything there, "down" behind the name removes it
mkdir -p secrets-test
ECHOES_SECRETS_DIR=secrets-test/load ECHOES_HEADS_FOLDER=secrets-test/load/heads deploy/init.sh localhost > /dev/null
dc up -d --build --wait
uv run --no-project --with httpx --with python-docx python -u deploy/test/load.py "$@"
