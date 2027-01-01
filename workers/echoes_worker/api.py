"""Client of the internal API (contract section 7)."""

from __future__ import annotations

import contextlib
import hashlib
import json
import math
import os
import random
import threading
import time
from collections.abc import Callable, Iterator
from email.utils import parsedate_to_datetime
from pathlib import Path

import httpx

from .config import Config
from .errors import JobError, LeaseLost
from .log import log
from .sandbox import run as sandbox
from .sandbox.made import open_made

_CHUNK = 1024 * 1024
_WAIT_TRIES = 6
_LONGEST_WAIT = 120  # seconds; for longer a job ends its attempt, and the API hands it out again when the provider is ready
_MODEL_TRIES = 3
_STEP = 5.0  # seconds after which a waiting thread looks whether there is still something to wait for


def _error(response: httpx.Response) -> tuple[str, str]:
    try:
        err = response.json()["error"]
        return str(err["code"]), str(err["message"])
    except (ValueError, KeyError, TypeError):
        return f"http_{response.status_code}", "The server could not complete this step."


def _retry_after(response: httpx.Response) -> float | None:
    raw = response.headers.get("retry-after", "").strip()
    if not raw:
        return None
    with contextlib.suppress(ValueError):
        seconds = float(raw)
        return max(0.0, seconds) if math.isfinite(seconds) else None
    with contextlib.suppress(ValueError, TypeError):
        return max(0.0, parsedate_to_datetime(raw).timestamp() - time.time())
    return None


class Api:
    def __init__(self, cfg: Config):
        self.cfg = cfg
        self.http = httpx.Client(
            base_url=cfg.internal_url,
            timeout=httpx.Timeout(30, read=330, write=330),
            trust_env=False,
            follow_redirects=False,
            limits=httpx.Limits(max_connections=16, max_keepalive_connections=4),
        )

    def close(self) -> None:
        self.http.close()

    def claim(self, stopping: bool = False, worker_id: str = "") -> dict | None:
        """The next job. A worker that stops asks for none and says goodbye, so that nobody misses it. Another may say it."""
        response = self.http.post(
            "/internal/jobs/claim",
            headers={"Authorization": f"Bearer {self.cfg.worker_secret}"},
            json={
                "worker_id": worker_id or self.cfg.worker_id,
                "kinds": [] if stopping else list(self.cfg.kinds),
                "capabilities": {"landlock": sandbox.confined},
                **({"stopping": True} if stopping else {}),
            },
            timeout=5 if stopping else 30,
        )
        if response.status_code == 204:
            return None
        response.raise_for_status()
        return response.json()


