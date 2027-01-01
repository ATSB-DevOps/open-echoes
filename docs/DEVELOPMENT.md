# Developer guide

For people who change Echoes. How to install and run it is in the [operations guide](OPERATIONS.md), how to use it in a pilot in [PILOT.md](PILOT.md). The binding description of
every rule, table, route and message is [CONTRACT.md](CONTRACT.md); its later sections take precedence over earlier ones.

## 1. How it is built

```text
browser ── HTTPS ── Caddy ── api (Rust) ── PostgreSQL
                              │   │  └──── encrypted files (blobs)
                              │   └─────── Google Gemini, Postmark or SMTP, webhooks, web pages
                              └── internal port ── worker (Python, no route to the internet)
```

- **Only the API talks to the outside.** The worker asks the API for a model answer; the API checks classification, limits and settings, calls Google with `store: false` and records the call.
- **The worker sees one job at a time.** It claims a job, gets a token for that job alone, and must keep its lease (120 s) alive. Files from people are opened in a separate, limited process.
- **Every database transaction** names the departments it may touch. Most requests are one transaction, and then all of it happens or nothing. Some are several, on purpose: a sign-in first uses up the code and commits, then opens the session in a second one, so a code is spent even
  when the second fails; an evidence pack is written between two transactions. Row-level security in PostgreSQL enforces it. Audit entries, live events and file deletions are
  collected on that transaction and take effect only when it commits.
- **Content is encrypted by the application** before it reaches the database or the disk: master key → department and item keys → fields and 1 MiB file blocks.

| Folder | What is in it |
|---|---|
| `crates/api/src/routes` | HTTP handlers by subject. `api.rs` mounts a route and writes its OpenAPI entry in one call |
| `crates/api/src/authz.rs`, `ctx.rs`, `auth/` | Who may do what; sessions, codes, authenticator apps, OpenID Connect |
| `crates/api/src/db.rs`, `crypto.rs`, `keys.rs`, `blob.rs` | Transactions and row-level security, encryption, keys, stored files |
| `crates/api/src/audit/`, `record.rs`, `evidence.rs`, `assets/` | Hash-chained log and checkpoints, records held against the log, evidence packs, the two checkers |
| `crates/api/src/broker/` | Everything that is sent to Google, and the rules for it |
| `crates/api/src/jobs/`, `internal.rs` | Queue, what a job is given, what a worker may send back |
| `crates/api/src/measures/`, `reports/`, `metrics.rs` | Alerts, health, dashboards, reports, Prometheus |
| `workers/echoes_worker` | `speech/`, `documents/`, `llm/`, `render/` (PDF, Word, subtitles), `sandbox/`; `handlers.py` maps job kinds to functions |
| `web/src` | `pages/`, `ui/` (parts), `lib/` (logic without React where possible); `web/mock` is a stand-in server |
| `migrations` | SQL, applied in order by the database owner |
| `deploy` | Docker, bare metal, backup, proxy, sign-in, monitoring, test copy |
| `tools` | `echoes-import`, which sends a folder. Stand-ins for Google and for the mail service, for tests only |

## 2. What you need

