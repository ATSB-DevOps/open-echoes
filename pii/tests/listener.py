"""One real loopback finder per Cargo integration test binary, until its pipe closes."""

import os
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Thread

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import server

with TemporaryDirectory() as directory:
    target = str(Path(directory) / "model")
    subprocess.run(
        ["sh", "prepare.sh", os.getenv("ECHOES_MODELS", "/shared/models"), target],
        check=True,
        stdout=subprocess.DEVNULL,
    )
    os.environ["PII_MODEL"] = target
    server.secret = b"Bearer " + sys.stdin.buffer.readline().strip()
    server.finder = server.Finder()
    with server.Server(("127.0.0.1", 0), server.Request) as http:
        thread = Thread(target=http.serve_forever)
        thread.start()
        try:
            print(f"http://127.0.0.1:{http.server_port}", flush=True)
            sys.stdin.buffer.read()
        finally:
            http.shutdown()
            thread.join()
