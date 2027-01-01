"""An in-process internal API that follows docs/CONTRACT.md section 7, served over real HTTP."""

from __future__ import annotations

import hashlib
import json
import re
import threading
import unicodedata
import uuid
from collections.abc import Callable
from email.parser import BytesParser
from email.policy import HTTP
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

from google_stub.hearing import decode, listen, second_ear

SECRET = "worker-secret-for-tests"
PURPOSES = {"translate", "summary", "extract", "statement_draft", "ocr", "describe_picture"}
MARK = re.compile(r"⟦/?\d+/?⟧")


class Reply(Exception):
    def __init__(self, status: int, code: str = "error", message: str = "Refused.", headers: dict | None = None):
        super().__init__(code)
        self.status, self.code, self.message, self.headers = status, code, message, headers or {}


class FakeApi:
    def __init__(self) -> None:
        self.blobs: dict[str, bytes] = {}
        self.uploads: dict[str, dict] = {}
        self.queue: list[dict] = []
        self.tokens: dict[str, str] = {}
        self.beats: list[dict] = []
        self.goodbyes: list[str] = []
        self.calls: list[tuple[str, dict]] = []
        self.heard: list[dict] = []
        self.results: dict[str, dict] = {}
        self.fails: dict[str, dict] = {}
        self.cancelled = False
        self.capabilities: dict | None = None
        self.violations: list[str] = []
        self.on: dict[str, Callable[[dict, int], object]] = {}
        self.on_transcribe: Callable[[dict, list, int], object] | None = None
        self.on_upload: Callable[[int], None] | None = None
        self.lock = threading.Lock()
        api = self

        class Handler(_Handler):
            fake = api

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()

    def blob(self, data: bytes) -> str:
        key = str(uuid.uuid4())
        self.blobs[key] = data
        return key

    def job(self, kind: str, context: dict) -> str:
        key = str(uuid.uuid4())
        self.queue.append({"id": key, "kind": kind, "context": context})
        return key

    def item(self, data: bytes, filename: str, mime: str = "application/octet-stream", **more: object) -> dict:
        return {
            "id": "0b0e7a52-9d1c-4a07-8a6e-6f0b2a7f5c11",
            "title": "Temu bual saksi",
            "filename": filename,
            "mime": mime,
            "kind": "document",
            "classification": "confidential",
            "sha256": hashlib.sha256(data).hexdigest(),
            "size": len(data),
            "created_at": "2026-12-20T02:00:00Z",
            **more,
        }

    def purpose_calls(self, purpose: str) -> list[dict]:
        return [body for name, body in self.calls if name == purpose]

    # Endpoints ------------------------------------------------------------------------------------------------------

    def claim(self, body: dict) -> dict | None:
        if body.get("stopping"):
            assert body["kinds"] == []
            self.goodbyes.append(body["worker_id"])
            return None
        assert set(body) == {"worker_id", "kinds", "capabilities"}
        self.capabilities = body["capabilities"]
        with self.lock:
            for n, job in enumerate(self.queue):
                if job["kind"] in body["kinds"]:
                    self.queue.pop(n)
                    token = uuid.uuid4().hex
                    self.tokens[token] = job["id"]
                    return {
                        "job": {"id": job["id"], "kind": job["kind"], "params": {}, "attempt": 1},
                        "token": token,
                        "context": job["context"],
                    }
        return None

    def transcribe(self, meta: dict, audio: bytes) -> object:
        assert set(meta) == {"start_ms", "duration_ms", "language_hints", "diarize", "pass"}, meta
        assert audio[:4] == b"fLaC"
        assert meta["duration_ms"] <= 12 * 60_000
        words = listen(decode(audio))
        with self.lock:
            self.heard.append(meta)
            count = len(self.heard)
        if self.on_transcribe:
            answer = self.on_transcribe(meta, words, count)
            if answer is not None:
                return answer
        general = ("ta" in meta["language_hints"]) != (meta["pass"] == "second")
        return hear(words, general, meta["diarize"], f"call-{count}")

    def generate(self, body: dict) -> object:
        assert set(body) == {"purpose", "input"}
        purpose, data = body["purpose"], body["input"]
        assert purpose in PURPOSES
        with self.lock:
            self.calls.append((purpose, data))
            count = len(self.purpose_calls(purpose))
        output = self.on[purpose](data, count) if purpose in self.on else DEFAULT[purpose](data)
        return {"model_call_id": f"{purpose}-{count}", "model": "fake", "output": output}


def unreadable(words: list[dict]) -> str | None:
    """What makes the API refuse a whole result (crates/api/src/content/readings.rs)."""
    covered = False
    for word in words:
        alt = word.get("alt")
        if (alt is None) != (word.get("alt_from") is None):
            return "another reading and where it comes from go together"
        if alt is not None and (len(alt) > 200 or any(unicodedata.category(c) == "Cc" for c in alt)):
            return "another reading is longer than 200 characters or has control characters"
        if alt is not None and word["alt_from"] not in ("second_model", "text_layer", "stored_value", "tracked_change"):
            return "it is not known where another reading comes from"
        covered = alt is not None or (covered and bool(word.get("alt_span")))
        if word.get("alt_span") and (alt is not None or not covered):
            return "alt_span needs an earlier word with another reading"
    return None


