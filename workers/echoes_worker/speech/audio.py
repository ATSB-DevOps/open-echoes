"""ffmpeg and ffprobe on untrusted media, and simple measurements of the sound."""

from __future__ import annotations

import json
import os
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

import numpy as np

from ..errors import JobError
from ..sandbox import run_tool
from ..sandbox.made import create_made, open_made

RATE = 16_000
FRAME = 480  # 30 ms
FRAME_MS = 30
MAX_HOURS = 10
SILENT_DB = -65.0
LOW_DB = -45.0
NOTHING_DB = -100.0  # below what 16 bits can hold: no sound at all

# Containers only. Playlists, concat scripts and image sequences could make ffmpeg open other files.
_FORMATS = "wav,w64,mp3,flac,ogg,aac,aiff,caf,au,amr,amrnb,amrwb,asf,avi,flv,mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,mpegts,mpeg"
_SAFE_INPUT = ["-protocol_whitelist", "file,pipe", "-format_whitelist", _FORMATS]
_QUIET = ["-hide_banner", "-loglevel", "error"]
_BAD_FILE = JobError("media_unreadable", "This file could not be read as audio or video.")


@dataclass(frozen=True)
class Probe:
    duration_ms: int  # 0 when the container does not say
    channels: int
    audio_codec: str
    video_codec: str | None
    pixel_format: str | None
    height: int
    formats: tuple[str, ...]
    sound_tracks: int = 1
    sound_index: int = 0  # number of the first sound track among all tracks
    sample_rate: int = 0
    stated_ms: int | None = None  # length of the first sound track itself, when the file says


def probe(source: Path, workdir: Path, check: Callable[[], None]) -> Probe:
    argv = ["ffprobe", *_QUIET, *_SAFE_INPUT, "-of", "json", "-show_format", "-show_streams", str(source)]
    code, out = run_tool(argv, workdir=workdir, timeout=60, check=check)
    try:
        info = json.loads(out) if code == 0 else {}
    except ValueError:
        info = {}
    streams = info.get("streams") or []
    if not streams:
        raise _BAD_FILE
    audio = [s for s in streams if s.get("codec_type") == "audio"]
    if not audio:
        raise JobError("no_audio", "This file has no sound track, so there is nothing to transcribe.")
    pictures = [s for s in streams if s.get("codec_type") == "video" and not (s.get("disposition") or {}).get("attached_pic")]
    video = pictures[0] if pictures else {}
    try:
        duration = float(info.get("format", {}).get("duration") or 0)
    except ValueError:
        duration = 0.0
    if duration > MAX_HOURS * 3600:
        raise JobError("media_too_long", f"Recordings longer than {MAX_HOURS} hours are not supported.")
    return Probe(
        duration_ms=int(duration * 1000),
        channels=int(audio[0].get("channels") or 1),
        audio_codec=str(audio[0].get("codec_name")),
        video_codec=video.get("codec_name"),
        pixel_format=video.get("pix_fmt"),
        height=int(video.get("height") or 0),
        formats=tuple(str(info.get("format", {}).get("format_name", "")).split(",")),
        sound_tracks=len(audio),
        sound_index=int(audio[0].get("index") or 0),
        sample_rate=int(audio[0].get("sample_rate") or 0),
        stated_ms=_length(audio[0].get("duration") or (audio[0].get("tags") or {}).get("DURATION")),
    )


def _length(stated: object) -> int | None:
    """Milliseconds from "61.3" or "00:01:01.300000000"."""
    seconds = 0.0
    try:
        for part in str(stated or "").split(":"):
            seconds = seconds * 60 + float(part)
    except ValueError:
        return None
    return int(seconds * 1000) if 0 < seconds < 1e7 else None


def _budget(probe: Probe, per_minute: float) -> float:
    minutes = (probe.duration_ms or 3_600_000) / 60_000
    return 120 + minutes * per_minute


