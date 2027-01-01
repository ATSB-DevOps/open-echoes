"""The job loop: claim, run, report, clean up."""

from __future__ import annotations

import contextlib
import fcntl
import os
import re
import shutil
import signal
import tempfile
import threading
import time
from pathlib import Path

from . import __version__, selfcheck
from .api import Api, JobApi
from .config import Config
from .errors import Cancelled, JobError, LeaseLost, ShuttingDown
from .job import Job
from .log import configure, log, where
from .sandbox.limits import hide_process

_SWEEP_S = 300.0
_WORKER_ID = re.compile(r"[A-Za-z0-9._-]{1,100}")


class Workspace:
    """Job folders under the work folder, which several workers may share. A lock marks a folder as in use, so a crash leaves
    nothing behind for long."""

    def __init__(self, root: Path):
        self.root = root / "jobs"
        self.root.mkdir(parents=True, exist_ok=True, mode=0o700)
        self._locks: dict[Path, int] = {}

    def sweep(self) -> int:
        """Remove what workers left that are gone, this one before its restart or others."""
        removed = 0
        for lock in self.root.glob("*.lock"):
            try:
                fd = os.open(lock, os.O_RDWR)
            except FileNotFoundError:
                continue  # its worker has just removed it
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                os.close(fd)
                continue
            shutil.rmtree(lock.with_suffix(""), ignore_errors=True)
            lock.unlink(missing_ok=True)
            os.close(fd)
            removed += 1
        for sign in self.root.parent.glob("alive*"):
            with contextlib.suppress(FileNotFoundError):
                if time.time() - sign.lstat().st_mtime > 86_400:
                    sign.unlink()
        return removed

    def create(self) -> Path:
        while True:
            name = next(tempfile._get_candidate_names())  # type: ignore[attr-defined]
            folder = self.root / name
            lock = folder.with_suffix(".lock")
            fd = os.open(lock, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600)
            fcntl.flock(fd, fcntl.LOCK_EX)
            with contextlib.suppress(FileNotFoundError):
                if os.path.samestat(os.fstat(fd), lock.stat()):
                    break
            os.close(fd)  # another worker swept it away before it was locked
        self._locks[folder] = fd
        folder.mkdir(mode=0o700)
        return folder

    def remove(self, folder: Path) -> None:
        shutil.rmtree(folder, ignore_errors=True)
        folder.with_suffix(".lock").unlink(missing_ok=True)
        fd = self._locks.pop(folder, None)
        if fd is not None:
            os.close(fd)


