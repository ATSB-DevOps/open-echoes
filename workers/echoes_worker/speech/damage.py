"""Is the recording whole? What the file promises is compared with what could be decoded.

Three signs are used: the length the file states, holes in the times (or places) of its packets, and errors of the decoder.
Not every loss leaves a sign. An MP3 or AAC file without a header, cut between two frames, looks like a shorter recording.
"""

from __future__ import annotations

import contextlib
import mmap
import os
import re
import struct
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from pathlib import Path
from typing import BinaryIO

from ..notices import Notices
from ..sandbox import run_tool
from ..sandbox.made import create_made, open_made
from . import audio
from .audio import _QUIET, _SAFE_INPUT, Probe

_HOLE_MS = 100
_PAUSE_MS = 2000  # recorders that note the time of each packet may pause, so a short hole without an error is normal there
_MOST_GAPS = 200
_TIMED = {"mov", "mp4", "m4a", "3gp", "3g2", "mj2", "matroska", "webm", "mpegts", "mpeg", "asf", "avi", "flv"}
_GUESSED = {"aac", "amr", "amrnb", "amrwb", "mpegts", "mpeg"}  # ffprobe works out the length of these from their size
_STREAMED = {0, 0x7FFFFFFF, 0xFFFFFFFF}
_FILLING = 4096


def _each(
    source: Path, what: str, every_track: bool, info: Probe, workdir: Path, check: Callable[[], None]
) -> Iterator[dict[str, float]]:
    """The numbers ffprobe lists for each packet or frame, one at a time: a long recording has a million of them."""
    target = workdir / "times.txt"
    argv = ["ffprobe", *_QUIET, *_SAFE_INPUT, *([] if every_track else ["-select_streams", "a:0"])]
    argv += ["-show_entries", what, "-of", "compact=p=0", str(source)]
    minutes = (info.duration_ms or 3_600_000) / 60_000
    run_tool(argv, workdir=workdir, timeout=120 + minutes * 3, check=check, stdout=target, file_size=1024 * 1024 * 1024)
    with open_made(target, workdir) as fh:
        for number, line in enumerate(fh):
            if number % 50_000 == 0:
                check()
            entry = {}
            for part in line.decode("ascii", "replace").strip().split("|"):
                name, _, value = part.partition("=")
                with contextlib.suppress(ValueError):
                    entry[name] = float(value)
            yield entry
    target.unlink()


def _merged(gaps: list[list[int]]) -> list[list[int]]:
    out: list[list[int]] = []
    for start, end in sorted(gaps):
        if out and start - out[-1][1] < 1000:
            out[-1][1] = max(out[-1][1], end)
        else:
            out.append([start, end])
    return out[:_MOST_GAPS]


class _Row:
    """Watches a row of packets or frames for holes in its times and for skipped bytes."""

    def __init__(self, least_ms: int, begin: float | None = None):
        self.least_ms = least_ms
        self.begin = begin
        self.end = begin
        self.place: float | None = None
        self.gaps: list[list[int]] = []
        self.skips: list[list[int]] = []

    def add(self, at: float | None, length: float, place: float | None = None, size: float | None = None) -> None:
        if at is None:
            return
        if self.begin is None:
            self.begin = at
        if self.end is not None and (at - self.end) * 1000 >= self.least_ms and len(self.gaps) < 10_000:
            self.gaps.append([int(self.end * 1000), int(at * 1000)])
        self.end = max(self.end or 0.0, at + length)
        if place is not None and size is not None:
            # In a bare row of packets, bytes between two of them are damage. Later times then come too early.
            if self.place is not None and place > self.place and len(self.skips) < 10_000:
                self.skips.append([int(at * 1000)] * 2)
            self.place = place + size


@dataclass
class _Promise:
    """What a container says about its own size."""

    ms: int | None = None  # length of the sound it announces
    cut: bool = False  # it announces more bytes than there are
    open: bool = False  # it does not say where it ends
    stopped: bool = False  # it goes on behind a damaged place, but no program can read on from there


