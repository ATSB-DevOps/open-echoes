"""Private HTTP listener. No access log and no exception trace from a request."""

import hmac
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import BoundedSemaphore, Lock
from time import monotonic

from finder import VERSION, Finder

slots = BoundedSemaphore(5)
model = Lock()
waiting = 0
last_seconds = 0.0


class Server(ThreadingHTTPServer):
    def handle_error(self, request, client_address):
        pass

    def get_request(self):
        sock, address = super().get_request()
        sock.settimeout(5)
        return sock, address


class Request(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status, body=None):
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(body).encode())

    def do_GET(self):
        self.reply(
            200 if self.path in ("/readyz", "/healthz") else 404,
            {"version": VERSION, "queue": waiting, "seconds": last_seconds},
        )

    def do_POST(self):
        global waiting, last_seconds
        start = monotonic()
        if self.path != "/find" or not hmac.compare_digest(
            self.headers.get("Authorization", "").encode(), secret
        ):
            return self.reply(403)
        if not slots.acquire(False):
            return self.reply(503)
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= 1048576:
                return self.reply(413)
            texts = json.loads(self.rfile.read(length))["texts"]
            if not 0 < len(texts) <= 1024 or sum(len(t["text"]) for t in texts) > 64000:
                return self.reply(413)
            if any(
                not isinstance(t["text"], str)
                or not isinstance(t["id"], (str, int))
                or not isinstance(t.get("language"), (str, type(None)))
                for t in texts
            ):
                return self.reply(400)
            waiting += 1
            locked = model.acquire(timeout=20)
            waiting -= 1
            if not locked:
                return self.reply(503)
            try:
                result = finder.find([t["text"] for t in texts], start + 90)
            finally:
                model.release()
            last_seconds = monotonic() - start
            if last_seconds > 90:
                return self.reply(503)
            self.reply(
                200,
                {
                    "version": VERSION,
                    "texts": [
                        {"id": t["id"], "spans": h}
                        for t, h in zip(texts, result, strict=True)
                    ],
                },
            )
        except Exception:  # noqa: BLE001
            self.reply(503)
        finally:
            slots.release()


if __name__ == "__main__":
    token = Path(os.environ["ECHOES_PII_SECRET_FILE"]).read_bytes().strip()
    if not token:
        raise SystemExit(1)
    secret = b"Bearer " + token
    finder = Finder()
    Server(
        (os.getenv("PII_BIND", "127.0.0.1"), int(os.environ.get("PII_PORT", "8402"))),
        Request,
    ).serve_forever()
