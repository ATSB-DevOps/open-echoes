"""ingest_media: from an uploaded recording to segments."""

from __future__ import annotations

import re
from collections import Counter
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass, field
from itertools import count

import numpy as np

from ..job import Job
from ..log import log
from ..notices import Notices
from ..sandbox.made import create_made, read_made
from . import audio, chunks, compare, damage, gaps, segments
from .merge import Speakers, join_chunk
from .words import Word, from_answer

_UTTERANCES_PER_CHUNK = 1_000_000
_WORTH_MS = 1000  # with less context than this, a request for the stretch alone would be the same again
_MOST_AGAIN = 40  # second requests for one part: with 20 s at least for each hole there cannot be many more


@dataclass
class _Track:
    number: int
    label: str
    sound: np.ndarray
    loud: np.ndarray
    plan: list[chunks.Chunk]
    elsewhere: np.ndarray | None = None  # frames that hold the voice of the other microphone
    tried: list[tuple[int, int]] = field(default_factory=list)  # stretches that were sent again
    alone: list[tuple[int, int]] = field(default_factory=list)  # of these, the ones whose words came only without context

    def wordless(
        self, words: list[Word], start_ms: int, end_ms: int, least_ms: int, tried: list[tuple[int, int]]
    ) -> list[tuple[int, int]]:
        """Stretches without words, except those in `tried`."""
        last = min(least_ms, gaps.LAST_MS)
        found = gaps.wordless(words, self.sound, self.loud, start_ms, end_ms, least_ms, last, self.elsewhere)
        new = [(a, b) for a, b in found if sum(max(0, min(b, d) - max(a, c)) for c, d in tried) * 2 < b - a]
        return gaps.together(new, words)


def _hear(
    job: Job, samples: np.ndarray, chunk: chunks.Chunk, name: str, diarize: bool, second: bool
) -> tuple[list[Word], list[list[int]]]:
    """Words of a chunk, and the times at which only the second model heard speech."""
    first, last = chunk.start_ms * audio.RATE // 1000, chunk.end_ms * audio.RATE // 1000
    path = audio.to_flac(samples[first:last], job.folder / f"{name}.flac", job.folder, job.check)
    length = chunk.end_ms - chunk.start_ms
    meta = {
        "start_ms": chunk.start_ms,
        "duration_ms": length,
        "language_hints": _hints(job.context.get("language_hints") or []),
        "diarize": diarize,
        "pass": "primary",
    }
    base = chunk.index * _UTTERANCES_PER_CHUNK
    sound = read_made(path, job.folder, 256 * 1024 * 1024)
    path.unlink()
    more: list[list[int]] = []
    words = from_answer(job.api.transcribe(sound, meta), chunk.start_ms, length, base)
    if second:
        answer = job.api.transcribe(sound, {**meta, "pass": "second"})
        compare.mark(words, from_answer(answer, chunk.start_ms, length), more)
        for word in words:
            word.second_call = answer.get("model_call_id")
    return words, more


def _hints(asked: list[str]) -> list[str]:
    """Tamil goes to another model than the rest, and the API may know it only by its shortest name."""
    short = ["ta" if re.split(r"[-_]", h.strip().lower())[0] in ("ta", "tam") else h for h in map(str, asked)]
    return list(dict.fromkeys(short))


