"""Where to cut a long recording."""

from __future__ import annotations

from dataclasses import dataclass

import numpy as np

from .audio import FRAME_MS, SILENT_DB

TARGET_MS = 8 * 60_000
MAX_MS = 12 * 60_000
OVERLAP_MS = 15_000
_EARLIEST_MS = 5 * 60_000
_QUIET_MS = 450


@dataclass(frozen=True)
class Chunk:
    """The sound from start to end is sent. `cut` is where the previous chunk's own part ends (0 for the first)."""

    index: int
    start_ms: int
    end_ms: int
    cut_ms: int


def _quiet_runs(db: np.ndarray, level: float) -> list[tuple[int, int]]:
    quiet = np.concatenate([[False], db < level, [False]])
    edges = np.flatnonzero(quiet[1:] != quiet[:-1])
    return [(int(a), int(b)) for a, b in zip(edges[::2], edges[1::2], strict=True)]


def best_cut(db: np.ndarray, earliest: int, wanted: int, latest: int) -> int:
    """Frame at which to cut: the middle of a pause near the wanted place, else the quietest moment."""
    window = db[earliest:latest]
    level = max(float(np.percentile(window, 10)) + 6.0, -50.0)
    least = _QUIET_MS // FRAME_MS
    loud = float(np.percentile(window, 90))
    runs = [(a, b) for a, b in _quiet_runs(window, min(level, loud - 6.0)) if b - a >= least]
    if runs:
        middle = [(a + b) // 2 + earliest for a, b in runs]
        return min(middle, key=lambda f: abs(f - wanted))
    smooth = np.convolve(window, np.ones(least) / least, mode="same")
    return int(np.argmin(smooth)) + earliest


def plan(db: np.ndarray, duration_ms: int) -> list[Chunk]:
    chunks: list[Chunk] = []
    cut = 0
    while True:
        start = max(0, cut - OVERLAP_MS)
        if duration_ms - start <= TARGET_MS + 2 * 60_000:  # no tiny last chunk
            chunks.append(Chunk(len(chunks), start, duration_ms, cut))
            return chunks
        latest = min(start + MAX_MS, duration_ms)
        next_cut = best_cut(db, (start + _EARLIEST_MS) // FRAME_MS, (start + TARGET_MS) // FRAME_MS, latest // FRAME_MS)
        end = next_cut * FRAME_MS
        chunks.append(Chunk(len(chunks), start, end, cut))
        cut = end


def is_silent(db: np.ndarray, chunk: Chunk, level: float = SILENT_DB) -> bool:
    part = db[chunk.start_ms // FRAME_MS : max(chunk.start_ms // FRAME_MS + 1, chunk.end_ms // FRAME_MS)]
    return len(part) == 0 or float(part.max()) < level
