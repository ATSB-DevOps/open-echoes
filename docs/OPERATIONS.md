# Echoes: operations guide

Transcription, translation and statement evidence, on your own servers. By Ordinexis.

Echoes turns recordings, video, documents and web pages into reviewed text in Malay, English, Mandarin, Tamil and more, translates
between them, and takes an interview from recording to a signed, locked statement with a file anyone can check.

Choose **Other** under **Also translate into** or **Into** for 31 additional written languages, including Traditional Chinese. Echoes was tested most with Malay, English, Mandarin and Tamil. Have a speaker of the selected language check the translation. Choosing a translation does not tell the speech model which languages to expect.

**This is a prototype.** Google Gemini is the default. Speech, second readings, scans and picture descriptions use Google. Text goes to the selected provider. Echoes blocks
material classified above "internal" by default, records every call, and asks Google not to store requests. Use a paid Google key: Google says it uses
content from free keys to improve its products.

What else leaves the server, and only when it is set up:

| To whom | What |
|---|---|
| Configured text AI servers | Text for translation, summaries, extraction and statement drafts, including eligible glossary terms for translation |
| The mail provider (Postmark or your SMTP server) | Addresses and names of people, sign-in codes, invitation links, links to set a new password, notices without case content, and the signed heads of the audit logs |
| The sign-in service (OpenID Connect) | Who signs in, and when. The Authentik that comes with Echoes runs on this server; any other one is somebody else's |
| Cloudflare or another tunnel or load balancer in front | Everything that passes: it decrypts the traffic, recordings and passwords included |
| Let's Encrypt | The host name, which becomes public in certificate logs, and an e-mail address |
| Web pages that a user imports, when an administrator turned that on | The address asked for, and the public address of this server |
| Receivers of webhooks | Which event happened to which item, by id |
| The place that `ECHOES_BACKUP_COPY` or you copy backups and audit heads to | Encrypted backups. The audit heads are readable. Those in the folder and in mails hold no names and nothing from a case, but for every log: the id of the department, the number of entries, the hash of the last one and the last checkpoint; and the time, the public key, its fingerprint and the signature. Whoever has several of them can see how busy which id was, and when. The mail provider sees the same in a mail with heads. A file downloaded from the audit page also names the departments |

## Picture descriptions

After a document, photograph or saved page is read, Echoes can send Google a clean copy of each picture and the requested language. Budget for up to one additional model call per picture, plus retries or manual runs. This uses the same key, classification policy and spending limit as reading scans. Echoes fetches no external pictures.

Under **Departments**, switch off **Describe pictures automatically** to stop new automatic runs. This defaults to on for existing departments too. Choose English or Bahasa Melayu there. Manual runs and reading words from scans remain available. To prevent all model calls use the department AI switch.

Workers with an explicit ECHOES_WORKER_KINDS list need describe_pictures on at least one worker. The default includes it. No new service or secret is needed. Automatic picture jobs follow ingest and requests from people in the queue. Allow storage for clean copies from each run. The inventory lists whole-page scans with at least 200 letters or digits and pictures beyond the limit without drawing or storing them. A request for one of them makes and keeps its copy. A full run starts new reviews. A single-picture run retains the reviews of all other pictures. The normal database and file backup covers them. Run verify-audit after restoring to check picture histories and stored copies too.

## Start (Docker)

You need Linux with Docker and Compose, `openssl` and `curl`. Allow 8 GB of memory or more: the name finder needs 4 GB and each worker up to 2 GB.

```bash
deploy/init.sh echoes.example.gov.my     # or: deploy/init.sh localhost
deploy/fetch-models.sh models            # about 1.2 GB, once
echo "ECHOES_MODELS=$PWD/models" >> .env
docker compose up -d --build --wait
```

Open `https://<host>:8443`, enter the setup code printed by `init.sh`, then configure AI under Settings. Only Google jobs need a Google key.

`init.sh` works without root, too. If it cannot give the folder `audit-heads` to the user of the service, it stops and names the one command that has to be run with
`sudo`. Where Docker maps its users to others (rootless, `userns-remap`), the folder has to belong to what user 10001 is there. Echoes raises an alert when it cannot save the heads.

HTTPS is required because browsers only allow microphone recording on secure pages. By default the proxy makes its own certificate; to use yours, put
`site.crt` and `site.key` in `deploy/proxy/certs` and set `ECHOES_TLS="/certs/site.crt /certs/site.key"` in `.env`.

