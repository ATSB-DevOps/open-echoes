"""Stand-in for Postmark, for tests only. POST /email stores a message; GET /messages returns them."""
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MESSAGES = []


class Handler(BaseHTTPRequestHandler):
    def reply(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))))
        if not self.headers.get("X-Postmark-Server-Token") or not body.get("From") or not body.get("To"):
            return self.reply(422, {"ErrorCode": 300, "Message": "missing token, From or To"})
        MESSAGES.append(body)
        self.reply(200, {"To": body["To"], "MessageID": f"stub-{len(MESSAGES)}", "ErrorCode": 0, "Message": "OK"})

    def do_GET(self):
        self.reply(200, MESSAGES)

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("0.0.0.0", 8498), Handler).serve_forever()
