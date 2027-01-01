# Administrator guide

For whoever sets Echoes up and looks after it. Commands for installing, backing up and restoring are in the [operations guide](OPERATIONS.md).

## First run

1. Open the address of your installation and enter the setup code that `deploy/init.sh` printed. It is also in `secrets/setup_token`.
2. Enter the organisation, your name and the first department.
3. For Google jobs, under **Settings**, add the Google key under **AI from Google** and set the **Kind of key**. Choose **Test the key**.
4. Under **Settings**, set up e-mail (Postmark or SMTP) if you want codes and notices by e-mail.

Set **Kind of key** truthfully. With **Free**, or when nothing is set, Echoes sends Google only material classified public, because Google may use what free keys send.

## Choosing where text goes

1. A platform administrator opens **Settings** and **Text AI**. Choose **Add endpoint**. Enter a unique name, the base URL without /v1, the exact model identifier and an API key if required. Changing the address or name removes the saved key.
2. Choose **Our own network** only after the server operator has listed the host. Only private IPv4 ranges (10/8, 172.16/12 and 192.168/16) and IPv6 unique local addresses (fc00::/7) qualify. Shared addresses in 100.64.0.0/10 do not qualify. The model server cannot use loopback or an address of Echoes’ own containers. On bare metal, run it on a different machine from Echoes. A private address alone proves nothing about where the model runs. Servers such as Ollama can forward requests to the cloud. Check the model, block outbound internet access from that server and confirm local processing before allowing restricted material. For outside servers, check retention and enter USD per million tokens. Use the higher rate if input and output prices differ.
3. Select the destination separately for translation, summary, extraction and statement draft. Save and complete the extra sign-in. **Test** lists models and sends invented examples for assigned jobs. Check the AI register and Health. Changing or removing an endpoint can stop unfinished work. Review the current destination before choosing **Send again**. Automatic retries keep the original destination.
4. In **Departments**, set separate classification ceilings for outside AI and your own network. Both start at internal. The same rules apply to glossary terms. Keep masking enabled. The installation and department switches stop AI at every destination.

For text-only operation assign all four jobs to a local server. Neither a Google key nor a local key is needed if that server accepts keyless requests. Speech, second readings, scans and picture descriptions still require Google. Check where each job goes before uploading mixed material.

## Access

| Level | Scope |
|---|---|
| Platform | Runs the system. Sees no content |
| Department | Its cases and items, except sealed cases |
| Case or project | Only that one |

Each level has viewer, operator and admin. Invite people and give access under **People and access**. Certifying, locking, legal hold and disposal need an admin.
Give each department two admins. **Emergency access** lets a platform admin read one department for up to an hour, with a reason; it is logged and the department's admins are told.

## Department rules

Under **Departments**:

- whether the department may use AI, and the most sensitive material AI may process (internal unless changed)
- a daily AI cost limit, and how long items are kept
- whether people may certify their own edits (off unless changed)
- a second model check, automatic picture descriptions, and which websites pages may be fetched from

## What leaves the server

Sound, scans and pictures go to Google. Text follows the assignment in Settings. Names and numbers in text are masked first; sound, scans and pictures are not.
**Settings** lists every address Echoes talks to. See the table in the [operations guide](OPERATIONS.md).

## Routine

| How often | Do |
|---|---|
| Daily | Keep a copy of `audit-heads` somewhere no Echoes admin controls; check the alerts under **Monitoring** |
| Daily | Back up, with a copy on another machine (operations guide, "Backups by themselves") |
| Monthly | Read **Governance**, **AI use** and **Audit log**; remove access that is no longer needed |
| Yearly, and after changes | Restore a backup on a spare machine |

**Keep `secrets/master_key` apart from the backups.** Without it nobody can read the data.

## Update

Back up first. Then pull the new version and run:

```bash
docker compose up -d --build --wait
```

An update can change the database, so the way back is to restore the backup.

## When something is wrong

- `docker compose ps` and `docker compose logs api` (or `worker`, `pii`).
- `docker compose exec api echoes-api verify-audit` checks the audit logs.
- Google and all outside endpoints share one daily cost limit per department. When it is reached, paid batch work waits and individual paid calls are refused. Local calls cost zero and continue. The item says why.
