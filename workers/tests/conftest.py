from __future__ import annotations

import io
import os
import sys
import wave
from pathlib import Path

import numpy as np
import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "google-stub"))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from fake_api import SECRET, FakeApi
from google_stub.hearing import word_for

from echoes_worker.config import Config
from echoes_worker.runner import Worker

RATE = 16_000


@pytest.fixture
def api():
    fake = FakeApi()
    yield fake
    fake.close()
    assert not fake.violations, fake.violations


@pytest.fixture
def worker(api, tmp_path):
    cfg = Config(
        internal_url=api.url,
        worker_secret=SECRET,
        work_dir=tmp_path / "work",
        worker_id="test",
        heartbeat_s=0.2,
        retry_base_s=0.01,
        shutdown_grace_s=0.1,
    )
    made = Worker(cfg)
    yield made
    made.api.close()
    assert not list((tmp_path / "work" / "jobs").iterdir()), "a job left files behind"


@pytest.fixture
def run(api, worker):
    """Run one job and return its result; `run.fails` returns the failure instead."""

    class Run:
        def __call__(self, kind: str, context: dict) -> dict:
            key = api.job(kind, context)
            assert worker.once()
            assert key not in api.fails, api.fails.get(key)
            return api.results[key]

        def fails(self, kind: str, context: dict) -> dict:
            key = api.job(kind, context)
            assert worker.once()
            assert key not in api.results
            return api.fails[key]

    return Run()


class Voice:
    """Generated "speech": one tone per word. The fake recogniser turns each pitch into the same word every time."""

    def __init__(self, seed: int = 1, glide: bool = False):
        self.glide = glide  # the pitch moves within a word, as in real speech; the fake recogniser is then less sure of it
        self.random = np.random.default_rng(seed)
        self.pieces: list[np.ndarray] = []
        self.length = 0
        self.words: list[tuple[str, float, int]] = []

    @property
    def seconds(self) -> float:
        return self.length / RATE

    def _add(self, samples: np.ndarray) -> None:
        self.pieces.append(samples)
        self.length += len(samples)

    def pause(self, seconds: float) -> Voice:
        self._add((self.random.standard_normal(int(seconds * RATE)) * 3).astype(np.int16))
        return self

    def say(self, pitch: int, seconds: float = 0.3, gain: float = 0.3) -> Voice:
        time = np.arange(int(seconds * RATE)) / RATE
        self.words.append((word_for(pitch), self.seconds, 0 if pitch < 600 else 1))
        tone = pitch * 2 ** (10 * (time - seconds / 2) / 12) if self.glide else np.full(len(time), pitch)
        self._add((np.sin(2 * np.pi * np.cumsum(tone) / RATE) * 32767 * gain).astype(np.int16))
        return self.pause(0.1)

    def sentence(self, speaker: int, words: int = 8, gain: float = 0.3) -> Voice:
        low, high = (4, 23) if speaker == 0 else (25, 46)
        for n in self.random.integers(low, high, words):
            self.say(int(n) * 25, gain=gain)
        return self

    def samples(self) -> np.ndarray:
        return np.concatenate(self.pieces)

    def wav(self) -> bytes:
        return wav(self.samples())


def wav(samples: np.ndarray, rate: int = RATE) -> bytes:
    out = io.BytesIO()
    with wave.open(out, "wb") as fh:
        fh.setnchannels(1 if samples.ndim == 1 else samples.shape[1])
        fh.setsampwidth(2)
        fh.setframerate(rate)
        fh.writeframes(samples.astype("<i2").tobytes())
    return out.getvalue()


@pytest.fixture
def show(tmp_path):
    """Folder for files worth looking at. Set ECHOES_TEST_OUTPUT to keep them."""
    folder = Path(os.environ.get("ECHOES_TEST_OUTPUT") or tmp_path / "out")
    folder.mkdir(parents=True, exist_ok=True)
    return folder