### Behind Cloudflare Tunnel

Set `ECHOES_PUBLIC_URL=https://<name>` without a port, `ECHOES_LISTEN` to this machine's private address, and `ECHOES_TUNNEL_FROM` to the private address of the machine
running `cloudflared`, and `ECHOES_CLIENT_IP_HEADER=Cf-Connecting-Ip`. In the tunnel, add a public hostname with service `https://<private address>:8443`, then under TLS set **Origin Server Name** to your host name and turn
on **No TLS Verify** (Echoes uses its own certificate on the private side). Cloudflare decrypts traffic at its edge, so it is able to see what passes through; for
sensitive cases use the intranet address or your own certificate without a tunnel.

### Directly on the internet (NAT, Let's Encrypt)

Point the DNS name at your public address (DNS only, not proxied by Cloudflare). On the router forward public port 443 to `<private address>:8443` and public port 80 to
`<private address>:8081`. In `.env` set `ECHOES_PUBLIC_URL=https://<name>` **without a port**, set `ECHOES_TLS` to an e-mail address and remove `ECHOES_TUNNEL_FROM` and
`ECHOES_CLIENT_IP_HEADER`, then run `docker compose up -d`. For a new installation `deploy/init.sh <name> https://<name>` writes the address without the port.
With `:8443` left in it, sign-in and the links in e-mails lead to a port that nobody outside reaches.
The certificate is obtained and renewed automatically. Forward nothing else, except for single sign-on: forward public port 8444 to `<private address>:8444`, set
`ECHOES_SSO_LISTEN` to the private address, and leave `ECHOES_SSO_HOST` and `ECHOES_SSO_URL` out.

**Keep `secrets/master_key` safe and apart from the backups.** Without it the data cannot be read by anyone.

**Copy `audit-heads` to another machine every day**, or set `AUDIT_HEADS_TO` to a mailbox no Echoes administrator controls. With such a signed snapshot anyone can prove later that
the audit log **up to the entries that the snapshot names** was not rewritten, even by someone who controls the database. The file gives the number of the last entry of each log, and it proves that log up to that entry. Later entries, entries written while the snapshot was being made, and a department that had no entry yet are covered by the next one.
The proof is as good as the place is independent, so whoever runs Echoes must not be able to change the folder on the other machine, nor the mailbox. The first one is made within an hour after the setup. `docker compose exec api echoes-api export-heads` saves one more at any time, in a file
of its own, for example before work on the server.

| Option | Command |
|---|---|
| Single sign-on with Authentik | First set the lines of the table "Addresses for single sign-on" below in `.env`. Then `docker compose --profile sso up -d --wait`, and again after every change of these lines: what runs does not read them by itself. It worked when the check in that table fits and the sign-in page offers single sign-on. Echoes takes every address in Authentik as confirmed by your administrators: read the conditions at the e-mail mapping in `deploy/authentik/echoes.yaml` first |
| Prometheus and Grafana | `docker compose --profile monitoring up -d` |
| More files at the same time | `ECHOES_WORKERS=2` in `.env`, then `docker compose up -d --wait`. Each worker reads one file at a time and needs up to 2 GB of memory. Without Docker: `systemctl enable --now echoes-worker@2`. `ECHOES_GOOGLE_PARALLEL` limits the requests to Google for all workers together. What it brings: docs/DEVELOPMENT.md, "Several workers" |
| Install without internet | `deploy/offline-bundle.sh echoes.tar` on a connected machine. On the other one: `tar xf echoes.tar && cd echoes && sha256sum -c --quiet SHA256SUMS && docker load -i images.tar && deploy/init.sh <host> && docker compose up -d --no-build --wait` |
| Without Docker | `deploy/bare-metal/install.sh https://echoes.example.gov.my`, run it again to update. Settings are in `/etc/echoes/echoes.env`. It stops when the machine cannot lock the worker away from the network. Back up and restore with `ECHOES_BARE=1` in front of the commands below |
| Back up / restore | `deploy/backup.sh <folder> <passphrase-file>` / `deploy/restore.sh <folder>/echoes-<time> <passphrase-file>`. Read "Backups" below first |
| Check the audit log | `docker compose exec api echoes-api verify-audit` |

**Addresses for single sign-on.** With all three also `OIDC_BACKCHANNEL_URL=http://authentik-server:9000`. `<host>` is `ECHOES_HOST`; `sso.example.com` stands for a second public name, only for Authentik.

