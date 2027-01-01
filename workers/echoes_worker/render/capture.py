"""What the recording device reported about interruptions (contract section 29). It says so itself: nobody measured it."""

from __future__ import annotations

from collections import defaultdict

from .show import clock, duration

SILENT = "microphone_muted"  # this stretch is in the file, as silence; every other one is not in the file
_MOST = 12  # stretches named at the top
_MOST_HERE = 5  # stretches named between two passages
_NEAR_MS = 500  # the times of words are not better than this

_WHY: dict[str, tuple[str, str]] = {
    "microphone_lost": ("the microphone was lost", "mikrofon terputus"),
    "recorder_stopped": ("the recorder stopped", "perakam terhenti"),
    "recorder_error": ("the recorder had an error", "perakam mengalami ralat"),
    "storage_failed": ("the recording could not be stored", "rakaman tidak dapat disimpan"),
    "storing_behind": ("the device could not keep up with the sound", "peranti tidak sempat memproses bunyi"),
    "crashed": ("the app or the device crashed", "aplikasi atau peranti ranap"),
    "device_asleep": ("the device went to sleep", "peranti memasuki mod tidur"),
    "power_lost": ("the device lost power", "peranti kehabisan atau terputus kuasa"),
    SILENT: ("the microphone was muted", "mikrofon dibisukan"),
    "unknown": ("the device does not know why", "peranti tidak mengetahui sebabnya"),
    "other": ("the device gave a reason that this export does not know", "peranti memberi sebab yang tidak dikenali eksport ini"),
}

_SAYS: dict[str, tuple[str, str]] = {
    "title": ("What the recording device reported", "Laporan peranti rakaman"),
    "lead": (
        "The device that made the recording reported this. Echoes did not measure it and cannot check it.",
        "Peranti yang membuat rakaman melaporkan perkara ini. Echoes tidak mengukurnya dan tidak dapat menyemaknya.",
    ),
    "started": ("Started, by the clock of the device", "Bermula, mengikut jam peranti"),
    "ended": ("Ended, by the clock of the device", "Tamat, mengikut jam peranti"),
    "how": ("How it ended", "Cara ia tamat"),
    "person": ("A person ended it.", "Dihentikan oleh seseorang."),
    "itself": ("It ended by itself: {why}.", "Terhenti sendiri: {why}."),
    "paused": ("Paused by a person", "Dijeda oleh seseorang"),
    "paused_row": ("Together: {length}. This is not missing sound.", "Jumlah: {length}. Ini bukan bunyi yang hilang."),
    "missing": ("Missing from the file", "Tiada dalam fail"),
    "silent": ("In the file as silence", "Senyap dalam fail"),
    "none": ("The device reports nothing missing.", "Peranti melaporkan tiada bahagian yang hilang."),
    # A device notices late that sound is missing, and cannot tell one hole from many short ones (contract section 37).
    "about": ("about {length}", "kira-kira {length}"),
    "noticed": ("Places where this was noticed: {count}. Together: {length}.", "Tempat ia dikesan: {count}. Jumlah: {length}."),
    "spread": (
        "it can be missing in short pieces, spread over the time before",
        "ia mungkin hilang sedikit demi sedikit dalam tempoh sebelum itu",
    ),
    "spread_from": (
        "it can be missing in short pieces, spread between {start} and here",
        "ia mungkin hilang sedikit demi sedikit antara {start} dan tempat ini",
    ),
    "parts": ("Parts: {count}. Together: {length}.", "Bahagian: {count}. Jumlah: {length}."),
    "together_but": (
        "{length}, without {count} whose length is not known",
        "{length}, tidak termasuk {count} yang panjangnya tidak diketahui",
    ),
    "unknown_length": ("an unknown length", "tempoh yang tidak diketahui"),
    "no_length": ("length not known", "panjang tidak diketahui"),
    "total": ("Total in the report", "Jumlah dalam laporan"),
    "total_differs": (
        "{total}. This does not agree with the list, which covers {length}.",
        "{total}. Ini tidak sepadan dengan senarai, yang meliputi {length}.",
    ),
    "total_open": (
        "{total}. The list cannot confirm this: the length of {count} is not known.",
        "{total}. Senarai tidak dapat mengesahkannya: panjang {count} tidak diketahui.",
    ),
    "at": ("At {at} in the file", "Pada {at} dalam fail"),
    "before_file": ("{length} before the beginning of the file", "{length} sebelum permulaan fail"),
    "behind_file": ("{length} after the end of the file", "{length} selepas penghujung fail"),
    "gone_out": (
        "Device report: {length} of sound missing ({why}); the place it gives is {place}",
        "Laporan peranti: bunyi {length} tiada ({why}); tempat yang diberikan ialah {place}",
    ),
    "silent_out": (
        "Device report: silence for {length} ({why}); the place it gives is {place}",
        "Laporan peranti: senyap selama {length} ({why}); tempat yang diberikan ialah {place}",
    ),
    "more_out": (
        "Device report: {count} more places outside the file, missing or silent, together {length}",
        "Laporan peranti: {count} tempat lagi di luar fail, tiada atau senyap, jumlah {length}",
    ),
    "gone_row": ("{length} missing, noticed here: {why}. {spread}.", "{length} tiada, dikesan di sini: {why}. {spread}."),
    "gone_row_out": ("{length} missing: {why}.", "{length} tiada: {why}."),
    "silent_row": ("{length} of silence: {why}.", "Senyap selama {length}: {why}."),
    "more": ("Not listed here", "Tidak disenaraikan di sini"),
    "more_row": (
        "{count} more, together {length}. The JSON export has all of them.",
        "{count} lagi, jumlah {length}. Eksport JSON mengandungi kesemuanya.",
    ),
    "gone_here": (
        "Device report: {length} of sound missing, noticed here ({why}); {spread}",
        "Laporan peranti: bunyi {length} tiada, dikesan di sini ({why}); {spread}",
    ),
    "silent_here": ("Device report: silence for {length} ({why})", "Laporan peranti: senyap selama {length} ({why})"),
    "more_here": (
        "Device report: {count} more places up to {at}, missing or silent, together {length}",
        "Laporan peranti: {count} tempat lagi hingga {at}, tiada atau senyap, jumlah {length}",
    ),
    "inside": ("; this is inside the passage above", "; tempat ini di dalam petikan di atas"),
}


