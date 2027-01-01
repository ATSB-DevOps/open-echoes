"""Structured JSON logs. Ids, counts, codes and sizes only: never content, titles or file names."""

from __future__ import annotations

import json
import sys
import threading
import traceback
from datetime import UTC, datetime

_LEVELS = {"debug": 10, "info": 20, "warn": 30, "error": 40}
_lock = threading.Lock()
_state: dict[str, object] = {"level": 20, "base": {}, "stream": None}


def configure(level: str, **base: object) -> None:
    _state["level"] = _LEVELS.get(level, 20)
    _state["base"] = base


def log(level: str, event: str, **fields: object) -> None:
    if _LEVELS[level] < _state["level"]:  # type: ignore[operator]
        return
    line = {
        "ts": datetime.now(UTC).isoformat(timespec="milliseconds"),
        "level": level,
        "component": "worker",
        "event": event,
        **_state["base"],  # type: ignore[dict-item]
        **{k: v for k, v in fields.items() if v is not None},
    }
    with _lock:
        stream = _state["stream"] or sys.stderr
        stream.write(json.dumps(line, ensure_ascii=True, default=str) + "\n")  # type: ignore[union-attr]
        stream.flush()  # type: ignore[union-attr]


def where(exc: BaseException) -> dict[str, object]:
    """Exception type and code positions. The exception message is left out because it can quote content."""
    frames = traceback.extract_tb(exc.__traceback__)[-6:]
    return {
        "error_type": type(exc).__name__,
        "at": [f"{f.filename.rsplit('/', 1)[-1]}:{f.lineno}:{f.name}" for f in frames],
    }
