"""Turns sound into words, always the same way for the same sound.

Each burst of sound between short pauses becomes one word, chosen by its pitch. A tone of the same pitch gives the same
word in every chunk it appears in, so cutting, overlap and speaker joining can be tested with generated sound.
Pitch below 600 Hz is one speaker, 600 to 1200 Hz a second, above that a third, and from 2400 Hz a fourth, whom only the
general model hears. As with the real service, speaker labels start again at spk:0 in every request, in order of appearance.
"""

from __future__ import annotations

import subprocess
from dataclasses import dataclass

import numpy as np

RATE = 16_000
_FRAME = 160  # 10 ms
VOCABULARY = (
    "saya", "bekerja", "sebagai", "akauntan", "the", "company", "was", "registered", "pada", "bulan", "Mac", "money",
    "dipindahkan", "ke", "akaun", "bank", "director", "signed", "surat", "itu", "tanpa", "approval", "daripada",
    "lembaga", "pengarah", "I", "saw", "invoice", "kedua", "yes", "tuan", "no", "betul", "selepas", "mesyuarat",
    "payment", "meeting", "semalam", "document", "asal",
)  # fmt: skip


@dataclass
class Heard:
    text: str
    start: float
    end: float
    voice: int


def decode(data: bytes) -> np.ndarray:
    """Samples of any audio file, or an empty array when it cannot be read."""
    command = [
        "ffmpeg",
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-protocol_whitelist",
        "pipe",
        "-i",
        "pipe:0",
    ]
    command += ["-ac", "1", "-ar", str(RATE), "-f", "s16le", "pipe:1"]
    done = subprocess.run(command, input=data, capture_output=True, timeout=120, check=False)
    return np.frombuffer(done.stdout[: len(done.stdout) // 2 * 2], dtype="<i2")


def word_for(pitch: float) -> str:
    return VOCABULARY[round(pitch / 25) % len(VOCABULARY)]


def listen(samples: np.ndarray) -> list[Heard]:
    frames = len(samples) // _FRAME
    if not frames:
        return []
    block = samples[: frames * _FRAME].astype(np.float32).reshape(frames, _FRAME)
    loud = np.sqrt((block**2).mean(axis=1))
    level = max(60.0, float(np.percentile(loud, 95)) * 0.12)
    active = np.concatenate([[False], loud > level, [False]])
    edges = np.flatnonzero(active[1:] != active[:-1])
    spans: list[list[int]] = []
    for start, end in zip(edges[::2], edges[1::2], strict=True):
        if spans and start - spans[-1][1] < 6:  # a gap under 60 ms is inside a word
            spans[-1][1] = int(end)
        else:
            spans.append([int(start), int(end)])
    out = []
    for start, end in spans:
        if end - start < 5:
            continue
        for at in range(start, end, 80):  # unbroken sound still gives a word every 0.8 s
            stop = min(end, at + 80)
            if stop - at < 5:
                continue
            piece = samples[at * _FRAME : stop * _FRAME].astype(np.float32)
            power = np.abs(np.fft.rfft(piece * np.hanning(len(piece)), 1 << 15))
            power[:100] = 0  # hum below 50 Hz is not a voice
            pitch = float(power.argmax()) * RATE / (1 << 15)
            voice = 0 if pitch < 600 else 1 if pitch < 1200 else 2 if pitch < 2400 else 3
            out.append(Heard(word_for(pitch), at / 100, stop / 100, voice))
    return out


def first_ear(words: list[Heard]) -> list[Heard]:
    """What the speech model hears: everybody but the fourth voice, so that there are words of a speaker who is not known."""
    return [w for w in words if w.voice != 3]


def second_ear(words: list[Heard]) -> list[Heard]:
    """What the other model hears: the same, except that it always mishears one word of the vocabulary."""
    return [Heard("invois" if w.text == "invoice" else w.text, w.start, w.end, w.voice) for w in words]
