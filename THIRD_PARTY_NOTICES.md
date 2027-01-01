# Third-party software

The Echoes source code is under the MIT licence (`LICENSE`). What it depends on keeps its own licence. This is a summary, not legal advice.

## In the source build

| Part | Main dependencies | Licences |
|---|---|---|
| API (Rust) | axum, sqlx, tokio, rustls and others in `Cargo.lock` | Mostly MIT or Apache-2.0; also BSD, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0 |
| Web app | React, TanStack Virtual, MiniSearch, noble-hashes, uqr | MIT |
| Web fonts | Atkinson Hyperlegible Next, Noto Sans Tamil, STIX Two Text | SIL Open Font License 1.1 |
| Worker (Python) | WeasyPrint, pypdfium2, pdfminer.six, lxml, Pillow, python-docx, openpyxl, trafilatura and others in `workers/uv.lock` | Mostly MIT, BSD or Apache-2.0; certifi is MPL-2.0; pyphen is GPL, LGPL or MPL at your choice |
| Name finder (Python) | Presidio, GLiNER, spaCy, Transformers, PyTorch and others in `pii/uv.lock` | Mostly MIT, BSD or Apache-2.0; certifi and tqdm use MPL-2.0 |

## Models (downloaded, not part of this repository)

| Model | Licence |
|---|---|
| urchade/gliner_multi-v2.1 | Apache-2.0 |
| microsoft/mdeberta-v3-base (configuration and tokenizer) | MIT |

## Container images and system programs

The images that you build or pull contain or run other programs, among them FFmpeg (LGPL or GPL, depending on the build; Debian's is GPL),
Debian itself, fonts under the Open Font License, PostgreSQL, Caddy, and, only if switched on, Authentik, Prometheus and Grafana (AGPL-3.0).
If you only publish this source, their licences stay with their authors. If you hand built images or an offline bundle to others, you have to meet those licences yourself.

## Services

Speech, document reading and translation use the Google Gemini API, under Google's terms and at your cost. Echoes is not affiliated with Google.