| | Direct (intranet) | Router (NAT) | Tunnel |
|---|---|---|---|
| Who reaches Authentik where | `https://<host>:8444` | `https://<host>:8444`; the router forwards public port 8444 to `<private address>:8444` | `https://sso.example.com`, port 443; a second public hostname in the tunnel with service `https://<private address>:8444`, Origin Server Name `sso.example.com` and No TLS Verify |
| `ECHOES_SSO_LISTEN` | address of the server | private address of the server | private address of the server |
| `ECHOES_SSO_HOST` | leave out | leave out | `sso.example.com` |
| `ECHOES_SSO_URL` | leave out | leave out | `https://sso.example.com` |
| `OIDC_ISSUER` | `https://<host>:8444/application/o/echoes/` | `https://<host>:8444/application/o/echoes/` | `https://sso.example.com/application/o/echoes/` |
| Check from another computer, outside for NAT and tunnel | `https://<host>:8444/application/o/echoes/.well-known/openid-configuration` | the same | `https://sso.example.com/application/o/echoes/.well-known/openid-configuration` |

The page of the check has to show an `issuer` that is letter for letter `OIDC_ISSUER`, with the `/` at the end. Echoes compares the two and otherwise lets nobody sign in this way.

In the direct case, too, `ECHOES_SSO_LISTEN` has to be set: without it Authentik answers on the server itself (127.0.0.1) and nowhere else. The first start of Authentik can take several minutes,
because it makes its database. If the command ends with `unhealthy` meanwhile, wait and give it again.

The administrator of Authentik is `akadmin`, and the first password is in `secrets/authentik_admin_password`. **If you started Authentik with Echoes 0.1.0, change that password now:**
there it was a text that everybody can read in `compose.yaml`, not the one in the file, and an update does not change it. Run `docker compose --profile sso exec authentik-server ak changepassword akadmin`
and enter a new one twice.

## Backups

```bash
deploy/backup.sh /var/backups/echoes /etc/echoes/backup-passphrase        # makes /var/backups/echoes/echoes-<time>/
deploy/restore.sh /var/backups/echoes/echoes-<time> <passphrase-file>     # only into a new installation
```

A backup holds the database and all encrypted files, and with single sign-on also the accounts in Authentik and the key that belongs to them. It is checked
before it counts: it opens again, and every file that its database names is in it with the right size. A folder whose name ends with the time, `echoes-20270131T023000Z`, was a good backup when it was made. With `.unfinished` or `.removing` behind it, it is none. Its `SHA256SUMS` says in the first line whether single sign-on belongs to it, and in the last one that it is complete.

**Not in a backup, so keep them elsewhere:** `secrets/master_key`, the passphrase, `.env`, certificates of your own in `deploy/proxy/certs`, and `audit-heads`. Without Docker: the value of `ECHOES_MASTER_KEY` in `/etc/echoes/echoes.env`, the passphrase, and `/var/lib/echoes-heads`.

While a backup runs, the file of what is disposed of stays on the disk until it is done, 12 hours at most. Its key is destroyed at once all the same, so nobody can read it.
Backups made before a disposal still hold the material **and** its key, sealed with the master key. It is gone for good only when those backups are gone.

### Backups by themselves

```bash
sudo install -d -m 700 /etc/echoes
sudo test -e /etc/echoes/backup.env || sudo install -m 600 deploy/backup/backup.env.example /etc/echoes/backup.env      # then edit it
sudo test -e /etc/echoes/backup-passphrase || openssl rand -base64 32 | sudo install -m 600 /dev/stdin /etc/echoes/backup-passphrase   # keep a copy elsewhere
sed "s|@ECHOES@|$PWD|" deploy/backup/echoes-backup.service | sudo tee /etc/systemd/system/echoes-backup.service > /dev/null
sudo cp deploy/backup/echoes-backup.timer /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now echoes-backup.timer
sudo systemctl start echoes-backup.service && journalctl -u echoes-backup.service -n 20   # try it now
```

The settings and the passphrase are only made when there are none: all of it can be run again, and what you wrote there stays. A new passphrase would not open the older backups.