class Worker:
    def __init__(self, cfg: Config):
        self.cfg = cfg
        self.api = Api(cfg)
        cfg.work_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.space = Workspace(cfg.work_dir)
        self.stopping = threading.Event()
        self.current: Job | None = None
        self.overdue = False  # the time to finish after a stop is over

    def alive(self) -> None:
        """Show the health check that the loop still turns."""
        self._sign("alive", self.cfg.worker_id)

    def _sign(self, what: str, worker_id: str) -> None:
        """Never through a link that a parser may have put there."""
        flags = os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK
        try:
            fd = os.open(self.cfg.work_dir / f"{what}-{worker_id}", flags, 0o600)
            with os.fdopen(fd, "w", encoding="ascii") as fh:
                fh.write(str(int(time.time())))
        except OSError as exc:
            log("warn", f"{what}.failed", error_type=type(exc).__name__)

    def pass_on_goodbyes(self) -> None:
        """An update stops the API before the workers. What they could not say then, the next one says for them."""
        for note in self.cfg.work_dir.glob("gone-*"):
            worker_id = note.name.removeprefix("gone-")
            try:
                note.unlink()
            except OSError:
                continue
            if not _WORKER_ID.fullmatch(worker_id):
                continue
            try:
                self.api.claim(stopping=True, worker_id=worker_id)
            except Exception:
                self._sign("gone", worker_id)
                raise
            log("info", "goodbye.passed_on", of=worker_id)

    def stop(self) -> None:
        """Take no new job; give the current one a little time, then hand it back."""
        if self.stopping.is_set():
            return
        self.stopping.set()
        log("info", "worker.stopping", busy=self.current is not None)

        def later() -> None:
            self.overdue = True
            job = self.current
            if job:
                job.stop(ShuttingDown)

        timer = threading.Timer(self.cfg.shutdown_grace_s, later)
        timer.daemon = True
        timer.start()

    def run(self) -> None:
        hide_process()
        removed = self.space.sweep()
        self.alive()
        folder = self.space.create()
        try:
            selfcheck.check(folder)
        finally:
            self.space.remove(folder)
        log(
            "info",
            "worker.started",
            version=__version__,
            kinds=list(self.cfg.kinds),
            stale_folders_removed=removed,
        )
        threading.Thread(target=self._sweep, daemon=True, name="sweep").start()
        wait = self.cfg.poll_min_s
        while not self.stopping.is_set():
            self.alive()
            try:
                self.pass_on_goodbyes()
                busy = self.once()
            except Exception as exc:
                log("warn", "claim.failed", error_type=type(exc).__name__)
                busy = False
                wait = self.cfg.poll_max_s
            if busy:
                wait = self.cfg.poll_min_s
                continue
            self.stopping.wait(wait)
            wait = min(self.cfg.poll_max_s, wait * 1.5)
        try:
            self.api.claim(stopping=True)
        except Exception as exc:
            log("warn", "goodbye.failed", error_type=type(exc).__name__)
            self._sign("gone", self.cfg.worker_id)
        self.api.close()
        log("info", "worker.stopped")

    def _sweep(self) -> None:
        """Beside the jobs, because one may take hours and what a killed worker left must not lie about for that long."""
        while not self.stopping.wait(_SWEEP_S):
            try:
                if removed := self.space.sweep():
                    log("info", "folders.removed", stale_folders_removed=removed)
            except OSError as exc:
                log("warn", "sweep.failed", error_type=type(exc).__name__)

    def once(self) -> bool:
        """Claim and run at most one job. True when there was one."""
        claim = self.api.claim()
        if claim is None:
            return False
        folder: Path | None = None
        try:
            try:
                folder = self.space.create()
                job = Job(self.cfg, self.api, claim, folder)
            except Exception as exc:
                self._refuse(claim, exc)
                return False  # and wait a little: the next claim may fail in the same way
            self.current = job
            if self.overdue:  # the claim was under way when the worker was stopped, and took longer than the grace
                job.stop(ShuttingDown)
            self._run(job)
        finally:
            self.current = None
            if folder:
                self.space.remove(folder)
        return True

    def _refuse(self, claim: dict, exc: Exception) -> None:
        """The job is ours but cannot even start. Without a word it would sit there until its lease ends, again and again."""
        log("error", "job.unusable", **where(exc))
        if isinstance(exc, OSError):
            failure = JobError("worker_storage", "The worker has no room to work in.", retryable=True)
        else:
            failure = JobError("bad_request", "The server sent a job that the worker does not understand.")
        api = JobApi(self.api, str(claim.get("token") or ""), time.sleep, self.space.root)
        try:
            api.fail(failure.code, failure.message, failure.retryable)
        except (LeaseLost, JobError) as again:
            log("warn", "job.report_failed", error_type=type(again).__name__)

    def _run(self, job: Job) -> None:
        from .handlers import HANDLERS

        started = time.monotonic()
        log("info", "job.started", job_id=job.id, kind=job.kind, attempt=job.attempt)
        job.start_heartbeat(self.alive)
        outcome: str
        failure: JobError | None = None
        try:
            handler = HANDLERS.get(job.kind)
            if handler is None:
                raise JobError("unknown_job_kind", "This worker does not know how to do this kind of job.")
            result = handler(job)
            job.check()
            job.api.result(result)
            outcome = "done"
        except LeaseLost:
            outcome = "lease_lost"
        except Cancelled:
            outcome = "cancelled"
            failure = JobError("cancelled", "The job was cancelled.")
        except ShuttingDown:
            outcome = "handed_back"
            failure = JobError("worker_stopped", "The worker was stopped while it was doing this job.", retryable=True)
        except JobError as exc:
            outcome = "failed"
            failure = exc
        except Exception as exc:
            log("error", "job.crashed", job_id=job.id, kind=job.kind, **where(exc))
            outcome = "failed"
            failure = JobError("internal_error", "Something went wrong while processing this job.", retryable=True)
        finally:
            job.end_heartbeat()
        if failure:
            self._report(job, failure)
        log(
            "info" if outcome == "done" else "warn",
            "job.ended",
            job_id=job.id,
            kind=job.kind,
            outcome=outcome,
            code=failure.code if failure else None,
            retryable=failure.retryable if failure else None,
            duration_ms=int((time.monotonic() - started) * 1000),
        )

    def _report(self, job: Job, failure: JobError) -> None:
        # The job may already be stopped, so waiting between tries must not raise.
        job.api._sleep = time.sleep
        try:
            job.api.fail(failure.code, failure.message, failure.retryable)
        except (LeaseLost, JobError) as exc:
            log("warn", "job.report_failed", job_id=job.id, error_type=type(exc).__name__)


def main() -> None:
    os.umask(0o077)
    cfg = Config.from_env()
    configure(cfg.log_level, worker_id=cfg.worker_id)
    worker = Worker(cfg)
    listen_for_signals(worker)
    worker.run()


def listen_for_signals(worker: Worker) -> None:
    """Python runs a signal handler in the middle of whatever the main thread does, perhaps while that holds the lock of the
    log. The handler therefore only writes to a pipe, and a thread does the rest."""
    ears, mouth = os.pipe2(os.O_CLOEXEC)
    os.set_blocking(mouth, False)

    def handler(*_: object) -> None:
        with contextlib.suppress(BlockingIOError):
            os.write(mouth, b"x")

    def wait() -> None:
        while os.read(ears, 1):
            worker.stop()

    threading.Thread(target=wait, daemon=True, name="signals").start()
    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, handler)