class JobApi:
    """Calls made with the token of one job. `sleep` must raise when the job is cancelled."""

    def __init__(self, api: Api, token: str, sleep: Callable[[float], None], folder: Path):
        self._http = api.http
        self._cfg = api.cfg
        self._auth = {"Authorization": f"Bearer {token}"}
        self._sleep = sleep
        self._folder = folder
        # For all threads of the job: when the provider takes requests again, and why this attempt cannot wait for it.
        self._not_before = 0.0
        self._given_up: tuple[str, str] | None = None

    def _pause(self, seconds: float, asks_model: bool) -> None:
        """Wait, but not to the end when another thread learns meanwhile that the wait is too long for this attempt."""
        end = time.monotonic() + seconds
        while True:
            if asks_model:
                self._go_on()
            step = min(seconds, _STEP)
            self._sleep(step)
            seconds -= step
            if seconds <= 0 or time.monotonic() >= end:
                return

    def _go_on(self) -> None:
        if self._given_up:
            raise JobError(*self._given_up, retryable=True)

    def _refused(self, code: str, message: str, asked: float | None) -> None:
        """A model cannot be asked for so long. Every thread has to know it before this one does anything else."""
        if asked:
            self._not_before = max(self._not_before, time.monotonic() + asked)
        if (asked or 0) > _LONGEST_WAIT:
            self._given_up = self._given_up or (code, message)
            self._go_on()

    def _backoff(self, attempt: int, asked: float | None, asks_model: bool = False) -> None:
        """Wait at least as long as we were asked to. Coming earlier only uses up the tries."""
        wait = max(min(60.0, self._cfg.retry_base_s * 2**attempt), asked or 0.0)
        self._pause(wait + random.uniform(0, min(wait * 0.2, 5.0)), asks_model)  # noqa: S311

    def _call(
        self, method: str, path: str, make: Callable[[], dict], *, final_ok: bool = False, model_tries: int = _MODEL_TRIES
    ) -> httpx.Response:
        """One call with the retry rules of section 7.1. `make` builds fresh arguments for each try."""
        waits = models = 0
        resent = False
        asks_model = path.endswith(("/transcribe", "/generate"))
        while True:
            seen = 0.0
            while asks_model and self._not_before != seen and (rest := self._not_before - time.monotonic()) > 0:
                seen = self._not_before  # which can be put off further meanwhile
                self._pause(rest, asks_model)
            if asks_model:
                self._go_on()
            args = make()
            args["headers"] = {**self._auth, **args.get("headers", {})}
            try:
                response = self._http.request(method, path, **args)
            except httpx.TransportError as exc:
                if waits >= _WAIT_TRIES:
                    raise JobError("api_unreachable", "The server could not be reached.", retryable=True) from exc
                log("warn", "api.unreachable", path=path.split("?")[0], error_type=type(exc).__name__)
                resent = True
                self._backoff(waits, None, asks_model)
                waits += 1
                continue
            status = response.status_code
            if status < 300:
                return response
            if status in (401, 410):
                if final_ok and resent:
                    return response  # The first try arrived; its answer was lost.
                raise LeaseLost
            code, message = _error(response)
            asked = _retry_after(response) if status in (429, 503) or status >= 500 else None
            if asks_model:
                self._refused(code, message, asked)
            log("warn", "api.refused", path=path.split("?")[0], status=status, code=code)
            if status in (429, 503):
                if waits >= _WAIT_TRIES or (asked or 0) > _LONGEST_WAIT:
                    raise JobError(code, message, retryable=True)
                self._backoff(waits, asked, asks_model)
                waits += 1
            elif status >= 500:
                models += 1
                if models >= model_tries or (asked or 0) > _LONGEST_WAIT:
                    raise JobError(code, message, retryable=True)
                self._backoff(models - 1, asked, asks_model)
            else:
                raise JobError(code, message, retryable=False)

    def _interruptible(self, call: Callable[[], dict]) -> dict:
        """Model calls can take minutes. Wait for one in a side thread so that a cancelled job stops at once."""
        box: list[tuple[bool, object]] = []
        finished = threading.Event()

        def work() -> None:
            try:
                box.append((True, call()))
            except BaseException as exc:
                box.append((False, exc))
            finished.set()

        threading.Thread(target=work, daemon=True, name="model-call").start()
        while not finished.wait(0.25):
            self._sleep(0)
            self._go_on()  # the attempt is over, so nobody would take the answer
        ok, value = box[0]
        if ok:
            return value  # type: ignore[return-value]
        raise value  # type: ignore[misc]

    def heartbeat(self, progress: float, stage: str) -> bool:
        """One try only: the caller beats again soon. True when the job was cancelled."""
        response = self._http.post(
            "/internal/job/heartbeat",
            headers=self._auth,
            json={"progress": round(progress, 4), "stage": stage},
            timeout=15,
        )
        if response.status_code in (401, 410):
            raise LeaseLost
        response.raise_for_status()
        return bool(response.json().get("cancelled"))

    def download(self, blob_id: str, target: Path, sha256: str | None = None) -> Path:
        """Fetch a file with the same retry rules as every other call: a busy server is waited for, a broken one tried again."""
        waits = broken = 0
        while True:
            digest = hashlib.sha256()
            size = 0
            asked: float | None = None
            busy = True
            try:
                with (
                    self._http.stream("GET", f"/internal/job/blobs/{blob_id}", headers=self._auth) as response,
                    open(target, "wb") as fh,
                ):
                    status = response.status_code
                    if status in (401, 410):
                        raise LeaseLost
                    if status >= 400:
                        response.read()
                        failure = JobError(*_error(response), retryable=status in (429, 503) or status >= 500)
                        if not failure.retryable:
                            raise failure
                        log("warn", "api.refused", path="/internal/job/blobs", status=status, code=failure.code)
                        busy, asked = status in (429, 503), _retry_after(response)
                    else:
                        for part in response.iter_bytes(_CHUNK):
                            size += len(part)
                            if size > self._cfg.max_blob_bytes:
                                raise JobError("file_too_large", "The file is larger than this server allows.")
                            digest.update(part)
                            fh.write(part)
                            self._sleep(0)
                        failure = None
            except httpx.HTTPError as exc:
                log("warn", "api.unreachable", path="/internal/job/blobs", error_type=type(exc).__name__)
                failure = JobError("api_unreachable", "The file could not be fetched.", retryable=True)
            if failure is None:
                if sha256 and digest.hexdigest() != sha256.lower():
                    raise JobError("source_hash_mismatch", "The stored file does not match its recorded SHA-256 value.")
                return target
            waits, broken = waits + busy, broken + (not busy)
            if waits > _WAIT_TRIES or broken >= _MODEL_TRIES or (asked or 0) > _LONGEST_WAIT:
                raise failure
            self._backoff((waits if busy else broken) - 1, asked)

    def upload(self, path: Path, *, kind: str, name: str, mime: str) -> dict:
        """Send a file from the job folder. It is opened once, so what is measured is also what is sent."""
        with open_made(path, self._folder) as fh:
            size = os.fstat(fh.fileno()).st_size
            local = hashlib.file_digest(fh, "sha256").hexdigest()

            def body() -> Iterator[bytes]:
                fh.seek(0)
                while part := fh.read(_CHUNK):
                    yield part

            def make() -> dict:
                return {
                    "params": {"kind": kind, "name": name, "mime": mime},
                    "headers": {"Content-Length": str(size), "Content-Type": "application/octet-stream"},
                    "content": body(),
                }

            out = self._call("POST", "/internal/job/blobs", make).json()
        if out.get("sha256") and out["sha256"].lower() != local:
            raise JobError("upload_corrupted", "A result file was damaged on its way to storage.", retryable=True)
        return {"id": out["id"], "sha256": local, "size": size}

    def transcribe(self, sound: bytes, meta: dict) -> dict:
        def make() -> dict:
            files = {
                "meta": (None, json.dumps(meta), "application/json"),
                "audio": ("chunk.flac", sound, "audio/flac"),
            }
            return {"files": files}

        return self._interruptible(lambda: self._call("POST", "/internal/job/transcribe", make).json())

    def generate(self, purpose: str, payload: dict, model_tries: int = _MODEL_TRIES) -> dict:
        body = {"purpose": purpose, "input": payload}
        path = "/internal/job/generate"
        return self._interruptible(lambda: self._call("POST", path, lambda: {"json": body}, model_tries=model_tries).json())

    def result(self, result: dict) -> None:
        self._call("POST", "/internal/job/result", lambda: {"json": result}, final_ok=True)

    def fail(self, code: str, message: str, retryable: bool) -> None:
        self._call(
            "POST",
            "/internal/job/fail",
            lambda: {"json": {"code": code, "message": message, "retryable": retryable}},
            final_ok=True,
        )