def length(ms: int) -> str:
    return duration(ms) if ms >= 1000 else "< 1 s"


def _exact(ms: int) -> str:
    """To the second, also after an hour. Two lengths that are a second or more apart never read the same."""
    if 0 < ms < 1000:
        return "< 1 s"
    hours, minutes, seconds = abs(ms) // 3_600_000, abs(ms) // 60_000 % 60, abs(ms) // 1000 % 60
    text = (
        f"{hours} h {minutes:02d} min {seconds:02d} s"
        if hours
        else f"{minutes} min {seconds:02d} s"
        if minutes
        else f"{seconds} s"
    )
    return f"-{text}" if ms < 0 else text


def _took(stretch: dict) -> int | None:
    """None: it ends before it starts, so nobody can tell how long it was."""
    took = int(stretch["end_ms"]) - int(stretch["start_ms"])
    return took if took >= 0 else None


def _covered(some: list[dict]) -> int:
    """How long these stretches are together. Time that two of them name counts once."""
    total, reached = 0, None
    for start, end in sorted((int(m["start_ms"]), int(m["end_ms"])) for m in some if _took(m) is not None):
        begin = start if reached is None else max(start, reached)
        total += max(0, end - begin)
        reached = end if reached is None else max(end, reached)
    return total


class Capture:
    """The report of the device in one language. Without a report there is nothing to print."""

    def __init__(self, view) -> None:
        self.view, self._at = view, 1 if view.t.locale == "ms" else 0
        self.report: dict = view.item.get("capture") or {}
        self.missing = sorted(self.report.get("missing") or [], key=lambda m: int(m["at_ms"]))
        self._end = int(view.item.get("duration_ms") or 0)

    def _says(self, key: str, **values: object) -> str:
        return _SAYS[key][self._at].format(**values)

    def _why(self, stretch: dict) -> str:
        return _WHY.get(str(stretch.get("reason")), _WHY["other"])[self._at]

    def _length(self, stretch: dict) -> str:
        took = _took(stretch)
        if took is None:
            return self._says("unknown_length")
        return length(took) if stretch.get("reason") == SILENT or took < 1000 else self._says("about", length=length(took))

    def _spread(self, stretch: dict) -> str:
        """Since when it can have been lost: since the last place before it where the device noticed the same."""
        at = clock(stretch["at_ms"])
        before = [m for m in self.sorted_out()[0] if int(m["at_ms"]) < int(stretch["at_ms"]) and not self._outside(m)]
        start = clock(before[-1]["at_ms"]) if before else at
        return self._says("spread") if start == at else self._says("spread_from", start=start)

    def together(self, some: list[dict]) -> str:
        unknown = sum(_took(m) is None for m in some)
        if some and unknown == len(some):
            return self._says("no_length")
        covered = _covered(some)
        known = length(covered)
        if covered >= 1000 and any(m.get("reason") != SILENT for m in some):
            known = self._says("about", length=known)
        return self._says("together_but", length=known, count=f"{unknown:,}") if unknown else known

    def _sum(self, some: list[dict]) -> dict[str, object]:
        return {"count": f"{len(some):,}", "length": self.together(some)}

    def sorted_out(self) -> tuple[list[dict], list[dict]]:
        """What is not in the file, and what is in it as silence."""
        gone = [m for m in self.missing if m.get("reason") != SILENT]
        return gone, [m for m in self.missing if m.get("reason") == SILENT]

    def differs(self, total: object) -> str:
        """That the total in a report is another one than that of its own list. Nothing when they agree, to a second. The list
        covers a moment once, also when one stretch calls it missing and another one muted."""
        if total is None:
            return ""
        said, covered = int(total), _covered(self.missing)  # type: ignore[call-overload]
        if abs(said - covered) < 1000:
            return ""
        unknown = sum(_took(m) is None for m in self.missing)
        if unknown and said > covered:  # the rest may be in those
            return self._says("total_open", total=_exact(said), count=f"{unknown:,}")
        return self._says("total_differs", total=_exact(said), length=_exact(covered))

    def _outside(self, stretch: dict) -> str:
        """Words for a place that the file does not have, else nothing."""
        at = int(stretch["at_ms"])
        if at < 0:
            return self._says("before_file", length=length(-at))
        return self._says("behind_file", length=length(at - self._end)) if self._end and at - self._end >= 1000 else ""

    @property
    def title(self) -> str:
        return self._says("title")

    @property
    def lead(self) -> str:
        return self._says("lead")

    def rows(self) -> list[tuple[str, str]]:
        """Facts for the top of an export, none without a report."""
        r, moment = self.report, self.view.dates.moment
        if not r:
            return []
        how = self._says("person") if r.get("ended_by") == "person" else self._says("itself", why=self._why(r))
        out = [
            (self._says("started"), moment(r.get("started_at"))),
            (self._says("ended"), moment(r.get("ended_at"))),
            (self._says("how"), how),
        ]
        if paused := int(r.get("paused_ms") or 0):
            out.append((self._says("paused"), self._says("paused_row", length=length(paused))))
        gone, silent = self.sorted_out()
        out.append((self._says("missing"), self._says("noticed", **self._sum(gone)) if gone else self._says("none")))
        if silent:
            out.append((self._says("silent"), self._says("parts", **self._sum(silent))))
        for m in self.missing[:_MOST]:
            place = self._outside(m)
            row = "silent_row" if m.get("reason") == SILENT else "gone_row_out" if place else "gone_row"
            spread = self._spread(m)
            text = self._says(row, length=self._length(m), why=self._why(m), spread=spread[0].upper() + spread[1:])
            out.append(
                (place[0].upper() + place[1:] if place else self._says("at", at=clock(m["at_ms"])), text[0].upper() + text[1:])
            )
        if rest := self.missing[_MOST:]:
            out.append((self._says("more"), self._says("more_row", **self._sum(rest))))
        if differs := self.differs(r.get("missing_ms")):
            out.append((self._says("total"), differs))
        return out

    def _here(self, some: list[dict]) -> list[tuple[int, str]]:
        """Lines for stretches that stand at one place of the text: the first ones, and how many more there are. Those that the
        report places outside the file say so."""
        out = []
        for places in ("here", "out"):
            these = [m for m in some if bool(self._outside(m)) == (places == "out")]
            for m in these[:_MOST_HERE]:
                line = f"{'silent' if m.get('reason') == SILENT else 'gone'}_{places}"
                text = self._says(line, length=self._length(m), why=self._why(m), place=self._outside(m), spread=self._spread(m))
                out.append((int(m["at_ms"]), text))
            if rest := these[_MOST_HERE:]:
                text = self._says(f"more_{places}", at=clock(rest[-1]["at_ms"]), **self._sum(rest))
                out.append((int(rest[0]["at_ms"]), text))
        return out

    def lines(self) -> dict[int, list[tuple[str, str]]]:
        """Time and text of the lines that stand before each passage of a transcript, by its number. Those at the end have the
        number after the last one."""
        segments = self.view.segments
        found: dict[int, list[dict]] = defaultdict(list)
        for m in self.missing:
            at = int(m["at_ms"])
            later = (n for n, s in enumerate(segments) if s.get("start_ms") is not None and s["start_ms"] >= at - _NEAR_MS)
            found[next(later, len(segments))].append(m)
        out = {}
        for n, some in found.items():
            end = (segments[n - 1].get("end_ms") if n else None) or 0
            inside = lambda at: self._says("inside") if at >= 0 and at + _NEAR_MS < end else ""  # noqa: B023, E731
            stamp = lambda at: "–" if self._outside({"at_ms": at}) else clock(at)  # noqa: E731
            out[n] = [(stamp(at), text + inside(at)) for at, text in self._here(some)]
        return out

    def beside(self, cues: list[tuple[int, int]]) -> dict[int, list[tuple[int, str]]]:
        """The same for subtitles, with the time in the file: by the number of the first cue that does not begin earlier."""
        found: dict[int, list[dict]] = defaultdict(list)
        for m in self.missing:
            found[next((n for n, (start, _) in enumerate(cues) if start >= int(m["at_ms"])), len(cues))].append(m)
        return {n: [(max(at, 0), text) for at, text in self._here(some)] for n, some in found.items()}
