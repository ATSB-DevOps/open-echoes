<p align="center"><img src="web/public/icon.svg" width="72" alt="Echoes"></p>

<h1 align="center">Echoes</h1>

<p align="center"><b>From recording to signed statement, with a trail anyone can check.</b><br>
Transcription, translation and statement evidence for Malay, English, Mandarin, Tamil and more. Self-hosted. MIT licensed. By Ordinexis.</p>

![The transcript of an interview, with words to check marked](docs/images/transcript.png)

## Why Echoes

Interviews, hearings and case files are still typed up by hand, in several languages, often mixed in one sentence. A transcription tool gives you text.
Echoes is built for what comes after: **checking it, signing it, and showing later that nobody changed it**.

- **Check, don't retype.** Play any passage, jump between doubtful words, and see which text a machine wrote and which a person checked.
- **Four main languages, and translation into 31 more.** Mixed speech is expected. Documents, scans, pictures and web pages work too.
- **Statements with a proper workflow.** Write, review, read back, sign, lock.
- **Evidence you can hand over.** A signed pack with the original file, every change and the audit trail, and a checker the recipient runs without an account.
- **Your rules for AI.** Choose which material may leave, mask names and numbers in text, cap the daily cost, and see every call.
- **Your own AI server for text work.** Run translation, summaries, extraction and statement drafts on an OpenAI-compatible server. Speech and scans still use Google.
- **Built for teams.** Departments, cases, three roles, two-step sign-in, single sign-on, legal hold and disposal.

## Use cases

| Who | What they do with it |
|---|---|
| Enforcement and investigation teams | Record interviews, prepare statements, hand over evidence packs |
| Legal and compliance | Review recordings and documents in several languages, with a record of who changed what |
| HR and internal audit | Transcribe hearings and inquiries, with access limited to the people on the case |
| Regulators and public bodies | Handle batches of up to 1,000 files, and translate for officers who don't speak the language |
| Researchers and media | Turn interviews into searchable, corrected and translated text |

## Screenshots

All names and cases shown are invented.

**My work: what needs attention, what needs checking, what is still running**

![My work](docs/images/my-work.png)

**Add a file, record in the browser, or fetch a web page**

![Add a recording or file](docs/images/add.png)

**Evidence pack**

![Evidence tab](docs/images/evidence.png)

**Dashboard**

![Dashboard](docs/images/dashboard.png)

## Before you start

- **Echoes is a prototype.** It has had no independent security audit, and its accuracy on real case recordings has not been measured.
- **AI destinations.** Google Gemini is the default. Speech, second readings, scans and picture descriptions require Google. Translation, summaries, extraction and statement drafts can use OpenAI-compatible servers on your own network or outside. See the [administrator guide](docs/ADMIN_GUIDE.md).
- **Use a paid key for Google processing of real material.** Google may use what free keys send to improve its products.
- It helps people prepare records. Whether a court accepts one is the court's decision.

## Install

### 1. What you need

| | |
|---|---|
| Server | Linux, 8 GB of memory or more (16 GB is comfortable), about 20 GB of free disk to build and start |
| Software | Docker Engine with Compose v2, `git`, `openssl`, `curl` |
| Accounts | A [Google Gemini API key](https://aistudio.google.com/apikey) for Google jobs. Local text AI needs no Google key. E-mail (Postmark or SMTP) is optional |

### 2. Get the code and create the secrets

```bash
git clone https://github.com/ATSB-DevOps/open-echoes.git
cd open-echoes
deploy/init.sh localhost        # or the name people will type: deploy/init.sh echoes.example.com
```

This writes `.env` and `secrets/` and prints a **setup code**. Never commit either of them.
If it asks you to run one command with `sudo`, run it.

### 3. Download the name-masking models

```bash
deploy/fetch-models.sh models   # about 1.2 GB, checked against fixed fingerprints
echo "ECHOES_MODELS=$PWD/models" >> .env
```

### 4. Build and start

```bash
docker compose up -d --build --wait
```

The first build takes a while. By default Echoes listens on this machine only. To reach it from others, set `ECHOES_LISTEN` in `.env` to the server's
private address and run the command again.

### 5. First sign-in

1. Open `https://localhost:8443` (or your name). The browser warns about the certificate that Echoes made for itself.
2. Enter the setup code and create the administrator.
3. Under **Settings**, configure **Text AI** for optional endpoints. For Google jobs, add the Google key, say whether it is **Paid** or **Free**, and choose **Test the key**.
4. Create a case, then **Add a recording or file**.

### If something does not work

| Symptom | Try |
|---|---|
| A service is not healthy | `docker compose ps`, then `docker compose logs api worker pii` |
| The build cannot find the models | Check the `ECHOES_MODELS` line in `.env` |
| Nothing is transcribed | Test the key in **Settings**. With a free key only material classified public is sent |
| The microphone is not offered | Browsers record only on HTTPS pages |

Own certificate, Cloudflare Tunnel, Let's Encrypt, single sign-on, monitoring, backups and installing without Docker: see the [operations guide](docs/OPERATIONS.md).

## How it is built

A Rust API, a Python worker with no route to the internet, a React web app, PostgreSQL with row-level security, and Caddy in front.
Content is encrypted by the application before it reaches the database or disk.

## Documentation

| Guide | For |
|---|---|
| [User guide](docs/USER_GUIDE.md) | Officers and reviewers |
| [Administrator guide](docs/ADMIN_GUIDE.md) | Whoever sets it up and looks after it |
| [Operations](docs/OPERATIONS.md) | Network setups, backups, keys, limits |
| [Pilot notes](docs/PILOT.md) | Before real use |
| [Developer guide](docs/DEVELOPMENT.md) and [design contract](docs/CONTRACT.md) | Changing the code |
| [Contributing](CONTRIBUTING.md) and [security](SECURITY.md) | Taking part |

## Licence

[MIT](LICENSE). Third-party parts keep their own licences: see [notices](THIRD_PARTY_NOTICES.md).
