"""HTTP side of the stub.

    python -m google_stub --port 8499      then set GOOGLE_API_BASE=http://127.0.0.1:8499

Any API key works except one that starts with "invalid" (401) or "forbidden" (403).

Faults can be asked for in two ways:
- POST /_stub/faults {"fault": "429", "times": 2, "retry_after": 1, "delay_ms": 0, "model": "gemini-helium"}
  affects the next requests, in order; GET /_stub/requests lists what came in (never its content); POST /_stub/reset.
- the words "stub:429" in any text of a request do it once for that text, so a repeat succeeds; "stub:429!" always.
Faults: 429, quota, 500, 503, 403, slow, malformed (the model's JSON is cut off), garbage (the HTTP body is not JSON),
missing (a translation lacks its last segment), invented (citations of segments that do not exist), incomplete, blocked.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import threading
import time
from datetime import UTC, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from .answers import structured, transcript
from .hearing import RATE, decode
from .rules import TRANSCRIBE, Refused, check

MAX_BODY = 100 * 1024 * 1024
_MARK = re.compile(r"stub:(429|quota|500|503|403|slow|malformed|garbage|missing|invented|incomplete|blocked)(!?)")


class State:
    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.queue: list[dict] = []
        self.requests: list[dict] = []
        self.seen: set[str] = set()

    def reset(self) -> None:
        with self.lock:
            self.queue.clear()
            self.requests.clear()
            self.seen.clear()

    def add(self, fault: dict) -> None:
        with self.lock:
            self.queue += [dict(fault) for _ in range(int(fault.get("times", 1)))]

    def take(self, request: dict) -> dict:
        """Faults for this request: from the queue first, then from words in its text."""
        with self.lock:
            for n, fault in enumerate(self.queue):
                if fault.get("model") in (None, request["model"]):
                    return self.queue.pop(n)
            for part in request["content"]:
                for name, always in _MARK.findall(part.get("text", "")):
                    key = hashlib.sha256(f"{name}{part['text']}".encode()).hexdigest()
                    if always or key not in self.seen:
                        self.seen.add(key)
                        return {"fault": name}
        return {}


def _refusal(fault: dict) -> Refused | None:
    wait = {"Retry-After": str(fault.get("retry_after", 1))}
    return {
        "429": Refused(429, "rate_limit_exceeded", "You have exceeded the per-minute request limit.", wait),
        "quota": Refused(429, "quota_exceeded", "You have exceeded your daily quota.", {"Retry-After": "3600"}),
        "500": Refused(500, "api_error", "An unexpected error occurred on the server."),
        "503": Refused(503, "service_unavailable", "The service is temporarily overloaded.", wait),
        "403": Refused(403, "permission_denied", "Your API key lacks permission for this resource."),
        "blocked": Refused(400, "prohibited_content", "Prohibited content guidelines blocked the request."),
    }.get(str(fault.get("fault")))


def respond(request: dict, fault: dict) -> dict:
    """The body of a successful answer."""
    kind = str(fault.get("fault", ""))
    seconds = sum(len(decode(c["data"])) / RATE for c in request["content"] if c["type"] == "audio")
    if request["asr"] and request["asr"]["speakers"] and seconds > 900:
        raise Refused(400, "invalid_request", "Speaker diarization supports recordings up to 15 minutes.")
    if request["model"] == TRANSCRIBE:
        content = transcript(request)
    else:
        answer = structured(request, {kind})
        plain = (request["format"] or {}).get("schema") is None
        text = "[stub] ok" if plain else json.dumps(answer, ensure_ascii=False)
        content = {"type": "text", "text": text[: len(text) * 2 // 3] if kind == "malformed" else text}
    now = datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
    counts = {"audio": round(seconds * 32), "text": sum(len(c.get("text", "")) // 4 + 1 for c in request["content"])}
    counts["image"] = 258 * sum(c["type"] == "image" for c in request["content"])
    total_in, total_out = sum(counts.values()), len(content["text"]) // 4 + 1
    steps: list[dict] = [{"type": "model_output", "content": [content]}]
    thoughts = 0
    if request["model"] != TRANSCRIBE:
        thoughts = 12
        steps.insert(0, {"type": "thought", "signature": "c3R1Yg=="})
    seed = json.dumps(content, sort_keys=True).encode()
    return {
        "id": "stub_" + hashlib.sha256(seed).hexdigest()[:24],
        "object": "interaction",
        "model": request["model"],
        "status": "incomplete" if kind == "incomplete" else "completed",
        "created": now,
        "updated": now,
        "steps": steps,
        "usage": {
            "input_tokens_by_modality": [{"modality": k, "tokens": v} for k, v in counts.items() if v],
            "total_input_tokens": total_in,
            "total_cached_tokens": 0,
            "total_output_tokens": total_out,
            "total_thought_tokens": thoughts,
            "total_tool_use_tokens": 0,
            "total_tokens": total_in + total_out + thoughts,
        },
    }


class Handler(BaseHTTPRequestHandler):
    server_version = "google-stub"
    protocol_version = "HTTP/1.1"
    state: State

    def log_message(self, *_: object) -> None:
        return

    def _send(self, status: int, body: object, headers: dict[str, str] | None = None) -> None:
        data = body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=UTF-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("X-Stub", "1")
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(data)

    def _body(self) -> object:
        length = int(self.headers.get("Content-Length") or 0)
        if length > MAX_BODY:
            self.close_connection = True
            raise Refused(413, "request_entity_too_large", "Inline requests are limited to 100 MB.")
        raw = self.rfile.read(length)
        try:
            return json.loads(raw)
        except ValueError:
            raise Refused(400, "invalid_request", "The request body is not valid JSON.") from None

    def do_GET(self) -> None:
        if self.path == "/_stub/requests":
            with self.state.lock:
                self._send(200, {"items": list(self.state.requests)})
        elif self.path == "/_stub/health":
            self._send(200, {"ok": True})
        else:
            self._send(404, {"error": {"code": "not_found", "message": "The requested resource was not found."}})

    def do_POST(self) -> None:
        record: dict = {"path": self.path.split("?")[0], "model": None, "status": 200, "fault": None}
        try:
            body = self._body()
            if self.path == "/_stub/reset":
                self.state.reset()
                self._send(200, {"ok": True})
                return
            if self.path == "/_stub/faults":
                self.state.add(body if isinstance(body, dict) else {})
                self._send(200, {"ok": True})
                return
            if self.path != "/v1beta/interactions":
                raise Refused(404, "not_found", "The requested resource was not found.")
            key = self.headers.get("x-goog-api-key", "")
            if not key or key.startswith("invalid"):
                raise Refused(401, "authentication", "The API key is missing, invalid, or expired.")
            if key.startswith("forbidden"):
                raise Refused(403, "permission_denied", "Your API key lacks permission for this resource.")
            request = check(body)
            record["model"] = request["model"]
            fault = self.state.take(request)
            record["fault"] = fault.get("fault")
            if fault.get("fault") == "slow" or fault.get("delay_ms"):
                time.sleep(float(fault.get("delay_ms", 5000)) / 1000)
            refusal = _refusal(fault)
            if refusal:
                raise refusal
            if fault.get("fault") == "garbage":
                self._send(200, b'{"id": "stub", "steps": [')
                return
            self._send(200, respond(request, fault))
        except Refused as refused:
            record["status"] = refused.status
            self._send(refused.status, {"error": {"code": refused.code, "message": refused.message}}, refused.headers)
        except (BrokenPipeError, ConnectionResetError):
            record["status"] = 499
        finally:
            if not self.path.startswith("/_stub/"):
                with self.state.lock:
                    self.state.requests = [*self.state.requests[-999:], record]


def serve(host: str = "127.0.0.1", port: int = 0) -> ThreadingHTTPServer:
    handler = type("BoundHandler", (Handler,), {"state": State()})
    server = ThreadingHTTPServer((host, port), handler)
    server.daemon_threads = True
    return server


def main() -> None:
    parser = argparse.ArgumentParser(description="Local stand-in for Google's Interactions API")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8499)
    args = parser.parse_args()
    server = serve(args.host, args.port)
    print(f"google-stub listening on http://{args.host}:{server.server_address[1]}", flush=True)
    server.serve_forever()