def hear(words: list, general: bool, diarize: bool, call: str) -> dict:
    labels: dict[int, str] = {}
    out = []
    if not general:
        for w in words:
            speaker = labels.setdefault(w.voice, f"spk:{len(labels)}") if diarize else None
            out.append(
                {
                    "text": w.text,
                    "start_ms": round(w.start * 1000),
                    "end_ms": round(w.end * 1000),
                    "speaker": speaker,
                    "language": "ms-MY",
                }
            )
        return {"model_call_id": call, "model": "gemini-transcribe-1", "timing": "word", "words": out, "text": ""}
    groups: list[list] = []
    for w in second_ear(words):
        if groups and groups[-1][-1].voice == w.voice and w.start - groups[-1][-1].end < 0.6 and len(groups[-1]) < 20:
            groups[-1].append(w)
        else:
            groups.append([w])
    for g in groups:
        speaker = labels.setdefault(g[0].voice, f"S{len(labels) + 1}") if diarize else None
        out.append(
            {
                "text": " ".join(w.text for w in g),
                "start_ms": round(g[0].start) * 1000,
                "end_ms": round(g[-1].end + 0.5) * 1000,
                "speaker": speaker,
                "language": "ta",
            }
        )
    return {"model_call_id": call, "model": "gemini-helium", "timing": "segment", "words": out, "text": ""}


def _translate(data: dict) -> dict:
    return {"segments": [{"id": s["id"], "text": shout(s["text"])} for s in data["segments"]]}


def shout(text: str) -> str:
    """A visible "translation": capitals with a mark, formatting markers untouched."""
    return "»" + "".join(p if MARK.fullmatch(p) else p.upper() for p in re.split(r"(⟦/?\d+/?⟧)", text))


def _statement(data: dict) -> dict:
    ids = [s["id"] for s in data["segments"]]
    if data["style"] == "qa":
        return {"blocks": [{"type": "qa", "question": "What?", "answer": "That.", "segment_ids": ids[:2]}]}
    return {"blocks": [{"type": "para", "text": "I say so.", "segment_ids": ids[:1]}]}


DEFAULT: dict[str, Callable[[dict], object]] = {
    "translate": _translate,
    "summary": lambda d: {"points": [{"text": "A point", "segment_ids": [d["segments"][0]["id"]]}]},
    "extract": lambda d: {
        "entities": [{"type": "person", "text": "Encik Ali", "segment_ids": [d["segments"][0]["id"]]}],
        "gaps": [{"question": "When?", "why": "No date."}],
    },
    "statement_draft": _statement,
    "describe_picture": lambda d: {"kind": "content", "title": "Van", "description": "A blue van."},
    "ocr": lambda d: {"blocks": [{"text": "Read from picture"}, {"text": "Second block"}], "language": "en"},
}


class _Handler(BaseHTTPRequestHandler):
    fake: FakeApi
    protocol_version = "HTTP/1.1"

    def log_message(self, *_: object) -> None:
        return

    def _send(self, status: int, body: object = None, headers: dict | None = None) -> None:
        data = b"" if body is None else body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        for name, value in (headers or {}).items():
            self.send_header(name, str(value))
        self.end_headers()
        self.wfile.write(data)

    def _handle(self) -> None:
        fake, url = self.fake, urlparse(self.path)
        raw = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        bearer = (self.headers.get("Authorization") or "").removeprefix("Bearer ")
        try:
            if url.path == "/internal/jobs/claim":
                if bearer != SECRET:
                    raise Reply(401)
                claim = fake.claim(json.loads(raw))
                self._send(200, claim) if claim else self._send(204)
                return
            job = fake.tokens.get(bearer)
            if job is None:
                raise Reply(401, "lease_lost")
            self._send(200, self._job(fake, job, url.path, parse_qs(url.query), raw))
        except Reply as reply:
            self._send(reply.status, {"error": {"code": reply.code, "message": reply.message}}, reply.headers)
        except AssertionError as broken:
            fake.violations.append(repr(broken))
            self._send(400, {"error": {"code": "contract", "message": "The fake API was called wrongly."}})
        except (BrokenPipeError, ConnectionResetError):
            pass

    do_GET = do_POST = _handle

    def _job(self, fake: FakeApi, job: str, path: str, query: dict, raw: bytes) -> object:
        if path.startswith("/internal/job/blobs/"):
            data = fake.blobs.get(path.rsplit("/", 1)[-1])
            if data is None:
                raise Reply(404, "not_found")
            return data
        if path == "/internal/job/blobs":
            assert set(query) == {"kind", "name", "mime"}
            assert query["kind"][0] in ("playback", "export", "translated_file", "picture")
            if fake.on_upload:
                fake.on_upload(len(fake.uploads))
            key = fake.blob(raw)
            fake.uploads[key] = {k: v[0] for k, v in query.items()}
            return {"id": key, "sha256": hashlib.sha256(raw).hexdigest(), "size": len(raw)}
        if path == "/internal/job/transcribe":
            head = f"Content-Type: {self.headers['Content-Type']}\r\n\r\n".encode()
            parts = {p.get_param("name", header="content-disposition"): p for p in
                     BytesParser(policy=HTTP).parsebytes(head + raw).iter_parts()}  # fmt: skip
            assert set(parts) == {"meta", "audio"}
            return fake.transcribe(json.loads(parts["meta"].get_payload(decode=True)), parts["audio"].get_payload(decode=True))
        body = json.loads(raw)
        if path == "/internal/job/heartbeat":
            assert set(body) == {"progress", "stage"} and 0 <= body["progress"] <= 1
            fake.beats.append(body)
            return {"cancelled": fake.cancelled}
        if path == "/internal/job/generate":
            return fake.generate(body)
        token = next(t for t, j in fake.tokens.items() if j == job)
        if path == "/internal/job/result":
            for segment in body.get("segments") or []:
                if wrong := isinstance(segment, dict) and unreadable(segment.get("words") or []):
                    fake.violations.append(wrong)
            fake.results[job] = body
            del fake.tokens[token]
            return {}
        if path == "/internal/job/fail":
            assert set(body) == {"code", "message", "retryable"}
            fake.fails[job] = body
            del fake.tokens[token]
            return {}
        raise Reply(404, "not_found")