def _riff(source: Path) -> _Promise:
    """WAV. ffprobe gives the length of what is there, or of what an outdated header says, without a word."""
    with open(source, "rb") as fh:
        whole = fh.seek(0, os.SEEK_END)
        fh.seek(0)
        head = fh.read(12)
        if head[:4] not in (b"RIFF", b"RF64", b"BW64") or head[8:12] != b"WAVE":
            return _Promise(open=True)
        rate = large = 0
        for _ in range(100):
            chunk = fh.read(8)
            if len(chunk) < 8:
                break
            size = int.from_bytes(chunk[4:], "little")
            if chunk[:4] == b"data":
                size = large if size == 0xFFFFFFFF and large else size
                if not rate or size in _STREAMED:
                    break
                start = fh.tell()
                beyond = whole - start - size
                if beyond > rate // 10 and not _only_chunks(fh, start + size, whole):
                    size += beyond  # a recorder that stopped before it could update the header
                return _Promise(ms=size * 1000 // rate)
            if chunk[:4] == b"fmt ":
                rate = int.from_bytes(fh.read(16)[8:12], "little")
                size -= 16
            elif chunk[:4] == b"ds64":
                large = int.from_bytes(fh.read(16)[8:16], "little")
                size -= 16
            fh.seek(size + (size & 1), os.SEEK_CUR)
    return _Promise(open=True)


def _only_chunks(fh: BinaryIO, at: int, end: int) -> bool:
    """Whether what follows the sound is further parts of the file, such as a title, or empty."""
    for first in (at, at + (at & 1)):
        place = first
        while place + 8 <= end:
            fh.seek(place)
            head = fh.read(8)
            if not re.fullmatch(rb"[A-Za-z0-9_ ]{4}", head[:4]):
                break
            size = int.from_bytes(head[4:], "little")
            place += 8 + size + (size & 1)
        if place > first and place in (end, end + 1):
            return True
    fh.seek(at)
    while block := fh.read(1024 * 1024):
        if block.strip(b"\0"):
            return False
    return True


def _w64(source: Path) -> _Promise:
    with open(source, "rb") as fh:
        whole = fh.seek(0, os.SEEK_END)
        fh.seek(40)
        rate = 0
        for _ in range(100):
            at = fh.tell()
            head = fh.read(24)
            if len(head) < 24:
                break
            size = int.from_bytes(head[16:], "little")
            if head[:4] == b"data":
                if not rate or size <= 24 or size >= 1 << 62:
                    break
                return _Promise(ms=(size - 24) * 1000 // rate, cut=at + size > whole)
            if head[:4] == b"fmt ":
                rate = int.from_bytes(fh.read(16)[8:12], "little")
            if size < 24:
                break
            fh.seek(at + size + (-size % 8))
    return _Promise(open=True)


def _caf(source: Path) -> _Promise:
    with open(source, "rb") as fh:
        whole = fh.seek(0, os.SEEK_END)
        fh.seek(8)
        rate = 0.0
        for _ in range(100):
            head = fh.read(12)
            if len(head) < 12:
                break
            at, size = fh.tell(), int.from_bytes(head[4:], "big", signed=True)
            if head[:4] == b"desc":
                desc = fh.read(32)
                packet, frames = int.from_bytes(desc[16:20], "big"), int.from_bytes(desc[20:24], "big")
                if len(desc) == 32 and packet and frames:
                    rate = struct.unpack(">d", desc[:8])[0] / frames * packet
            if head[:4] == b"data":
                if size < 4:
                    break
                return _Promise(ms=int((size - 4) * 1000 / rate) if rate > 0 else None, cut=at + size > whole)
            if size < 0:
                break
            fh.seek(at + size)
    return _Promise(open=True)


def _avi(source: Path) -> _Promise:
    with open(source, "rb") as fh:
        whole = fh.seek(0, os.SEEK_END)
        fh.seek(0)
        at, ms = 0, None
        first = fh.read(4096)
        header = first.find(b"avih")
        if 0 < header < len(first) - 28:
            frame, _, _, _, frames = struct.unpack("<5I", first[header + 8 : header + 28])
            ms = frame * frames // 1000 or None
        while at + 12 <= whole:
            fh.seek(at)
            head = fh.read(12)
            size = int.from_bytes(head[4:8], "little")
            if head[:4] != b"RIFF":
                break
            if size in _STREAMED:
                return _Promise(open=True)
            if at + 8 + size > whole:
                return _Promise(ms=ms, cut=True)
            at += 8 + size + (size & 1)
    return _Promise()


_CHUNK = re.compile(rb"\d\d(?:db|dc|pc|wb|tx|sb)|ix\d\d|idx1|JUNK")
_SOUND_OR_PICTURE = re.compile(rb"\d\d(?:db|dc|wb)")


def _avi_breaks(source: Path) -> list[int]:
    """Times at which the row of chunks in an AVI file is broken. Its sound has no times of its own: what follows a loss moves
    forward, so the length alone would look as if the end were missing."""
    out: list[int] = []
    with open(source, "rb") as fh, mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ) as data:
        header, at = data.find(b"avih", 0, 4096), data.find(b"movi")
        if header < 0 or at < 0:
            return out
        frame_us = int.from_bytes(data[header + 8 : header + 12], "little")
        at += 4
        frames = 0
        whole = len(data)
        while at + 8 <= whole and len(out) < _MOST_GAPS:
            kind, size = data[at : at + 4], int.from_bytes(data[at + 4 : at + 8], "little")
            if kind in (b"RIFF", b"LIST"):
                inside = kind == b"RIFF" or data[at + 8 : at + 12] in (b"movi", b"rec ")
                at += 12 if inside else 8 + size + (size & 1)
                continue
            if _CHUNK.fullmatch(kind) and at + 8 + size <= whole:
                frames += kind[2:] in (b"dc", b"db")
                at += 8 + size + (size & 1)
                continue
            search = at + 8 * bool(_CHUNK.fullmatch(kind))
            # One search after the other: an iterator would keep the file mapped, and closing it would fail.
            found = _SOUND_OR_PICTURE.search(data, max(0, search - 1))
            while found and not _goes_on(data, found.start()):
                found = _SOUND_OR_PICTURE.search(data, found.start() + 1)
            if not found:
                break
            following = found.start()
            if following - at > 2:  # some programs leave out the byte that fills an odd chunk
                out.append(frames * frame_us // 1000)
            at = following
    return out


def _goes_on(data: mmap.mmap, at: int) -> bool:
    """Whether a chunk starts here and another one behind it."""
    size = int.from_bytes(data[at + 4 : at + 8], "little")
    behind = at + 8 + size
    return behind == len(data) or any(
        _CHUNK.fullmatch(data[p : p + 4]) or data[p : p + 4] in (b"LIST", b"RIFF") for p in (behind, behind + 1)
    )


_TOP_BOXES = {
    b"ftyp", b"styp", b"moov", b"moof", b"mdat", b"mfra", b"sidx", b"ssix", b"free", b"skip", b"wide", b"uuid", b"emsg", b"prft",
    b"pdin", b"meta", b"pnot", b"PICT", b"junk", b"udta",
}  # fmt: skip


def _boxes(source: Path) -> _Promise:
    """MP4 and QuickTime. A recording in fragments has no length of its own; a list at its end shows that it was finished."""
    kinds = set()
    with open(source, "rb") as fh:
        whole = fh.seek(0, os.SEEK_END)
        at = 0
        while at + 8 <= whole:
            fh.seek(at)
            head = fh.read(16)
            size, kind = int.from_bytes(head[:4], "big"), head[4:8]
            if size == 1:
                size = int.from_bytes(head[8:16], "big")
            lost = kind not in _TOP_BOXES or 0 < size < 8 or at + size > whole
            if lost and b"moof" in kinds and b"mfra" not in kinds:
                goes_on, last_ms = _later_fragment(fh, at)
                if goes_on:
                    return _Promise(ms=last_ms, cut=True, stopped=True)
            if size < 8:  # 0: up to the end
                break
            kinds.add(kind)
            if at + size > whole:
                return _Promise(cut=kind in (b"mdat", b"moof"))
            at += size
    return _Promise(open=b"moof" in kinds and b"mfra" not in kinds)


def _inside(data: bytes) -> Iterator[tuple[bytes, bytes]]:
    """Name and content of each box in a row."""
    at = 0
    while at + 8 <= len(data):
        size = int.from_bytes(data[at : at + 4], "big")
        if size < 8:
            return
        yield data[at + 4 : at + 8], data[at + 8 : at + size]
        at += size


def _later_fragment(fh: BinaryIO, at: int) -> tuple[bool, int | None]:
    """Whether fragments follow behind a place where the row of boxes is broken, and the time at which the last one starts."""
    with mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ) as data:
        last = data.rfind(b"moof\0\0\0\x10mfhd", at)
        head = data.find(b"moov")
        if last < 0 or head < 4:
            return last >= 0, None
        ticks: dict[int, int] = {}
        for kind, track in _inside(data[head + 4 : head - 4 + int.from_bytes(data[head - 4 : head], "big")]):
            if kind != b"trak":
                continue
            parts = dict(_inside(track))
            number, media = parts.get(b"tkhd", b""), dict(_inside(parts.get(b"mdia", b""))).get(b"mdhd", b"")
            name = int.from_bytes(number[20:24] if number[:1] == b"\1" else number[12:16], "big")
            ticks[name] = int.from_bytes(media[20:24] if media[:1] == b"\1" else media[12:16], "big")
        times = []
        for kind, track in _inside(data[last + 4 : last - 4 + int.from_bytes(data[last - 4 : last], "big")]):
            parts = dict(_inside(track)) if kind == b"traf" else {}
            start, rate = parts.get(b"tfdt", b""), ticks.get(int.from_bytes(parts.get(b"tfhd", b"")[4:8], "big"))
            if start and rate:
                times.append(int.from_bytes(start[4:12] if start[:1] == b"\1" else start[4:8], "big") * 1000 // rate)
        return True, max(times, default=None)


_CONTAINERS: list[tuple[str, Callable[[Path], _Promise]]] = [
    ("wav", _riff), ("w64", _w64), ("caf", _caf), ("avi", _avi), ("mp4", _boxes),
]  # fmt: skip


def _has_length(source: Path) -> bool:
    """An MP3 file says how long it is only in a special first frame."""
    with open(source, "rb") as fh:
        head = fh.read(10)
        if head[:3] == b"ID3" and len(head) == 10:
            fh.seek(10 + sum((b & 0x7F) << shift for b, shift in zip(head[6:], (21, 14, 7, 0), strict=True)))
        else:
            fh.seek(0)
        frame = fh.read(4096)
    return any(mark in frame for mark in (b"Xing", b"Info", b"VBRI"))


_BITRATES = {
    (3, 1): (32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448),
    (3, 2): (32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384),
    (3, 3): (32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320),
    (2, 1): (32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256),
    (2, 2): (8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160),
}  # by version (3: MPEG 1, 2: older rates) and layer


def _frame(head: bytes) -> int:
    """Bytes of the MP3 frame that starts here, 0 when none does."""
    if len(head) < 4 or head[0] != 0xFF or head[1] & 0xE0 != 0xE0:
        return 0
    version, layer = head[1] >> 3 & 3, 4 - (head[1] >> 1 & 3)
    rate, speed, padding = head[2] >> 4, head[2] >> 2 & 3, head[2] >> 1 & 1
    if version == 1 or layer == 4 or rate in (0, 15) or speed == 3:
        return 0
    bits = _BITRATES[(3 if version == 3 else 2, min(layer, 3 if version == 3 else 2))][rate - 1] * 1000
    hertz = (44_100, 48_000, 32_000)[speed] >> {3: 0, 2: 1, 0: 2}[version]
    if layer == 1:
        return (12 * bits // hertz + padding) * 4
    return (72 if layer == 3 and version != 3 else 144) * bits // hertz + padding


def _tag(data: mmap.mmap, at: int) -> int:
    """Bytes of the title, lyrics or cover picture that starts here, 0 when none does."""
    head = data[at : at + 32]
    if head[:3] == b"ID3" and len(head) >= 10 and max(head[6:10]) < 128:
        return 10 + sum(b << shift for b, shift in zip(head[6:10], (21, 14, 7, 0), strict=True)) + (10 if head[5] & 16 else 0)
    if head[:3] == b"TAG":
        return 128
    if head[:8] == b"APETAGEX":
        return int.from_bytes(head[12:16], "little") + (32 if int.from_bytes(head[20:24], "little") & 1 << 29 else 0)
    if head[:11] == b"LYRICSBEGIN":
        ends = [e + 9 for e in (data.find(b"LYRICS200", at), data.find(b"LYRICSEND", at)) if e >= 0]
        return min(ends) - at if ends else 0
    return 0


def _without_tags(source: Path, workdir: Path, whole: bool) -> Path | None:
    """A copy of an MP3 file that holds only its sound, when there is something else between or behind it.

    Players skip such things, but a decoder reports them as damage. Bytes that are no known tag stay in, unless they are a
    little filling at the end. `whole`: as much sound as the file states was found, so whatever follows is not sound.
    """
    keep: list[tuple[int, int]] = []
    out = workdir / "sound.mp3"
    with open(source, "rb") as fh, mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ) as data:
        at = start = 0
        size = len(data)
        found = False
        while at < size:
            step = _frame(data[at : at + 4])
            if step:
                at += step
                continue
            tag = _tag(data, at)
            if tag:
                keep.append((start, at))
                found = found or at > start
                at = start = min(size, at + tag)
                continue
            following = at + 1
            while following < size:  # the next place with two frames in a row
                following = data.find(b"\xff", following)
                if following < 0:
                    break
                step = _frame(data[following : following + 4])
                if step and _frame(data[following + step : following + step + 4]):
                    break
                following += 1
            else:
                following = -1
            if following < 0:
                if whole or size - at <= _FILLING:
                    keep.append((start, at))
                    start, found = size, True
                break
            at = following
        keep.append((start, size))
        if not found:
            return None
        with create_made(out, workdir) as copy:
            for first, last in keep:
                for place in range(first, last, 1024 * 1024):
                    copy.write(data[place : min(last, place + 1024 * 1024)])
    return out


def _last_page(source: Path) -> tuple[bytes, int]:
    with open(source, "rb") as fh:
        size = fh.seek(0, os.SEEK_END)
        fh.seek(max(0, size - 70_000))
        tail = fh.read()
    return tail, tail.rfind(b"OggS")


def _last_page_marked(source: Path) -> bool:
    """A finished Ogg file carries a mark on its last page. Some recorders leave it out."""
    tail, at = _last_page(source)
    return at >= 0 and len(tail) > at + 5 and bool(tail[at + 5] & 4)


def _last_page_cut(source: Path) -> bool:
    """An Ogg file does not say how long it is, but its last page says how many bytes it has."""
    tail, at = _last_page(source)
    if at < 0 or len(tail) < at + 27:
        return True
    pages = tail[at + 26]
    table = tail[at + 27 : at + 27 + pages]
    return len(table) < pages or len(tail) < at + 27 + pages + sum(table)


def examine(
    source: Path, info: Probe, decoded_ms: int, complaints: int, workdir: Path, check: Callable[[], None], notices: Notices
) -> None:
    formats = set(info.formats)
    timed, bare = bool(formats & _TIMED), bool(formats & {"mp3", "aac"})
    promise = next((read(source) for name, read in _CONTAINERS if name in formats), _Promise())
    expected: int | None = info.stated_ms or info.duration_ms or None
    if "wav" in formats:
        expected = promise.ms
    elif (formats & _GUESSED) or ("mp3" in formats and not _has_length(source)):
        expected = None
    elif promise.ms and promise.ms > (expected or 0):
        expected = promise.ms

    sound = source
    if complaints and "mp3" in formats:
        whole = expected is not None and decoded_ms >= expected - _slack(expected)
        clean = _without_tags(source, workdir, whole)
        if clean:
            sound, complaints = clean, audio.complaints_about(clean, info, workdir, check)

    whole_file = info.video_codec is not None and info.stated_ms is None
    row = _Row(_PAUSE_MS if timed and not complaints else _HOLE_MS)
    # The length of a film counts only when all of its tracks stop early, because sound may rightly end before the picture.
    reach = 0.0
    for p in _each(sound, "packet=stream_index,pts_time,duration_time,pos,size", whole_file, info, workdir, check):
        at, length = p.get("pts_time"), p.get("duration_time", 0.0)
        reach = max(reach, ((at or 0.0) + length) * 1000)
        if p.get("stream_index") == info.sound_index:
            row.add(at, length, p.get("pos"), p.get("size"))

    unsaid = expected is None or promise.open or ("ogg" in formats and not _last_page_marked(source))
    if "mp3" in formats and expected and decoded_ms > expected + 2 * _slack(expected):
        unsaid = True  # recordings put one behind the other: the length is only that of the first
    if whole_file and expected and not promise.cut and reach >= expected - _slack(expected):
        expected = None
    if expected and decoded_ms < expected - _slack(expected):
        notices.add("media_incomplete", expected_ms=expected, decoded_ms=decoded_ms)
    elif promise.cut or ("ogg" in formats and _last_page_cut(source)):
        notices.add("media_incomplete", decoded_ms=decoded_ms)
    elif unsaid:
        notices.add("length_not_stated")  # nothing looks wrong, but nothing proves that the end is there

    gaps = row.gaps + (row.skips if bare else [])
    if "avi" in formats:
        gaps += [[at, at] for at in _avi_breaks(source)]
    if promise.stopped:
        gaps.append([decoded_ms, max(expected or 0, decoded_ms)])
    if complaints:
        rate = info.sample_rate or 48_000
        frames = _Row(_HOLE_MS, row.begin)
        for f in _each(sound, "frame=pts_time,nb_samples,pkt_pos,pkt_size", False, info, workdir, check):
            frames.add(f.get("pts_time"), f.get("nb_samples", 0.0) / rate, f.get("pkt_pos"), f.get("pkt_size"))
        gaps += frames.gaps + (frames.skips if bare else [])
    if gaps:
        notices.add("media_damaged", gaps=_merged(gaps))
    elif complaints:
        notices.add("media_damaged")
    if sound is not source:
        sound.unlink()


def _slack(expected: int) -> int:
    return max(500, expected // 5000)