def decode(source: Path, info: Probe, workdir: Path, check: Callable[[], None], complaints: list[int] | None = None) -> np.memmap:
    """Decode to 16 kHz 16-bit samples, shape (samples, channels). Stereo is kept; more channels are mixed to one.

    `complaints` gets the number of errors that ffmpeg reported. See damage.py for what is made of them.
    """
    channels = 2 if info.channels == 2 else 1
    raw = workdir / "audio.pcm"
    argv = ["ffmpeg", *_QUIET, "-nostdin", "-y", *_SAFE_INPUT, "-i", str(source), "-map", "0:a:0", "-vn", "-sn", "-dn"]
    # Gaps are filled and the start is padded, so sample position equals playback position.
    argv += ["-af", "aresample=async=1:first_pts=0", "-ac", str(channels), "-ar", str(RATE)]
    argv += ["-t", str(MAX_HOURS * 3600 + 60), "-c:a", "pcm_s16le", "-f", "s16le", str(raw)]
    run_tool(argv, workdir=workdir, timeout=_budget(info, 6), check=check, complaints=complaints)
    # A damaged tail gives an error code but usable sound before it, so the amount of sound decides.
    frame_bytes = 2 * channels
    if not raw.exists() and not raw.is_symlink():
        raise _BAD_FILE
    sound = open_made(raw, workdir)
    size = os.fstat(sound.fileno()).st_size
    samples = size // frame_bytes
    if samples < RATE // 10:
        raise _BAD_FILE
    if samples > (MAX_HOURS * 3600 + 30) * RATE:
        raise JobError("media_too_long", f"Recordings longer than {MAX_HOURS} hours are not supported.")
    return np.memmap(sound, dtype=np.int16, mode="r", shape=(samples, channels))


def complaints_about(source: Path, info: Probe, workdir: Path, check: Callable[[], None]) -> int:
    """How many errors ffmpeg reports while it decodes the first sound track."""
    found: list[int] = []
    argv = ["ffmpeg", *_QUIET, "-nostdin", *_SAFE_INPUT, "-i", str(source), "-map", "0:a:0", "-f", "null", "-"]
    run_tool(argv, workdir=workdir, timeout=_budget(info, 6), check=check, complaints=found)
    return sum(found)


def to_flac(samples: np.ndarray, target: Path, workdir: Path, check: Callable[[], None]) -> Path:
    raw = target.with_suffix(".s16")
    with create_made(raw, workdir) as fh:
        fh.write(np.ascontiguousarray(samples, dtype="<i2").data)
    argv = ["ffmpeg", *_QUIET, "-nostdin", "-y", "-f", "s16le", "-ar", str(RATE), "-ac", "1", "-i", str(raw)]
    argv += ["-map_metadata", "-1", "-c:a", "flac", "-compression_level", "5", str(target)]
    code, _ = run_tool(argv, workdir=workdir, timeout=180, check=check)
    raw.unlink(missing_ok=True)
    if code != 0:
        raise JobError("audio_encode_failed", "The sound could not be prepared for transcription.", retryable=True)
    return target


def playback(
    source: Path, info: Probe, duration_ms: int, workdir: Path, check: Callable[[], None]
) -> tuple[Path, str, str] | None:
    """A version every current browser can play: path, neutral name and media type. None when none could be made.

    Large pictures need much memory for every decoder thread, so the second try uses only one.
    """
    for threads in ("2", "1"):
        try:
            made = _playback(source, info, workdir, check, threads)
        except JobError as exc:
            if exc.code != "file_too_complex":
                raise
            break  # it ran out of time, and fewer threads would take longer
        if made and _whole(made[0], info, duration_ms, workdir, check):
            return made
    for name in ("playback.m4a", "playback.mp4"):
        (workdir / name).unlink(missing_ok=True)
    return None


