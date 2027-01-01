"""tools/echoes-import against a stand-in for the API that loses answers and refuses for a while."""

import hashlib
import json
import os
import random
import signal
import subprocess
import sys
import threading
import time
import urllib.parse
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

TOOL = Path(__file__).parents[2] / "tools" / "echoes-import"
WORKSPACE = str(uuid.uuid4())
PART = 1000


class Fake:
    """Batches and uploads as in section 40 of the contract."""

    def __init__(self, trouble: float = 0.0):
        self.batches: dict[str, dict] = {}
        self.uploads: dict[str, dict] = {}
        self.items: list[tuple[str, bytes]] = []
        self.trouble, self.random = trouble, random.Random(7)
        self.lock = threading.Lock()
        self.seen: list[str] = []
        self.stopped = False
        self.halted: set[str] = set()  # the same for single batches
        self.most: int | None = None  # unfinished batches
        self.checking = False  # what arrived has not been looked at yet
        self.on_upload = lambda file: None
        fake = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_):
                pass

            def answer(self):
                body = self.rfile.read(int(self.headers.get("content-length") or 0))
                with fake.lock:
                    dice = fake.random.random()
                    fake.seen.append(self.command + " " + self.path)
                    assert self.headers["authorization"] == "Bearer ech_test"
                    if dice < fake.trouble / 2:
                        status, value = 503, {"error": {"code": "busy", "message": "Not now."}}
                    else:
                        status, value = fake.route(self.command, self.path.removeprefix("/api/v1"), body, self.headers)
                if fake.trouble / 2 < dice < fake.trouble:
                    self.close_connection = True  # it was done, and nobody hears of it
                    return
                data = json.dumps(value).encode()
                self.send_response(status)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            do_GET = do_POST = do_PUT = answer

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def route(self, method: str, path: str, body: bytes, headers) -> tuple[int, dict]:
        path, _, query = path.partition("?")
        parts = path.strip("/").split("/")
        if parts == ["batches"]:
            b = json.loads(body)
            for n, f in enumerate(b["files"], 1):
                if f["filename"].endswith(".exe"):
                    return 400, {"error": {"code": "unsupported_type", "message": f"File {n}: This type is not read.", "file": n}}
            if len(b["files"]) > 1000 or b["language_hints"] == ["xx"]:
                return 400, {"error": {"code": "invalid_request", "message": "No."}}
            old = next((x for x in self.batches.values() if x["asked"]["reference"] == b["reference"]), None)
            if old:
                assert old["asked"] == b
                return 200, {"id": old["id"]}
            if self.most is not None and sum(any(f["item"] is None for f in x["files"]) for x in self.batches.values()) >= self.most:
                return 409, {"error": {"code": "too_many_batches", "message": "Too many."}}
            new = {
                "id": str(uuid.uuid4()),
                "asked": b,
                "files": [{**f, "id": str(uuid.uuid4()), "item": None} for f in b["files"]],
            }
            self.batches[new["id"]] = new
            return 200, {"id": new["id"]}
        if parts[0] == "batches" and parts[1] not in self.batches:
            return 404, {"error": {"code": "not_found", "message": "Not found."}}
        stopped = self.stopped or parts[1] in self.halted
        if parts[0] == "batches" and len(parts) == 2:
            files = self.batches[parts[1]]["files"]
            unsent = sum(f["item"] is None for f in files)
            counts = {"missing": 0, "received": 0, "stopped": 0, "stopped" if stopped else "missing": unsent}
            counts["received"] = len(files) - unsent if self.checking else 0
            again = sum(bool(f.get("damaged")) for f in files)
            where = self.batches[parts[1]]["asked"]["workspace_id"]
            return 200, {"workspace_id": where, "stopped_at": "2026-12-28T00:00:00Z" if stopped else None, "counts": counts, "send_again": again}
        if parts[0] == "batches" and parts[-1] == "files":
            q = dict(urllib.parse.parse_qsl(query))
            files = [] if stopped else self.batches[parts[1]]["files"]
            at = int(q.get("cursor") or 0)
            found = [
                {"id": f["id"], "n": n, "send_again": bool(f.get("damaged"))}
                for n, f in enumerate(files, 1)
                if n > at and (f["item"] is None if q["state"] == "missing" else f.get("damaged"))
            ][:300]
            return 200, {"items": found, "next": str(found[-1]["n"]) if len(found) == 300 else None}
        if parts[-1] == "upload":
            f = next(f for f in self.batches[parts[1]]["files"] if f["id"] == parts[3])
            if f["item"] is not None and not f.get("damaged"):
                return 200, {"state": "complete", "id": "x", "item_id": "x"}
            if stopped:
                return 409, {"error": {"code": "batch_stopped", "message": "Stopped."}}
            sha = json.loads(body)["sha256"]
            self.on_upload(f)
            u = next((u for u in self.uploads.values() if u["file"] is f and u["sha"] == sha and not u["done"]), None)
            if not u:
                if sum(not u["done"] for u in self.uploads.values()) >= 5:
                    return 409, {"error": {"code": "too_many_uploads", "message": "Too many."}}
                u = {"id": str(uuid.uuid4()), "file": f, "sha": sha, "parts": {}, "done": False}
                self.uploads[u["id"]] = u
            return 200, self.state(u)
        u = self.uploads[parts[1]]
        assert hashlib.sha256(body).hexdigest() == headers["x-part-sha256"]
        u["parts"][int(parts[3])] = body
        if not u["done"] and len(u["parts"]) == -(-u["file"]["size"] // PART):
            data = b"".join(u["parts"][n] for n in sorted(u["parts"]))
            damaged = hashlib.sha256(data).hexdigest() != u["sha"]
            u["done"], u["file"]["item"], u["file"]["damaged"] = True, "x", damaged
            if not damaged:
                self.items.append((u["file"]["reference"], data))
        return 200, self.state(u)

    def state(self, u: dict) -> dict:
        if u["done"]:
            return {"state": "complete", "id": u["id"], "item_id": "x"}
        return {"state": "receiving", "id": u["id"], "received": sorted(u["parts"]), "part_size": PART}


@pytest.fixture
def send(tmp_path):
    made = []

    def start(fake: Fake, *more: str, wait: bool = True, first: str = "", folder: str = "in"):
        made.append(fake)
        env = {"PATH": os.environ["PATH"], "ECHOES_API_KEY": "ech_test", "XDG_STATE_HOME": str(tmp_path / "state")}
        run = [str(TOOL)]
        if first:  # to be done in the same process before the tool begins
            run = ["-c", first + "\nimport runpy, sys\ndel sys.argv[0]\nrunpy.run_path(sys.argv[0], run_name='__main__')", str(TOOL)]
        argv = [sys.executable, *run, str(tmp_path / folder), "--server", fake.url, "--workspace", WORKSPACE]
        p = subprocess.Popen([*argv, "--classification", "internal", *more], env=env, stderr=subprocess.PIPE, text=True)
        return (p.communicate(timeout=200)[1], p.returncode) if wait else p

    (tmp_path / "in").mkdir()
    yield start
    for fake in made:
        fake.server.shutdown()


def fill(folder: Path, count: int) -> dict[str, bytes]:
    made = {}
    for n in range(count):
        path = folder / f"box {n % 7}" / f"{n} é.wav"
        path.parent.mkdir(exist_ok=True)
        data = f"file {n} ".encode() * (1 + n % 300)
        path.write_bytes(data)
        made[str(path.relative_to(folder))] = data
    return made


def test_a_thousand_files_interrupted_twice_arrive_once_each(send, tmp_path):
    files = fill(tmp_path / "in", 1000)
    fake = Fake(trouble=0.004)
    for stop, at in ((signal.SIGKILL, 200), (signal.SIGINT, 600)):
        # From there on nothing is answered until the signal is sent: however fast the tool is, it is stopped in the middle.
        stopped = threading.Event()
        fake.on_upload = lambda f, at=at, stopped=stopped: len(fake.items) < at or stopped.wait(60)
        p = send(fake, wait=False)
        while len(fake.items) < at:
            assert p.poll() is None, p.stderr.read()
            time.sleep(0.01)
        p.send_signal(stop)
        stopped.set()
        p.communicate(timeout=60)
        assert p.returncode == (-9 if stop == signal.SIGKILL else 130)
        assert len(fake.items) < 1000
    said, code = send(fake)
    assert code == 0, said
    assert len(fake.items) == 1000 and dict(fake.items) == files
    assert len(fake.batches) == 1
    # Once more: nothing to do, and afterwards not even a question.
    assert send(fake)[1] == 0 and len(fake.items) == 1000
    fake.seen.clear()
    assert send(fake)[1] == 0 and fake.seen == []


def test_more_than_a_batch_new_files_and_what_echoes_does_not_take(send, tmp_path):
    folder = tmp_path / "in"
    files = fill(folder, 1002)
    for name in ("a.exe", "b.EXE", "empty.wav", ".hidden.wav"):
        (folder / name).write_bytes(b"" if name == "empty.wav" else b"x")
    (folder / "link.wav").symlink_to(folder / "a.exe")
    fake = Fake()
    fake.checking = True
    said, code = send(fake, "--name", "Box", "--language", "ms", "--classification", "highly-confidential")
    assert code == 1 and "1002 files sent now, 3 not sent" in said, said
    assert all(f"Not sent: {n}: " in said for n in ("a.exe", "b.EXE", "empty.wav"))
    assert dict(fake.items) == files
    asked = [b["asked"] for b in fake.batches.values()]
    assert [b["name"] for b in asked] == ["Box (1 of 2)", "Box (2 of 2)"] and asked[0]["language_hints"] == ["ms"]
    assert asked[0]["classification"] == "restricted"
    (folder / "a.exe").unlink()
    (folder / "b.EXE").unlink()
    (folder / "empty.wav").unlink()
    (folder / "new.wav").write_bytes(b"new")
    (folder / "box 0" / "0 é.wav").write_bytes(b"changed")
    next(iter(fake.batches.values()))["files"][5]["damaged"] = True
    assert send(fake, "--classification", "highly-confidential")[1] == 0
    late = [d for _, d in fake.items[1002:]]
    assert len(late) == 3 and {b"changed", b"new"} < set(late)
    state = next((tmp_path / "state" / "echoes-import").glob("*.json"))
    assert state.stat().st_mode & 0o077 == 0


def test_a_batch_that_is_stopped_in_echoes_is_not_done(send, tmp_path):
    files = fill(tmp_path / "in", 3)
    fake = Fake()
    fake.stopped = True
    for _ in range(2):
        said, code = send(fake, "--name", "Box")
        assert code == 1 and "Stopped in Echoes: Box." in said and not fake.items
    fake.stopped = False
    assert send(fake)[1] == 0
    assert dict(fake.items) == files and len(fake.batches) == 1


def test_a_stop_while_it_is_sent_holds_only_that_batch(send, tmp_path):
    files = fill(tmp_path / "in", 12)
    fake = Fake()
    fake.stopped = True
    send(fake, "--name", "First")
    fake.stopped = False
    (tmp_path / "in" / "new.wav").write_bytes(b"new")
    fake.on_upload = lambda f: len(fake.items) < 3 or fake.halted.add(next(iter(fake.batches)))
    said, code = send(fake, "--name", "Second")
    assert code == 1 and said.count("Stopped in Echoes: First.") == 1 and "Second" not in said, said
    assert 3 <= len(fake.items) < 13 and ("new.wav", b"new") in fake.items
    fake.on_upload = lambda f: None
    fake.halted.clear()
    assert send(fake)[1] == 0
    assert dict(fake.items) == files | {"new.wav": b"new"} and len(fake.items) == 13


def test_what_is_announced_goes_before_new_batches(send, tmp_path):
    folder = tmp_path / "in"
    files = fill(folder, 2)
    fake = Fake()
    fake.stopped = True
    send(fake)
    fake.stopped = False
    # There is room for one batch, and the first has it until its files are there.
    fake.most = 1
    (folder / "new.wav").write_bytes(b"new")
    said, code = send(fake)
    assert code == 0 and dict(fake.items) == files | {"new.wav": b"new"}, said
    # Never any room: that is said, and the next run goes on with the same list.
    fake.most = 0
    (folder / "late.wav").write_bytes(b"late")
    for _ in range(2):
        said, code = send(fake)
        assert code == 1 and "takes no more batches" in said and "1 files wait" in said, said
    fake.most = None
    assert send(fake)[1] == 0
    assert len(fake.items) == 4 and len(fake.batches) == 3


def test_what_cannot_be_read_is_named_and_counts(send, tmp_path):
    folder = tmp_path / "in"
    files = fill(folder, 2)
    (folder / "locked").mkdir()
    (folder / "locked" / "inside.wav").write_bytes(b"x")
    (folder / "closed.wav").write_bytes(b"x")
    # Whoever runs the tests may read everything, so the refusal is played.
    refuse = """import errno, os
def refusing(real, name):
    def asked(path=".", *more, **named):
        if os.path.basename(path) == name:
            raise PermissionError(errno.EACCES, "Permission denied", str(path))
        return real(path, *more, **named)
    return asked
os.scandir = refusing(os.scandir, "locked")
"""
    fake = Fake()
    said, code = send(fake, first=refuse)
    assert code == 1 and "Not sent: locked: It cannot be read (Permission denied)." in said and "1 not sent" in said, said
    assert dict(fake.items) == files | {"closed.wav": b"x"}
    said, code = send(fake, first=refuse + 'os.stat = refusing(os.stat, "closed.wav")')
    assert code == 1 and "Not sent: closed.wav: It cannot be read" in said and "2 not sent" in said, said


def test_one_that_was_replaced_goes_only_into_its_own_list(send, tmp_path):
    fill(tmp_path / "in", 2)
    fake = Fake()
    fake.stopped = True
    send(fake)
    fake.stopped = False
    path = next((tmp_path / "in").rglob("1 é.wav"))
    path.write_bytes(b"F" + path.read_bytes()[1:])  # the size is the same
    os.utime(path, ns=(1, 1))
    said, code = send(fake)
    assert code == 1 and "It has changed" in said
    old, new = fake.batches.values()
    assert [f["item"] for f in old["files"]] == ["x", None] and [f["item"] for f in new["files"]] == ["x"]
    assert len(fake.items) == 2 and fake.items[1][1] == path.read_bytes()


def test_one_that_changes_while_it_is_sent_is_left_out(send, tmp_path):
    fill(tmp_path / "in", 1)
    path = next((tmp_path / "in").rglob("0 é.wav"))
    fake = Fake()
    fake.on_upload = lambda f: path.write_bytes(b"F" + path.read_bytes()[1:])
    said, code = send(fake)
    assert code == 1 and "It has changed" in said
    assert not fake.items and not any(r.startswith("PUT") for r in fake.seen)


def test_it_says_why_it_stops(send, tmp_path):
    fill(tmp_path / "in", 1)
    fake = Fake()
    assert send(fake, "--language", "xx") == ("Stopped: No.\n", 2)
    assert send(fake)[1] == 0, "what was refused is not asked again"
    assert "https://" in send(fake, "--server", "http://example.org")[0]
    assert "outside" in send(fake, "--state", str(tmp_path / "in" / "x"))[0]
    said, code = send(fake, "--key-file", "/dev/null")
    assert code == 2 and "service key" in said


@pytest.fixture
def two_cases(send, tmp_path):
    """Folders of two cases that look alike, one state file for both, and the first case announced and interrupted."""
    west, state = str(uuid.uuid4()), tmp_path / "one.json"
    for name in ("in", "west"):
        (tmp_path / name).mkdir(exist_ok=True)
        (tmp_path / name / "scan.txt").write_bytes(name[:2].encode() * 2)
        os.utime(tmp_path / name / "scan.txt", ns=(1, 1))
    fake = Fake()
    fake.stopped = True
    assert send(fake, "--state", str(state))[1] == 1
    fake.stopped = False
    fake.seen.clear()
    return fake, west, state


def from_030(state: Path) -> None:
    """As 0.3.0 wrote it."""
    state.write_text(json.dumps({"batches": json.loads(state.read_text())["batches"]}))


def nothing_was_sent(fake: Fake) -> bool:
    return not any(r.startswith(("POST", "PUT")) for r in fake.seen)


def test_a_state_file_serves_one_folder_server_and_workspace(send, two_cases, tmp_path):
    fake, west, state = two_cases
    same = ("--state", str(state))
    before = state.read_bytes()
    said, code = send(fake, *same, "--workspace", west, "--classification", "confidential", folder="west")
    assert code == 3 and west in said and WORKSPACE in said and str(tmp_path / "west") in said and "--state" in said, said
    assert send(fake, *same, folder="west")[1] == 3
    assert send(fake, *same, "--workspace", west)[1] == 3
    assert fake.seen == [] and state.read_bytes() == before
    other = Fake()
    said, code = send(other, *same)
    assert code == 3 and other.url in said and fake.url in said and other.seen == [], said
    # The right one goes on, and when all is there another case is still refused and not passed over.
    assert send(fake, *same)[1] == 0 and fake.items == [("scan.txt", b"inin")]
    assert send(fake, *same, "--workspace", west)[1] == 3
    assert send(fake, "--workspace", west, folder="west")[1] == 0 and fake.items[1:] == [("scan.txt", b"wewe")]
    assert [b["asked"]["workspace_id"] for b in fake.batches.values()] == [WORKSPACE, west]


def test_a_state_file_of_0_3_0_is_checked_at_the_server(send, two_cases):
    fake, west, state = two_cases
    same = ("--state", str(state))
    from_030(state)
    said, code = send(fake, *same, "--workspace", west, "--classification", "confidential", folder="west")
    assert code == 3 and WORKSPACE in said and nothing_was_sent(fake), said
    # Echoes is asked, and not only the file.
    batch = next(iter(fake.batches.values()))
    batch["asked"]["workspace_id"] = west
    said, code = send(fake, *same)
    assert code == 3 and west in said and nothing_was_sent(fake), said
    batch["asked"]["workspace_id"] = WORKSPACE
    other = Fake()
    said, code = send(other, *same)
    assert code == 3 and "does not find" in said and nothing_was_sent(other), said
    assert "of" not in json.loads(state.read_text())


def test_a_right_state_file_of_0_3_0_goes_on(send, two_cases, tmp_path):
    fake, west, state = two_cases
    from_030(state)
    (tmp_path / "in" / "new.txt").write_bytes(b"new")
    said, code = send(fake, "--state", str(state))
    assert code == 0 and "From now on it belongs to" in said and str(tmp_path / "in") in said, said
    assert fake.items == [("scan.txt", b"inin"), ("new.txt", b"new")] and len(fake.batches) == 2
    said, code = send(fake, "--state", str(state))
    assert code == 0 and "belongs to" not in said and len(fake.items) == 2, said
    assert send(fake, "--state", str(state), folder="west")[1] == 3


def test_another_classification_is_only_for_new_files(send, two_cases, tmp_path):
    fake, _, state = two_cases
    more = ("--state", str(state), "--classification", "highly-confidential")
    said, code = send(fake, *more)
    assert code == 3 and "--classification internal" in said and nothing_was_sent(fake), said
    from_030(state)
    said, code = send(fake, *more)
    assert code == 3 and "From now on" not in said and "of" not in json.loads(state.read_text()), said
    assert send(fake, "--state", str(state))[1] == 0
    (tmp_path / "in" / "new.txt").write_bytes(b"new")
    said, code = send(fake, *more)
    assert code == 0 and "keeps its classification. highly-confidential is only for new files." in said, said
    assert [b["asked"]["classification"] for b in fake.batches.values()] == ["internal", "restricted"]
    assert len(fake.items) == 2