class _Again:
    """Sends a stretch that sounds like speech but has no words once more, and if that brings nothing, a last time alone
    (contract sections 24 and 25)."""

    def __init__(self, job: Job, diarize: bool, second: bool, duration_ms: int):
        self.job, self.diarize, self.second, self.duration_ms = job, diarize, second, duration_ms
        self.doubts: list[int] = []
        self.numbers = count(1)

    def ask(
        self,
        track: _Track,
        words: list[Word],
        more: list[list[int]],
        hole: tuple[int, int],
        within: tuple[int, int],
        name: Callable[[str], str],
        tried: list[tuple[int, int]],
    ) -> list[Word]:
        for start, end in gaps.pieces(track.loud, *hole):
            tried.append((start, end))
            sent = gaps.around(words, start, end, self.duration_ms)
            words = self._send(track, words, more, (start, end), sent, within, name)
            # A faint voice may be heard only without the louder ones around it. Music is not worth another request.
            louder = (end - start) + _WORTH_MS < sent[1] - sent[0]
            if louder and not any(start < w.middle < end for w in words) and gaps.like_a_voice(track.sound, start, end):
                words = self._send(track, words, more, (start, end), (start, end), within, name)
                if any(start < w.middle < end for w in words):
                    track.alone.append((start, end))
        return words

    def _send(
        self,
        track: _Track,
        words: list[Word],
        more: list[list[int]],
        hole: tuple[int, int],
        sent: tuple[int, int],
        within: tuple[int, int],
        name: Callable[[str], str],
    ) -> list[Word]:
        start, end = hole
        number = next(self.numbers)
        chunk = chunks.Chunk(100_000 + number, *sent, start)
        found, only_second = _hear(self.job, track.sound, chunk, f"t{track.number}g{number}", self.diarize, self.second)
        found = [w for w in found if within[0] <= w.middle <= within[1]]
        if not found:
            more += only_second
            return words
        words = gaps.place(words, found, hole, sent, self.doubts, name)
        compare.keep_alone(words, found, start, end)
        # What was said about this stretch before no longer holds.
        more[:] = [r for r in more if not (start - 1000 <= r[0] and r[1] <= end + 1000)]
        more += [r for r in only_second if r[0] < end and r[1] > start]
        return words

    def part(self, track: _Track, chunk: chunks.Chunk, words: list[Word], more: list[list[int]]) -> list[Word]:
        """The words of one part, completed. An empty answer, or one that stopped early, is not believed when the sound says
        otherwise."""
        least = gaps.LEAST_MS if words else gaps.WHOLE_MS if self.duration_ms <= 60_000 else gaps.LAST_MS
        tried: list[tuple[int, int]] = []  # its own, because the neighbours are worked on at the same time
        for _ in range(_MOST_AGAIN):
            holes = track.wordless(words, chunk.start_ms, chunk.end_ms, least, tried)
            if not holes:
                break
            mark = f"again {next(self.numbers)} "
            words = self.ask(track, words, more, holes[0], (chunk.start_ms, chunk.end_ms), lambda label, m=mark: m + label, tried)
        track.tried += tried
        return words


def _joined(ranges: list[list[int]]) -> list[list[int]]:
    """The overlap of two chunks is compared twice, so ranges that touch become one."""
    out: list[list[int]] = []
    for start, end in sorted(ranges):
        if out and start <= out[-1][1]:
            out[-1][1] = max(out[-1][1], end)
        else:
            out.append([start, end])
    return out