def _whole(target: Path, info: Probe, duration_ms: int, workdir: Path, check: Callable[[], None]) -> bool:
    try:
        made = probe(target, workdir, check)
    except JobError:
        return False
    if info.video_codec and not made.video_codec:
        return False
    return abs((made.stated_ms or made.duration_ms) - duration_ms) <= max(1000, duration_ms // 1000)


def _playback(source: Path, info: Probe, workdir: Path, check: Callable[[], None], threads: str) -> tuple[Path, str, str] | None:
    base = ["ffmpeg", *_QUIET, "-nostdin", "-y", "-filter_threads", threads, "-threads", threads, *_SAFE_INPUT]
    base += ["-i", str(source), "-map_metadata", "-1", "-map_chapters", "-1"]
    sound = ["-map", "0:a:0", "-c:a", "aac", "-b:a", "96k", "-ac", str(min(2, info.channels)), "-ar", "48000"]
    sound += ["-af", "aresample=async=1:first_pts=0"]
    fast = ["-movflags", "+faststart"]
    if info.video_codec is None:
        target = workdir / "playback.m4a"
        code, _ = run_tool([*base, "-vn", *sound, *fast, str(target)], workdir=workdir, timeout=_budget(info, 10), check=check)
        kind = ("playback.m4a", "audio/mp4")
    else:
        target = workdir / "playback.mp4"
        playable = info.video_codec == "h264" and info.pixel_format == "yuv420p"
        if playable:
            picture = ["-map", "0:v:0", "-c:v", "copy"]
        else:
            scale = "scale=w='trunc(iw*min(1,720/ih)/2)*2':h='trunc(min(ih,720)/2)*2'"
            picture = ["-map", "0:v:0", "-c:v", "libx264", "-preset", "veryfast", "-crf", "26", "-pix_fmt", "yuv420p"]
            picture += ["-vf", scale, "-threads", threads]
        minutes = 10 if playable else 120
        code, _ = run_tool(
            [*base, "-sn", "-dn", *picture, *sound, *fast, str(target)],
            workdir=workdir,
            timeout=_budget(info, minutes),
            check=check,
            memory=2000 * 1024 * 1024,
        )
        kind = ("playback.mp4", "video/mp4")
    return (target, *kind) if code == 0 and target.exists() else None


def frame_db(samples: np.ndarray) -> np.ndarray:
    """Loudness of each 30 ms frame in dB below full scale, shape (frames, channels)."""
    frames = len(samples) // FRAME
    channels = samples.shape[1]
    out = np.empty((max(frames, 1), channels), dtype=np.float32)
    out.fill(-120.0)
    step = 20_000
    for start in range(0, frames, step):
        end = min(frames, start + step)
        block = samples[start * FRAME : end * FRAME].astype(np.float32) / 32768.0
        power = (block.reshape(end - start, FRAME, channels) ** 2).mean(axis=1)
        out[start:end] = 10 * np.log10(power + 1e-12)
    return out


def peaks(samples: np.ndarray, most: int = 4000) -> tuple[list[float], int]:
    """Waveform for the player: values 0..1 and the time each one covers."""
    duration_ms = len(samples) * 1000 // RATE
    step_ms = max(100, -(-duration_ms // most))
    width = RATE * step_ms // 1000
    values = [
        round(float(np.abs(samples[i : i + width].astype(np.int32)).max()) / 32768.0, 3) for i in range(0, len(samples), width)
    ]
    return values, step_ms


def separate_speakers(samples: np.ndarray, db: np.ndarray) -> bool:
    """True when the two channels hold different people, as with one microphone each.

    Ordinary stereo has nearly the same sound on both sides. Separate microphones or phone legs do not: the channels are
    unrelated, both carry speech, and at most moments one is clearly louder than the other.
    """
    if samples.shape[1] != 2:
        return False
    floor = np.maximum(np.percentile(db, 10, axis=0) + 10, -55.0)
    active = db > floor
    either = active.any(axis=1)
    if either.sum() < 100 or (active.mean(axis=0) < 0.03).any():  # 3 s of speech, and some on both sides
        return False
    gap = np.abs(db[either, 0] - db[either, 1])
    if (gap > 10).mean() < 0.7:
        return False
    chosen = np.flatnonzero(either)
    if len(chosen) > 4000:
        chosen = chosen[:: len(chosen) // 4000]
    left_right = np.concatenate([samples[i * FRAME : (i + 1) * FRAME].astype(np.float32) for i in chosen])
    left, right = left_right[:, 0], left_right[:, 1]
    norm = float(np.sqrt((left**2).sum() * (right**2).sum()))
    return norm > 0 and abs(float((left * right).sum())) / norm < 0.3
