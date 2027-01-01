"""Settings, all from the environment."""

from __future__ import annotations

import os
import socket
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

ALL_KINDS = (
    "ingest_media",
    "ingest_document",
    "ingest_web",
    "describe_pictures",
    "translate",
    "summary",
    "extraction",
    "statement_draft",
    "translate_file",
    "export",
    "report",
)


def _secret(name: str) -> str:
    path = os.environ.get(name + "_FILE")
    if path:
        return Path(path).read_text(encoding="utf-8").rstrip("\r\n")
    return os.environ.get(name, "")


def _int(name: str, default: int) -> int:
    raw = os.environ.get(name, "").strip()
    return int(raw) if raw else default


@dataclass(frozen=True)
class Config:
    internal_url: str
    worker_secret: str = field(repr=False)
    work_dir: Path
    worker_id: str
    kinds: tuple[str, ...] = ALL_KINDS
    transcribe_parallel: int = 2
    shutdown_grace_s: float = 25.0
    heartbeat_s: float = 10.0
    lease_s: float = 120.0
    poll_min_s: float = 1.0
    poll_max_s: float = 5.0
    retry_base_s: float = 1.0
    max_blob_bytes: int = 2048 * 1024 * 1024
    log_level: str = "info"

    @staticmethod
    def from_env() -> Config:
        secret = _secret("ECHOES_WORKER_SECRET")
        if not secret:
            raise SystemExit("ECHOES_WORKER_SECRET or ECHOES_WORKER_SECRET_FILE is required")
        kinds = tuple(k.strip() for k in os.environ.get("ECHOES_WORKER_KINDS", "").split(",") if k.strip()) or ALL_KINDS
        unknown = sorted(set(kinds) - set(ALL_KINDS))
        if unknown:
            raise SystemExit(f"ECHOES_WORKER_KINDS has unknown kinds: {', '.join(unknown)}")
        work = os.environ.get("ECHOES_WORK_DIR") or str(Path(tempfile.gettempdir()) / "echoes-worker")
        return Config(
            internal_url=os.environ.get("ECHOES_INTERNAL_URL", "http://127.0.0.1:8401").rstrip("/"),
            worker_secret=secret,
            work_dir=Path(work),
            # The same after a restart, so that a worker that comes back is not missed. A second one here needs a name.
            worker_id=os.environ.get("ECHOES_WORKER_ID") or socket.gethostname(),
            kinds=kinds,
            transcribe_parallel=max(1, min(8, _int("ECHOES_TRANSCRIBE_PARALLEL", 2))),
            shutdown_grace_s=float(_int("ECHOES_SHUTDOWN_GRACE_S", 25)),
            max_blob_bytes=_int("ECHOES_MAX_UPLOAD_MB", 2048) * 1024 * 1024,
            log_level=os.environ.get("ECHOES_LOG_LEVEL", "info").lower(),
        )