Without systemd: `sed "s|@ECHOES@|$PWD|" deploy/backup/echoes-backup.cron | sudo tee /etc/cron.d/echoes-backup`. Set `ECHOES_BACKUP_COPY` to a command that brings each backup to another
machine. Without it every run ends with an alert; if you really want no copies, set it to `none`. A command that succeeds without doing anything looks like a copy, so set `ECHOES_BACKUP_CHECK` as well: it reads the sums of all files back from the other machine, `SHA256SUMS` included, and only when they fit the copy counts. After a good copy the newest 14 stay (`ECHOES_BACKUP_KEEP`). Every backup in the folder is read again in full each day before an old one goes. If that reads too much for your disk, keep fewer.

**Old ones are removed only when everything in the folder is in order.** Whatever has a name that begins with `echoes-` has to be a whole backup that is not later than the new one, or the rest of one that was cut off, may hold nothing else, and may not have a date that there is not, or that has not come yet. If one is damaged or something else is there, nothing is removed, and Echoes raises an alert until you
have repaired it or moved it away: the log names it (`journalctl -u echoes-backup.service`). Until then the folder grows. Other names are not looked at, only `.lock` is reserved: it keeps two runs apart, and a file of that name is not changed.

Echoes raises an alert when the last daily run failed, whatever the reason, also when the settings are missing; when the copy could not be confirmed, is not set up, or was not reported within 6 hours after the backup began; when the older backups are not in order; and when the last good backup is
older than 26 hours. That last one is the safety net: it needs nothing from the backup itself, so it also comes when the timer is off or the server could not tell Echoes anything. `systemctl status echoes-backup.service`
shows why. A backup that you make by hand does not end an alert about the copy: start `deploy/backup-daily.sh` again. Two things nobody but you can see: whether the two commands really speak with the other machine
(without `ECHOES_BACKUP_CHECK` Echoes believes the copy command, and the log says so), and whether a backup can be restored there. Try both.

### Restore

Install Echoes on the new machine, put the original `secrets/master_key` and your `.env` in place, and run `deploy/restore.sh`. (Without Docker: replace only the value of `ECHOES_MASTER_KEY` in the new `/etc/echoes/echoes.env` and keep its other settings.) It refuses an installation that is in use, a single sign-on in which somebody has entered people, any database that Echoes did not make, and a backup of which a part or a line of `SHA256SUMS` is missing. Before it stops anything it says what the backup holds, single sign-on included. Backups of version 0.1.0 can be restored, too: they did not note whether single sign-on belongs to them, so look at that line.
If it stops, start **the same command again**. Its last line says how far it came:

| It says | What happened | The same command then |
|---|---|---|
| RESTORE NOT STARTED | Nothing was stopped, and no data was changed | Checks everything again |
| RESTORE NOT FINISHED | The restored data is not in place. The line says whether Echoes is certainly stopped | Loads again from the start |
| IT IS NOT KNOWN WHETHER THE DATA IS IN PLACE | The database server stopped answering at the last step | Finds out, and goes on from there |
| THE DATA IS IN PLACE | Nobody confirmed that Echoes runs and that its audit logs check out, for example with the wrong master key | Loads nothing. It starts Echoes and checks the audit logs |
| ECHOES IS RESTORED AND CHECKED | Only what the line names is not certain: whether single sign-on runs, or whether a note was taken away | Does that |

Nothing that was there before is removed. The unused database of the new installation stays as `echoes_before_<time>_...`, one of Authentik as `authentik_before_<time>_...`, and its key beside the new one.
The last lines name them. Look at them, and drop them when nobody needs them: `docker compose exec postgres dropdb -U postgres <name>`.

### A backup says that files are missing

Then the storage folder lost something, or an earlier version removed a file. The message lists the ids. Files never change, so look for them in an older backup: open it in an empty folder with
`gpg -d files.gpg | tar -x ./blobs/<first 2 characters>/<id without dashes>` and put them back with the same owner and rights. If no backup has them, the material is lost: dispose of the items concerned,
and backups work again. To restore an old backup that lacks files when there is no better one, set `ECHOES_INCOMPLETE=1`.

## A new master key

Make a backup first. Then, in the folder of Echoes:

```bash
docker compose stop api                       # the database keeps running
[ -e secrets/master_key.new ] || openssl rand -base64 32 > secrets/master_key.new   # never write over one that may be in use already
chmod 444 secrets/master_key.new
docker compose run --rm --no-deps -v "$PWD/secrets/master_key.new:/run/secrets/master_key.new:ro" api \
  rotate-master-key /run/secrets/master_key /run/secrets/master_key.new
```