def ingest_media(job: Job) -> dict:
    context = job.context
    options = context.get("options") or {}
    diarize = bool(options.get("diarize", True))
    second = bool(options.get("second_opinion", False))

    job.at("probing", 0.01)
    source = job.api.download(context["source_blob_id"], job.folder / "source", context["item"].get("sha256"))
    info = audio.probe(source, job.folder, job.check)

    job.at("extracting_audio", 0.04)
    notices = Notices()
    complaints: list[int] = []
    samples = audio.decode(source, info, job.folder, job.check, complaints)
    duration_ms = len(samples) * 1000 // audio.RATE
    damage.examine(source, info, duration_ms, sum(complaints), job.folder, job.check, notices)
    if info.sound_tracks > 1:
        notices.add("other_audio_tracks", tracks=list(range(2, info.sound_tracks + 1)))
    db = audio.frame_db(samples)
    values, step_ms = audio.peaks(samples)
    playback_id = None
    made = audio.playback(source, info, duration_ms, job.folder, job.check)
    if made:
        path, name, mime = made
        playback_id = job.api.upload(path, kind="playback", name=name, mime=mime)["id"]
        path.unlink()
    else:
        notices.add("playback_missing")
    source.unlink()

    split = audio.separate_speakers(samples, db)
    if split:
        sounds = [(f"Channel {c + 1}", samples[:, c], db[:, c]) for c in range(2)]
    elif samples.shape[1] == 2:
        mono = np.memmap(create_made(job.folder / "mono.pcm", job.folder), dtype=np.int16, mode="w+", shape=(len(samples),))
        for i in range(0, len(samples), audio.RATE * 60):
            mono[i : i + audio.RATE * 60] = samples[i : i + audio.RATE * 60].mean(axis=1)
        loud = audio.frame_db(mono.reshape(-1, 1))[:, 0]
        best = int(np.percentile(db, 95, axis=0).argmax())
        if np.percentile(loud, 95) < np.percentile(db[:, best], 95) - 12:
            sounds = [("", samples[:, best], db[:, best])]  # opposite-phase stereo cancels when mixed
        else:
            sounds = [("", mono, loud)]
    else:
        sounds = [("", samples[:, 0], db[:, 0])]

    tracks = [_Track(n, label, sound, loud, chunks.plan(loud, duration_ms)) for n, (label, sound, loud) in enumerate(sounds)]
    work: list[tuple[_Track, chunks.Chunk]] = []
    quiet: list[list[int]] = []
    for track in tracks:
        for chunk in track.plan:
            if not chunks.is_silent(track.loud, chunk):
                work.append((track, chunk))
            elif not chunks.is_silent(track.loud, chunk, audio.NOTHING_DB):
                quiet.append([chunk.cut_ms, chunk.end_ms])
    log("info", "speech.planned", job_id=job.id, duration_ms=duration_ms, channels_split=split, chunks=len(work))

    job.at("transcribing", 0.15)
    heard: dict[tuple[int, int], list[Word]] = {}
    more: dict[tuple[int, int], list[list[int]]] = {}
    again = _Again(job, diarize and not split, second, duration_ms)

    def together(stage: str, start: float, share: float, make: Callable[[_Track, chunks.Chunk], tuple]) -> None:
        """Do something for every part, several at a time."""
        pool = ThreadPoolExecutor(max_workers=job.cfg.transcribe_parallel, thread_name_prefix="chunk")
        try:
            futures = {pool.submit(make, track, chunk): (track.number, chunk.index) for track, chunk in work}
            for done, future in enumerate(as_completed(futures), 1):
                heard[futures[future]], more[futures[future]] = future.result()
                job.at(stage, start + share * done / len(work))
        finally:
            pool.shutdown(wait=True, cancel_futures=True)

    def first(track: _Track, chunk: chunks.Chunk) -> tuple:
        return _hear(job, track.sound, chunk, f"t{track.number}c{chunk.index}", again.diarize, second)

    def complete(track: _Track, chunk: chunks.Chunk) -> tuple:
        key = track.number, chunk.index
        return again.part(track, chunk, heard[key], more[key]), more[key]

    together("transcribing", 0.15, 0.7, first)
    blank = {key for key, words in heard.items() if not words}
    if split:
        said = [[w for (number, _), words in heard.items() if number == t.number for w in words] for t in tracks]
        for track, other in ((0, 1), (1, 0)):
            tracks[track].elsewhere = gaps.other_voice(tracks[track].loud, tracks[other].loud, said[other])
    # Each part is completed before the parts are joined, so that a wrong clock in one does not spoil the join as well.
    together("aligning", 0.86, 0.1, complete)

    job.at("aligning", 0.97)
    out: list[dict] = []
    languages: Counter[str] = Counter()
    codes = ("speech_without_words", "faint_words_unsure", "sound_without_words", "part_without_words")
    stretched: list[list[int]] = []
    without: dict[str, list[list[int]]] = {code: [] for code in codes}
    for track in tracks:
        speakers = Speakers()
        words: list[Word] = []
        doubts: list[int] = []
        for chunk in track.plan:
            words = join_chunk(words, heard.get((track.number, chunk.index), []), chunk, speakers, doubts)
        again.doubts += doubts
        # A stretch over the border of two parts was too short in each of them.
        only_second = more.setdefault((track.number, 0), [])
        for hole in track.wordless(words, 0, duration_ms, gaps.LEAST_MS, track.tried):
            words = again.ask(track, words, only_second, hole, (0, duration_ms), lambda _, s=speakers: s.new(), track.tried)
        for start, end in track.tried:
            left = [(start, end)]
            if any(start < w.middle < end for w in words):
                last = gaps.LAST_MS if end >= duration_ms - 1000 else None
                left = gaps.wordless(words, track.sound, track.loud, start, end, gaps.LEAST_MS, last, track.elsewhere)
            if (start, end) in track.alone and any(start < w.middle < end for w in words):
                without["faint_words_unsure"].append([start, end])
            for a, b in left:
                voice = gaps.like_a_voice(track.sound, a, b)
                without["speech_without_words" if voice else "sound_without_words"].append([a, b])
        for chunk in track.plan:
            a, b = chunk.cut_ms, chunk.end_ms
            here = (*words, *(w for (_, i), some in heard.items() if split and i == chunk.index for w in some))
            asked = any(c < b and a < d for c, d in track.tried)
            if (track.number, chunk.index) in blank and not asked and not any(a < w.middle < b for w in here):
                without["part_without_words"].append([a, b])
        if track.label:
            for word in words:
                word.speaker = track.label
        elif not diarize:
            for word in words:
                word.speaker = None
        languages.update(w.language for w in words if w.language)
        out += segments.build(words, track.loud, track.label or None, stretched)
    out.sort(key=lambda s: (s["start_ms"], s["end_ms"]))
    total = sum(languages.values())
    only_there = [r for ranges in more.values() for r in ranges]
    if only_there:
        notices.add("second_model_heard_more", ranges=_joined(only_there))
    for code, ranges in without.items():
        if ranges:
            notices.add(code, ranges=_joined(ranges))
    if stretched:
        notices.add("words_stretched", ranges=_joined(stretched))
    if quiet:
        notices.add("quiet_part_skipped", ranges=_joined(quiet))
    if again.doubts:
        notices.add("join_uncertain", at_ms=sorted(set(again.doubts)))
    return {
        "duration_ms": duration_ms,
        "playback_blob_id": playback_id,
        "peaks": values,
        "step_ms": step_ms,
        # A stray foreign word does not make a recording multilingual.
        "languages": [code for code, count in languages.most_common() if count >= max(2, total * 0.01)],
        "segments": out,
        "warnings": notices.list(),
    }
