"""One claimed job: its folder, its progress and its cancellation."""

from __future__ import annotations

import threading
import time
from collections.abc import Callable
from pathlib import Path

from .api import Api, JobApi
from .config import Config
from .errors import Cancelled, LeaseLost, ShuttingDown
from .log import log


class Job:
    def __init__(self, cfg: Config, api: Api, claim: dict, folder: Path):
        self.cfg = cfg
        self.id: str = claim["job"]["id"]
        self.kind: str = claim["job"]["kind"]
        self.attempt: int = claim["job"].get("attempt", 1)
        self.context: dict = claim.get("context") or {}
        self.folder = folder
        self.api = JobApi(api, claim["token"], self.sleep, folder)
        self.stage = "queued"
        self.progress = 0.0
        self._stop = threading.Event()
        self._why: type[Exception] | None = None
        self._beat_now = threading.Event()
        self._done = threading.Event()
        self._thread: threading.Thread | None = None

    # Stopping -------------------------------------------------------------------------------------------------------

    def stop(self, why: type[Exception]) -> None:
        if self._why is None:
            self._why = why
        self._stop.set()

    def check(self) -> None:
        if self._stop.is_set():
            raise (self._why or Cancelled)()

    def sleep(self, seconds: float) -> None:
        if seconds > 0:
            self._stop.wait(seconds)
        self.check()

    # Progress -------------------------------------------------------------------------------------------------------

    def at(self, stage: str, progress: float) -> None:
        self.check()
        changed = stage != self.stage
        self.stage = stage
        self.progress = max(0.0, min(1.0, progress))
        if changed:
            self._beat_now.set()

    def within(self, stage: str, start: float, end: float) -> Callable[[float], None]:
        return lambda part: self.at(stage, start + (end - start) * part)

    # Heartbeat ------------------------------------------------------------------------------------------------------

    def start_heartbeat(self, alive: Callable[[], None]) -> None:
        self._thread = threading.Thread(target=self._beat, args=(alive,), name="heartbeat", daemon=True)
        self._thread.start()

    def end_heartbeat(self) -> None:
        self._done.set()
        self._beat_now.set()
        if self._thread:
            self._thread.join(timeout=20)

    def _beat(self, alive: Callable[[], None]) -> None:
        last_ok = time.monotonic()
        while not self._done.is_set():
            self._beat_now.clear()
            try:
                alive()
            except Exception as exc:  # a full disk must not cost a running job its lease
                log("warn", "alive.failed", job_id=self.id, error_type=type(exc).__name__)
            try:
                if self.api.heartbeat(self.progress, self.stage):
                    self.stop(Cancelled)
                last_ok = time.monotonic()
            except LeaseLost:
                if not self._done.is_set():
                    self.stop(LeaseLost)
                return
            except Exception as exc:
                log("warn", "heartbeat.failed", job_id=self.id, error_type=type(exc).__name__)
                if time.monotonic() - last_ok > self.cfg.lease_s:
                    self.stop(LeaseLost)
                    return
            if self._done.is_set():
                return
            self._beat_now.wait(self.cfg.heartbeat_s)
            self._done.wait(min(0.5, self.cfg.heartbeat_s))  # stage changes in a row become one beat


__all__ = ["Job", "ShuttingDown"]
