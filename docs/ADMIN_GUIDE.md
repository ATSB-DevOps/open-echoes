# Administrator guide

For whoever sets Echoes up and looks after it. Commands for installing, backing up and restoring are in the [operations guide](OPERATIONS.md).

## First run

1. Open the address of your installation and enter the setup code that `deploy/init.sh` printed. It is also in `secrets/setup_token`.
2. Enter the organisation, your name and the first department.
3. Under **Settings**, add the Google key under **AI from Google** and set the **Kind of key**. Choose **Test the key**.
4. Under **Settings**, set up e-mail (Postmark or SMTP) if you want codes and notices by e-mail.

Set **Kind of key** truthfully. With **Free**, or when nothing is set, Echoes sends only material classified public, because Google may use what free keys send.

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

Sound, documents and text that need AI go to Google. Names and numbers in text are masked first; sound, scans and pictures are not.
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
- Work that needs AI waits or fails when the key, its limit or the department's cost limit does not allow it. The item says why.