- Rust 1.100.1 (`rust-toolchain.toml` selects it), Node 22.18 or newer (the image uses 26), Python 3.11 or newer with [uv](https://docs.astral.sh/uv/) (the image uses 3.13), Docker with Compose, Chromium at `/usr/bin/chromium` for browser tests.
- The Debian packages in `workers/apt-packages.txt` (ffmpeg, Pango, fonts).
- About 4 GB of free memory to compile the API with its tests.

```bash
cd workers && uv sync && cd ..
cd web && npm ci && cd ..
cargo build
```

No Google key is needed to develop: the test copy uses a stand-in.

## 3. Run it while you work

**Only the web app, with invented data.** In `web`, start `npm run mock` (port 8411) and, in a second terminal, `npm run dev`; open http://127.0.0.1:8410. For another API set `ECHOES_API`.

**The whole system, with stand-ins for Google and mail.** `deploy/test/up.sh` builds and starts a separate copy at https://localhost:18443; mails appear at http://127.0.0.1:18498/messages.
`deploy/test/up.sh down` removes it **with its data**. It is a Compose project of its own (`echoes-test`) with its own secrets in `secrets-test`. Fill it with a complete case (`check` wants the new pack fully confirmed; only with `older` behind it, for records that an earlier version of Echoes made, it also accepts "not fully checked", exit code 4):

```bash
uv run --no-project --with httpx python deploy/test/smoke.py fill /tmp/state.json    # first use, a whole case, an evidence pack
uv run --no-project --with httpx python deploy/test/smoke.py check /tmp/state.json   # still readable, for example after a restore or an update
```

Never put real material into the test copy, and never run tests against an installation that holds real cases.

## 4. Tests

The API tests need a PostgreSQL superuser. They create databases named `echoes_suite_<run>_…`, with a comment that begins `made by the tests of Echoes, run`, and drop only those with that comment whose run has ended. All the same give them a server of their own:

```bash
docker run -d --name echoes-test-pg -e POSTGRES_PASSWORD=test -p 127.0.0.1:55499:5432 postgres:18.7-alpine \
  -c fsync=off -c synchronous_commit=off -c full_page_writes=off -c max_connections=200
export ECHOES_TEST_PG=postgres://postgres:test@127.0.0.1:55499/postgres
```

`.cargo/config.toml` lets six tests run at once. A PostgreSQL with 512 MB mostly gets through that, but it has run out of memory now and then, so give it more where you can. It then starts again, and many tests fail for no reason of their own: its log says "terminated by signal 9". `RUST_TEST_THREADS` or `cargo test -- --test-threads=N` sets another number.

| Part | Command |
|---|---|
| API | `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` |
| Worker | `cd workers && uv run ruff check . && uv run pytest` (15 to 30 minutes; one file: `uv run pytest tests/test_documents.py`) |
| Google stand-in | `cd tools/google-stub && uv run pytest` |
| Web, units | `cd web && npm run typecheck && npm run lint && npm test` |
| Web, every page and flow with the mock server | `npm run test:browser` (about half an hour; `npm run test:browser -- --only=flows --flows=<pattern>` for some) |
| Web against the real server | `npm run test:real -- --join` works beside existing data of the test copy, `-- --fresh` **empties the test copy first** |

A repaired fault gets a test that fails without the repair. Run heavy suites one after the other; together they need more memory than most machines have.

**Load and several workers.** Not in the usual run. `deploy/test/load.sh` starts a copy of its own (project `echoes-batch`, ports from 21081 on), sends and reads many files with 1, 2 and 4 workers, kills workers and the API in between, checks that every file is there once and was read once with the same text, and removes the copy. It takes about an hour. The figures are below. The queue alone, with 100,000 jobs: `cargo test -p echoes-api --test api -- --ignored --nocapture a_claim_costs`.

Whoever changes a script in `deploy/` runs these, too. The first two need no stack; the drill takes about ten minutes and starts one of its own:

```bash
deploy/test/faults.py && deploy/test/faults.py restore      # every call of a command fails once: is anything lost, is anything untrue said? About half an hour
sudo deploy/test/init_test.sh
deploy/test/backup_drill.sh /tmp/drill
```

### Several workers: what was measured

On 28 December 2026, on a machine with 16 processors and 32 GB that did other work at the same time, with the stand-in for Google answering after 4 seconds and `ECHOES_GOOGLE_PARALLEL=4`. 40 recordings of half a minute to two minutes and 80 documents, all sent before the workers began:

| Workers | Undisturbed | A worker and the API killed in between | Memory of the API, at most |
|---|---|---|---|
| 1 | 348 s | 337 s, 1 file begun again | 88 MB |
| 2 | 178 s | 224 s, 1 file begun again | 89 MB |
| 4 | 97 s | 197 s, 1 file begun again | 94 MB |

This is the run of version 0.3.0. The other work of the machine changes the figures: an earlier run took 277, 170 and 96 seconds undisturbed.

- Every file was there once, read once, and with the same text in all six runs. A file whose worker was killed waits up to two minutes, until its lease ends; that is most of the difference.
- One file of another department, added while the batch was being read, was always the next to begin. It waited 0.3 to 3.6 seconds (up to 6.5 in the earlier run), as long as the workers needed to finish what they had in hand.
- A folder of 1,000 small text files, sent with `tools/echoes-import`, interrupted twice and with the API killed once: 388 s, none missing and none twice. The limit of 300 requests a minute for each key decides this time. Four workers read them in 182 s (105 s in the earlier run).
- Four recordings of an hour at the same time, four workers: 132 s, the API 142 MB, a worker 140 MB. In an earlier run, in which the stand-in for Google kept failing and every call was sent again and again, the API held about 650 of its 768 MB. Since then it gives the memory of large requests back at once (`MALLOC_MMAP_THRESHOLD_` in its image and its systemd unit); that failing run was not repeated.
- PostgreSQL used up to 220 MB.
- A claim, with the database on the same machine: 4 ms with one waiting job, 5 ms with 100,000 of one batch, 10 ms with 100,000 of 25 batches and 25 people behind 100,000 that are done, 47 ms with 1,000 more people who wait. Claims are made one after the other: in the last case that is about 20 jobs a second for all workers together.

A second worker helps when files wait. More than four only help together with a higher `ECHOES_GOOGLE_PARALLEL`, because each recording asks Google for two parts at once.

## 5. Changing things

**First the contract.** If a rule, a route, a table or a message between the parts changes, change `docs/CONTRACT.md` in the same commit.

- **A route.** First its line in `crates/api/tests/api/access.txt`, which says who gets which answer. Then write the handler in `crates/api/src/routes/<subject>.rs` and register it there with its description (`doc(tag, summary)…`). Decide in the handler, through `authz`, who may call it; an object of another department answers 404, not 403.
  Add it to `crates/api/tests/api/routes.txt`, and to `web/src/lib/types.ts` and `web/mock/server.ts` if the web app uses it. Answers are checked against the OpenAPI document in every test.
- **The database.** Add the next number in `migrations`; never change a file that has been released, because its checksum is kept. Then write the list of all objects again, by which a restore tells an unused database from another one: `ECHOES_WRITE_OBJECTS=1 cargo test -p echoes-api --test api ops::the_list_of_objects`, and look at what changed in `deploy/postgres/objects.txt`. A table with a `department_id` gets `ENABLE` and `FORCE ROW LEVEL SECURITY` and a policy; the API refuses to start when one of the three is missing. Whether the policy is right is for the test in `separation.rs`, which also has the list of tables that need none. Text from people goes into sealed columns.
  An older binary refuses a newer database, so an update has no way back except a restore: back up first.
- **A job.** Add the kind to `KINDS` in `crates/api/src/jobs/mod.rs` and to `ALL_KINDS` in `workers/echoes_worker/config.py`, what it is given in `jobs/contexts.rs`, what it may return in `jobs/results.rs`, and its function in `handlers.py`. A job can run twice: make it harmless. A new reason to fail needs its sentence in `crates/api/assets/failures.txt`: the API keeps no other words of a worker.
- **A paper.** Every field that a paper, an export or a report shows has a line in `crates/api/tests/api/fields.txt`: where it comes from and what it is compared with, or why with nothing. Prefer the source that is signed or logged. A test fails for a field without a line, and changes every source that is said to be compared. With `ECHOES_TEST_WORKER` set, the JSON files and sheets that the worker really writes are held against the list too. What is set or called so today is never printed as if it had been so before: take it from the record, or say that it is of the time of export.
- **A call to Google.** Only in `crates/api/src/broker`. Prompts are in `prompts.rs`; treat text from recordings and documents as data that may contain instructions. Teach `tools/google-stub` the same.
- **A page.** Every text is written in both languages where it is used: `t('Save', 'Simpan')`. The content policy forbids inline script and style, other hosts and `dangerouslySetInnerHTML`. Check 360 px, 200 % zoom, the dark theme and the keyboard; the browser tour runs axe on every page.
- **These documents.** This guide, `OPERATIONS.md`, `PILOT.md` and `CONTRACT.md` are built into the program and shown at `/docs` to whoever is signed in. Write nothing in them that a person of any department must not read, and use only headings, lists, tables, code, bold and links; `markdown.test.ts` fails for anything else. Section 41 of the contract says what a new document needs.
- **A library.** Exact versions with their lock file. Nothing may be loaded from elsewhere when the program runs.

## 6. Rules that are not up for discussion in a change

1. Never log content, titles, file names, codes, tokens or keys: only ids, counts and hashes. The same goes for audit entries.
2. Whatever changes evidence leaves an audit entry in the same transaction.
3. The original file is never changed. Corrections are new revisions.
4. A machine text is marked as such until a person has certified it. A failed or missing check is never shown as passed.
5. The two checkers (`verify.py`, `VERIFY.html`), the server and `web/src/lib/pack.ts` come to the same result; `crates/api/tests/pack_checks.json` is the table that all are tested with. Older packs must stay checkable, and what cannot be checked in them is never passed over in silence.
6. No feature that only looks finished. If something is not built, leave it out and say so.

## 7. Secrets

`.env`, `secrets/`, `secrets-test/`, `audit-heads/` and `backups/` are ignored by git and must stay out of it, and out of tickets and screenshots. `docker compose config` prints the values of `.env`: do not paste its output anywhere.
`deploy/test/test.env` holds invented values only. Without `secrets/master_key` nothing can be read again; it is kept away from the backups.

## 8. Releasing

1. All suites of section 4 pass, and the test copy was updated **in place** with data in it (`smoke.py fill` before, `check` after, with `older` when the version before made records that cannot be fully checked).
2. Raise the version in `crates/api/Cargo.toml`, `workers/pyproject.toml` and `web/package.json`, and tag the commit `v<version>`.
3. On the server, as root in the folder of Echoes. Each step runs only when the one before it succeeded:

   ```bash
   deploy/backup.sh /var/backups/echoes /etc/echoes/backup-passphrase &&
     git pull --ff-only && docker compose up -d --build --wait && docker compose exec api echoes-api verify-audit
   ```

4. Servers without internet get the file made by `deploy/offline-bundle.sh`.

Work on a branch and merge by pull request. Commits say what changes for the people who use Echoes, and why.