The service `api` has all that the command needs: the key in use, and its own database login (`echoes_app`; not the one of the owner). `-v` adds the new key. Go on only when it says
`the master key is changed` or `nothing to do: the key in ... is already the one that fits`:

```bash
old=secrets/master_key.until-$(date +%F-%H%M%S)      # ln never replaces a file, and only when it worked the new key takes its place
[ -s secrets/master_key.new ] && ln -T secrets/master_key "$old" && mv -fT secrets/master_key.new secrets/master_key
docker compose up -d --wait
```

- It changes everything or nothing. If it was interrupted, give the same `docker compose run` command again, with the same two files: it finishes the work or says that there is nothing to do.
- While `api` still runs, the command ends with an error and changes nothing (`Address already in use` from Docker, or that Echoes is running).
- With the wrong key Echoes does not start, and `docker compose logs api` names the id of the key that fits. The command shows the same id.
- Copy the new key to a safe place, away from the backups. Move the old one there too, and keep it as long as you keep backups made before the change: to restore one of them, that key has to be `secrets/master_key`.
- The signing key of the audit logs and its fingerprint stay the same.
- Without Docker: stop `echoes-api`, run `/opt/echoes/bin/echoes-api rotate-master-key OLD_KEY_FILE NEW_KEY_FILE` as the user `echoes` with the settings of `/etc/echoes/echoes.env`, and put the new key there as `ECHOES_MASTER_KEY`.

## OpenAI-compatible text servers

Set ECHOES_LOCAL_AI_HOSTS on the API to exact comma-separated host names or private IPs without ports, for example gpu.example.test,10.4.0.9. Restart the API after changes. An empty list permits no own-network servers. Use a dedicated inference host outside the Echoes machine, trusted proxies and container networks. Every address returned must be private (RFC 1918 or IPv6 unique local). Only listed private servers may use plain HTTP. Prefer HTTPS to protect text and bearer keys. Outside servers require public HTTPS. The API checks DNS and pins the connection on every request, with redirects and proxies disabled.

Block outbound internet from local inference servers. Some can forward requests to cloud services. Check the model locally before confirming it in Settings. See the administrator guide in the repository. The server must accept GET /v1/models and POST /v1/chat/completions with a JSON schema. Test with invented text before handling case material. Do not rely on the models list alone.

ECHOES_GOOGLE_PARALLEL sets the concurrent call limit separately for Google and each origin. Back-off is independent. Google and all outside endpoints share one daily cost limit per department. Local calls are counted at zero cost. For an outside endpoint enter one USD price per million combined tokens. Missing usage is estimated. Check invoices. A changed endpoint stops existing jobs from sending there or silently switching to another service. The register identifies the destination and Health shows its latest outcome.

## Not built yet

Asked for or planned, and not in this version:

- **Connectors.** No Google Drive, no Microsoft 365 (OneDrive, SharePoint), no S3 and no watched folders. Material comes in by upload, recording, or the address of a web page. Files are stored on the disk of the server only.
- **Local speech and vision.** Speech, second readings, scans and picture descriptions still need Google. Text jobs can run locally without Google.
- **Old Office files** (.doc, .xls, .ppt). Echoes recognises them and asks for .docx, .xlsx or .pptx.
- **Translated PDFs that keep their layout.** A translated PDF is a new document with the source and the translation side by side. Word, Excel and PowerPoint files do keep theirs.
- **Local measurements and GPU packages.** The planned comparison of accuracy between Google and local models, and packages for servers with GPUs, wait for the local models. So does a gateway between Echoes and several models.
- **Other places for the master key.** It is a file (or a setting without Docker). There is no Vault, hardware module or TPM.
- **An encrypted search index.** A search opens the items that you may see one by one, the newest first: up to 1,000 of them, and fewer when it has 50 hits (at most 5 from one item) or has taken 8 seconds. When it ended before the last item it says so.
- **High availability.** One server with one database. When it fails, a backup is restored on another one.
- **Signed update files.** The bundle for machines without internet has checksums, which show damage but not who made it.

## Handing evidence to others

A recipient must not check a pack with the checker inside the same ZIP: whoever forges a pack can forge that as well. Every installation offers both checkers at the address that people type, `ECHOES_PUBLIC_URL` in `.env`, with `/verify/` behind it: **`https://<host>:8443/verify/`** in an intranet, `https://<name>/verify/` behind a router or a tunnel. With them stand their
SHA-256 and the fingerprint of its key, for anybody and without signing in. Give the address and the fingerprint by telephone or letter. If outsiders cannot reach your Echoes, put the two files from that page and
the page's text on your organisation's website. The page tells nothing about cases.

