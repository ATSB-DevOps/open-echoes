#!/usr/bin/env bash
# Installs or updates Echoes directly on Debian 12/13 or Ubuntu 24.04, without Docker. Run as root from the repository.
# Needs: PostgreSQL 16 or newer running locally, Rust (rustup), Node 22+, uv.
# Usage: deploy/bare-metal/install.sh <public-url>     for example https://echoes.example.gov.my
# Put your own HTTPS proxy in front of 127.0.0.1:8400. Browsers refuse microphone access without HTTPS.
set -euo pipefail; shopt -s inherit_errexit; unset CDPATH      # with it cd may go somewhere else
url=${1:?public url}; [ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
[[ $url =~ ^https://[][A-Za-z0-9.:-]+$ ]] || { echo "Usage: deploy/bare-metal/install.sh https://<address that people type>, without anything behind it" >&2; exit 1; }
here=$(dirname "$0"); cd "$here/../.."
# Read before anything is changed: further down the worker is stopped already.
. deploy/settings.sh; for s in ECHOES_BIND ECHOES_PUBLIC_URL ECHOES_DATA_DIR ECHOES_HEADS_DIR; do setting /etc/echoes/echoes.env "$s" > /dev/null; done
if [ -e /etc/echoes/echoes.env ]; then service_folder /etc/echoes/echoes.env ECHOES_DATA_DIR > /dev/null; fi
unset nothing "${!PG@}"      # with them psql may go to another server
for c in cargo npm uv psql openssl runuser; do command -v $c >/dev/null || { echo "missing: $c" >&2; exit 1; }; done
{ grep -Ev '^[[:space:]]*(#|$)' workers/apt-packages.txt; echo gnupg; } | xargs apt-get install -y --no-install-recommends
id echoes >/dev/null 2>&1 || useradd --system --home /var/lib/echoes --shell /usr/sbin/nologin echoes
id echoes-worker >/dev/null 2>&1 || useradd --system --home /var/lib/echoes-worker --shell /usr/sbin/nologin echoes-worker

cargo build --release --locked --jobs "${JOBS:-4}" --bin echoes-api
(cd web && npm ci --no-audit --no-fund && npm run build)
install -d /opt/echoes/bin /opt/echoes/web /opt/echoes/workers
# One command a line: bash goes on after a failure in the middle of "a && b", and the old version would run on as if it were the new one.
install -m 0755 target/release/echoes-api /opt/echoes/bin/echoes-api.new
mv -T /opt/echoes/bin/echoes-api.new /opt/echoes/bin/echoes-api
rm -rf /opt/echoes/web.new
cp -r web/dist /opt/echoes/web.new
rm -rf /opt/echoes/web
mv -T /opt/echoes/web.new /opt/echoes/web
tar -C workers --exclude .venv --exclude __pycache__ --exclude tests -cf - . | tar -C /opt/echoes/workers -xf -
(cd /opt/echoes/workers && UV_PYTHON_INSTALL_DIR=/opt/echoes/python uv sync --frozen --no-dev)
chmod -R a+rX /opt/echoes

install -d -m 0755 /etc/echoes
# All settings are written down in here before the first role is made. An installation that was cut off goes on with the same passwords and
# the same master key. echoes.env gets its place last: where it is, everything before it is done.
new=/etc/echoes/.install-unfinished
if [ ! -f /etc/echoes/echoes.env ] && [ ! -f $new/complete ]; then
  found=$(runuser -u postgres -- psql -v ON_ERROR_STOP=1 -Atc "select (select count(*) from pg_roles where rolname in ('echoes_owner', 'echoes_app')) + (select count(*) from pg_database where datname = 'echoes')")
  [ "$found" = 0 ] && [ ! -e /etc/echoes/owner.env ] && [ ! -e /etc/echoes/worker.env ] || {
    echo "There is something of an earlier Echoes here (a role, a database, or a file in /etc/echoes), but no /etc/echoes/echoes.env. Put that file back. It holds the master key." >&2; exit 1; }
  owner=$(openssl rand -hex 24); app=$(openssl rand -hex 24); ws=$(openssl rand -hex 24); setup=$(openssl rand -hex 12)
  master=$(openssl rand -base64 32); metrics=$(openssl rand -hex 24)
  umask 077; rm -rf $new; mkdir $new
  cat > $new/echoes.env <<EOF
ECHOES_BIND=127.0.0.1:8400
ECHOES_INTERNAL_BIND=127.0.0.1:8401
ECHOES_PUBLIC_URL=$url
ECHOES_DATA_DIR=/var/lib/echoes
ECHOES_WEB_DIR=/opt/echoes/web
ECHOES_TRUSTED_PROXIES=127.0.0.1/32,::1/128
DATABASE_URL=postgres://echoes_app:$app@127.0.0.1:5432/echoes
ECHOES_HEADS_DIR=/var/lib/echoes-heads
ECHOES_MASTER_KEY=$master
ECHOES_WORKER_SECRET=$ws
ECHOES_METRICS_TOKEN=$metrics
ECHOES_SETUP_TOKEN=$setup
# Google key, e-mail and single sign-on: see .env.example for all lines. Then: systemctl restart echoes-api
#GEMINI_API_KEY=
#GEMINI_KEY_TIER=paid
#MAIL_PROVIDER=postmark
#MAIL_FROM=
#POSTMARK_SERVER_TOKEN=
EOF
  # Only this installer uses the owner login, to change the database. The running API never holds it.
  echo "DATABASE_OWNER_URL=postgres://echoes_owner:$owner@127.0.0.1:5432/echoes" > $new/owner.env
  cat > $new/worker.env <<EOF
ECHOES_INTERNAL_URL=http://127.0.0.1:8401
ECHOES_WORKER_SECRET=$ws
ECHOES_WORK_DIR=/var/lib/echoes-worker
PYTHONUNBUFFERED=1
PYTHONDONTWRITEBYTECODE=1
EOF
  sync $new/*; touch $new/complete; sync $new
fi
if [ ! -f /etc/echoes/echoes.env ]; then
  password() { sed -n "s|^$2=postgres://$3:\([0-9a-f]\{48\}\)@.*|\1|p" "$new/$1"; }
  owner=$(password owner.env DATABASE_OWNER_URL echoes_owner); app=$(password echoes.env DATABASE_URL echoes_app)
  [ -n "$owner" ] && [ -n "$app" ] || { echo "$new is damaged. Nothing was installed yet: remove that folder and any role and database of Echoes, and start again." >&2; exit 1; }
  runuser -u postgres -- psql -v ON_ERROR_STOP=1 -v o="$owner" -v a="$app" <<'SQL'
SELECT format('CREATE ROLE echoes_owner LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB PASSWORD %L', :'o') WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'echoes_owner') \gexec
SELECT format('CREATE ROLE echoes_app LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB PASSWORD %L', :'a') WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'echoes_app') \gexec
SELECT 'CREATE DATABASE echoes OWNER echoes_owner' WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'echoes') \gexec
REVOKE ALL ON DATABASE echoes FROM PUBLIC;
GRANT CONNECT ON DATABASE echoes TO echoes_app;
SQL
  for f in owner.env worker.env; do cp $new/$f $new/$f.copy; sync $new/$f.copy; mv -fT $new/$f.copy /etc/echoes/$f; done
  sync /etc/echoes; setup=$(sed -n 's/^ECHOES_SETUP_TOKEN=//p' $new/echoes.env)
  mv -T $new/echoes.env /etc/echoes/echoes.env; rm -rf $new
  echo "Setup code for the first administrator: $setup"
  echo "Copy ECHOES_MASTER_KEY from /etc/echoes/echoes.env to a safe place, away from the backups."
fi
[ -s /etc/echoes/owner.env ] && [ -s /etc/echoes/worker.env ] || { echo "/etc/echoes/owner.env or /etc/echoes/worker.env is missing. Put it back." >&2; exit 1; }
env -i PATH="$PATH" "$(cat /etc/echoes/owner.env)" /opt/echoes/bin/echoes-api migrate
install -m 0644 deploy/bare-metal/echoes-*.service deploy/bare-metal/echoes-*.socket /etc/systemd/system/
# More workers, each by its name: systemctl enable --now echoes-worker@2. They are the same as the first one, and start and stop with it.
sed -e 's/^Description=.*/& %i/' -e 's/^WantedBy=.*/WantedBy=echoes-worker.service/' -e '/^Requires=/i PartOf=echoes-worker.service' \
  -e '/^EnvironmentFile=/i Environment=ECHOES_WORKER_ID=%H-%i' deploy/bare-metal/echoes-worker.service > /etc/systemd/system/echoes-worker@.service
systemctl daemon-reload
# The dynamically allocated service user needs to read the model and environment.
umask 022
install -d /opt/echoes/pii
install -m 0644 pii/{server.py,finder.py,uv.lock,pyproject.toml} workers/echoes_worker/spelled.py /opt/echoes/pii/
(cd /opt/echoes/pii && UV_PYTHON_INSTALL_DIR=/opt/echoes/python uv sync --frozen --no-dev)
if [ ! -d /opt/echoes/model ]; then
  sh pii/prepare.sh "${ECHOES_MODELS:-/shared/models}" /opt/echoes/model
fi
install -d -m 0700 /etc/echoes/secrets
if [ ! -e /etc/echoes/secrets/pii_secret ]; then
  (umask 077; openssl rand -hex 24 > /etc/echoes/secrets/pii_secret)
fi
systemctl enable echoes-api echoes-worker-line.socket echoes-worker echoes-pii
systemctl restart echoes-pii
systemctl stop echoes-worker echoes-worker-line.service echoes-worker-line.socket
systemctl restart echoes-api
ECHOES_BARE=1; root=$PWD; . deploy/backup-lib.sh
bare_ready || { echo "NOT FINISHED: nobody confirmed that the new version is ready. The API may still run; the worker is stopped. Look into it, then run this script again." >&2; exit 1; }

# Prove on the running worker that it is locked in.
stopped() { systemctl disable --now echoes-worker; echo "STOPPED: $1" >&2; exit 1; }
systemctl start echoes-worker || stopped "the worker did not start. If this machine cannot give it a network of its own, it must not run here. See: journalctl -u echoes-worker"
answers() { nsenter -t "$(systemctl show -P MainPID echoes-worker)" -n timeout 5 bash -c "exec 3<>/dev/tcp/$1 && printf 'GET / HTTP/1.0\r\n\r\n' >&3 && read -r _ <&3" 2>/dev/null; }
for _ in $(seq 30); do answers 127.0.0.1/8401 && break; sleep 1; done
# The public port of the API is open on this machine: it has just answered above. So an answer to the worker means that the lock does not hold.
port=$(bare_setting ECHOES_BIND); port=${port##*:}; port=${port:-8400}
! answers "127.0.0.1/$port" || stopped "this machine does not hold the worker back."
# Last, because without a worker that lives nothing would have answered above either.
answers 127.0.0.1/8401 || stopped "the worker cannot reach the Echoes API. See: journalctl -u echoes-api"
is=$(bare_setting ECHOES_PUBLIC_URL)
[ "$is" = "$url" ] || echo "NOTE: the address stays $is, as /etc/echoes/echoes.env says. $url was not written down." >&2
echo "Echoes runs on 127.0.0.1:$port. The worker is locked in: it reaches the Echoes API and nothing else."