## Many files at once

People add up to 1,000 files as a batch on the page of a case. For a folder on a computer or server there is a script. It needs Python 3.11 or newer and nothing else:

```bash
export ECHOES_API_KEY=ech_...            # or --key-file FILE. Never on the command line, where others on the machine can read it
tools/echoes-import /srv/recordings --server https://echoes.example.gov.my --workspace <id of the case> --classification confidential
```

Make the key under Integrations: a service account with the scopes `items:read` and `items:write`, which is an operator of the case. The script may be interrupted and started again with the same command: what has arrived is not sent again, and new files in the folder are. It keeps their names in `~/.local/state/echoes-import`, readable only by you. A file whose name, size or time has changed counts as a new one. When the batch was stopped in Echoes, the script says so and ends with 1; let it carry on there and start the script again. It also ends with 1 when a folder or a file could not be read, which it names, and when you have 50 unfinished batches: start it again when some are finished. It ends with 3 and sends nothing when the file given with `--state` belongs to another folder, server or case, or when the classification is another one while files that were announced before are still on their way. Leave `--state` out, and each folder, server and case has a file of its own.

**Who is next.** What a person asked for goes first, then urgent batches, then what Echoes starts by itself, then the other batches. Within each of these the departments take turns, and within a department its people and batches. Whoever has waited 10 minutes without being served moves up one step, and another after each further 10 minutes, so nothing waits for ever.

When a department reaches its daily limit, paid batch jobs wait until the next day or until the limit is raised. Local work continues. A provider pause longer than a minute holds only batch work for that provider.

## Logs

Docker keeps at most 5 files of 20 MB for each service. An installation made before this limit covered the database and Authentik gets it when `docker compose up -d` makes those containers anew.

## Parts

| Folder | What |
|---|---|
| `crates/api` | Rust service: access, encryption, audit, AI calls, integration API |
| `workers` | Python worker: audio, documents, exports. Has no internet route |
| `web` | Browser app |
| `deploy` | Docker, bare metal, backup, sign-in and monitoring set-up |
| `tools/echoes-import` | Sends a folder, see "Many files at once" |
| `tools/google-stub` | Stand-in for Google, for tests only |

Read `docs/PILOT.md` before the first real use. `docs/DEVELOPMENT.md` is the guide for developers, `docs/CONTRACT.md` describes the design in detail. The integration API is described in the app under Integrations and at `/api/v1/openapi.json`.

## Names and numbers in text

Text masking is on by default. Before asking for a translation, summary, facts or a statement draft, Echoes replaces detected names, MyKad and passport numbers, phone numbers, email addresses, accounts, cards and number plates with codes. It puts the spellings back here. The source and stored transcript stay unchanged. Organisations, places, dates, times and amounts normally remain visible.

**Sound, scans and pictures go to the model without masking.** Vocabulary accompanying sound can contain names. For sensitive cases use the classification limit to prevent those calls. The private finder needs 4 GB of memory. A failure makes protected work wait.

On our own test set, the finder marked names with exact boundaries in 30 of 30 Malay lines, 30 of 30 English lines, 28 of 30 Chinese lines, 29 of 30 Tamil lines and 30 of 30 mixed-language lines. It changed 2 of 200 ordinary lines that contained nothing private. All 200 separate MyKad, phone, email and card examples matched. Real recordings are harder.

Open **Details** and **What the AI sees**. Review the list, type a missed name under **Mask this too**, then check the preview. This cannot recall text already sent. Review any translation too before making a redacted copy. Check the finished copy for missed names and clues to identity before sharing it. It is not the original record.

For a build, fetch the two models with `deploy/fetch-models.sh` and set ECHOES_MODELS to the folder that holds them (without it the build looks in /shared/models). The image build verifies those files. Run deploy/init.sh with the existing host before an upgrade to add pii_secret. The offline bundle includes the built image. For local development, run the following from the repository with ECHOES_PII_SECRET_FILE set to the absolute path of the same private secret file for both processes. The default listener is 127.0.0.1 on port 8402.

```bash
sh pii/prepare.sh /shared/models /tmp/echoes-model
cd pii
uv sync --frozen
PII_MODEL=/tmp/echoes-model OMP_NUM_THREADS=4 .venv/bin/python server.py
```
