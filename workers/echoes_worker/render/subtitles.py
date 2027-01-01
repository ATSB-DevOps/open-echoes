"""SRT and WebVTT."""

from __future__ import annotations

from dataclasses import dataclass, field

from ..documents.textfiles import NOTICE_MS, wrap_cue
from ..speech.words import join, tokens
from .alerts import alerts
from .common import RUN, View, escaped, in_line, legend, marks, one_line, other, own_word

MAX_MS = 7000
MAX_CHARS = 84
_SHOWN_MS = 5000


def _timed(segment: dict, text: str, view: View | None = None) -> list[tuple[str, int, int]]:
    """Words with times. Without real word times the words are spread evenly over the segment. With `view` the other reading of
    words in dispute stands behind them."""
    words = segment.get("words") or []
    rough = "no_timing" in (segment.get("flags") or [])
    if words and not rough and join([w["t"] for w in words]) == text:
        out = [(w["t"], int(w["s"]), int(w["e"])) for w in words]
        said = ""
        for at, word in enumerate(words):
            starts = view and word.get("alt") is not None
            goes_on = bool(said) and bool(word.get("alt_span"))
            said = other(view, word) if view and starts else said if goes_on else ""
            text = own_word(word) if view else word["t"]
            if not said:
                out[at] = (text, *out[at][1:])
                continue
            more = at + 1 < len(words) and bool(words[at + 1].get("alt_span"))
            front, behind = RUN[0] if starts and more else "", "" if more else RUN[1] + f" {said}" if goes_on else f" {said}"
            out[at] = (f"{front}{text}{behind}", *out[at][1:])
        return out
    start, end = int(segment["start_ms"]), int(segment.get("end_ms") or segment["start_ms"])
    pieces = tokens(in_line(view, segment) if view else text)
    total = sum(len(p) for p in pieces) or 1
    out, at = [], 0
    for piece in pieces:
        a = start + (end - start) * at // total
        at += len(piece)
        out.append((piece, a, start + (end - start) * at // total))
    return out


def cues(segment: dict, text: str, view: View | None = None) -> list[tuple[int, int, str]]:
    out: list[tuple[int, int, str]] = []
    now: list[tuple[str, int, int]] = []

    def close() -> None:
        if now:
            start = now[0][1]
            out.append((start, max(now[-1][2], start + 1), join([w[0] for w in now])))
            now.clear()

    for word in _timed(segment, text, view):
        if now and (word[2] - now[0][1] > MAX_MS or len(join([w[0] for w in [*now, word]])) > MAX_CHARS):
            close()
        now.append(word)
    close()
    return out


def _stamp(ms: int, mark: str) -> str:
    return f"{ms // 3_600_000:02d}:{ms // 60_000 % 60:02d}:{ms // 1000 % 60:02d}{mark}{ms % 1000:03d}"


@dataclass
class Cue:
    start: int
    end: int
    speaker: str | None  # None: words of Echoes
    words: str
    above: list[str] = field(default_factory=list)
    below: list[str] = field(default_factory=list)


def _with_gaps(view: View, cues: list[Cue]) -> list[Cue]:
    """The cues with what the device reported as missing. No time of a cue with words changes: a line has a cue of its own only
    where there is room, else it stands in the cue at that place or in the nearest one."""
    out: list[Cue] = []
    lines = view.capture.beside([(c.start, c.end) for c in cues])
    limit = int(view.item.get("duration_ms") or 0)
    for n in range(len(cues) + 1):
        after = cues[n] if n < len(cues) else None
        behind = max((c.end for c in cues[:n]), default=0)
        own: list[tuple[int, str]] = []
        for at, text in lines.get(n, []):
            line = wrap_cue(f"[{text}]")
            inside = next((c for c in reversed(cues[:n]) if c.start < at < c.end), None)
            if inside:
                inside.below.append(line)
            else:
                own.append((at, line))
        while own:
            first = max(own[0][0], behind)
            here = [line for at, line in own if at < first + NOTICE_MS]  # too close to be shown one after the other
            own = own[len(here) :]
            stop = own[0][0] if own else after.start if after else limit or first + _SHOWN_MS
            start, end = first, min(first + _SHOWN_MS, stop)
            if not after and not own and end - start < NOTICE_MS:  # at the very end, after which a player shows nothing
                start = max(behind, end - _SHOWN_MS)
            if end - start >= NOTICE_MS:
                out.append(Cue(start, end, None, "\n".join(here)))
                behind = end
            elif after:
                after.above += here
            elif cues:
                cues[-1].below += here
            else:
                out.append(Cue(first, first + _SHOWN_MS, None, "\n".join(here)))
        if after:
            out.append(after)
    return out


def _unseen(view: View, translated: bool) -> int:
    """Passages with a mark that has no place in subtitles. Another reading stands in the line, unless this is a translation."""
    count = 0
    for segment in view.segments:
        keys = {key for group in marks(view, segment) for key in group} - {"edited"}
        if not translated and any(w.get("alt") is not None for w in segment.get("words") or []):
            keys -= {"differs", "differs_document"}
        count += bool(keys)
    return count


def _head(view: View, rendition: dict) -> tuple[list[str], str]:
    """What the other exports say at the top: in full, for the notes of a VTT file, and what fits on the picture."""
    t, warnings = view.t, alerts(view)
    short = []
    if view.log_check()[1]:
        short.append(t("log_failed"))
    if view.contradiction():
        short.append(t("contradiction"))
    if warnings:
        short.append(t("subtitle_warnings", count=len(warnings)))
    if unseen := _unseen(view, bool(rendition)):
        short.append(t("subtitle_marks", count=unseen))
    notice = [text] if (text := view.notice(rendition)) else []
    full = [*view.cautions(), *(f"{w['text']} {w['answer']}" for w in warnings), *short[len(short) - bool(unseen) :], *notice]
    return full, " ".join([*short, *notice])


def render(view: View, kind: str) -> str:
    rendition = view.c.get("rendition") or {}
    translated = {s["segment_id"]: s for s in rendition.get("segments") or []}
    corrected = all(s.get("edited") for s in translated.values())  # then the notice says so of all of them
    said: list[Cue] = []
    for segment in view.segments:
        if segment.get("start_ms") is None:
            continue
        line = translated.get(segment["id"]) or {}
        text = escaped(line.get("text") or "") if rendition else segment["text"]
        name = one_line(view.speaker(segment))
        signs = [f"[{view.t(key)}]" for key in view.line_marks(line) if key != "edited" or not corrected] if text else []
        made = cues(segment, text, None if rendition else view)
        for n, (start, end, words) in enumerate(made, 1):
            shown = " ".join([words, *(signs if n == len(made) else [])])
            said.append(Cue(start, end, name, wrap_cue(shown.replace("-->", "->"))))
    blocks = ["WEBVTT"] if kind == "vtt" else []
    full, notice = _head(view, rendition)
    if notice:
        # Subtitles have no first page, so the notice is shown before the first words are, or above them when they come at once.
        end = min([int(s["start_ms"]) for s in view.segments if s.get("start_ms") is not None] + [5000])
        if kind == "vtt":
            blocks += [f"NOTE {one_line(text).replace('-->', '->')}" for text in full]
        if end < NOTICE_MS and said:
            said[0].above.append(wrap_cue(notice))
        else:
            said.insert(0, Cue(0, end if end >= NOTICE_MS else _SHOWN_MS, None, wrap_cue(notice)))
    report = view.capture.rows()
    if kind == "vtt":
        means = [] if rendition else [m for m in legend(view, plain=True) if "…" in m[0]]
        if means or view.has_signs or view.capture.missing:
            means.append(("[ ] ‹ ›", view.t("legend_own_signs")))
        blocks += [f"NOTE {mark}: {meaning}" for mark, meaning in means]
        if view.spoken:
            blocks.append(f"NOTE {view.t('legend_voice')}")
        if report:
            lines = [f"{view.capture.title}. {view.capture.lead}", *(f"{name}: {text}" for name, text in report)]
            blocks.append("\n".join(["NOTE", *lines]))
    speaker: str | None = None
    for number, cue in enumerate(_with_gaps(view, said), 1):
        words, stamps = cue.words, f"{_stamp(cue.start, '.')} --> {_stamp(cue.end, '.')}"
        whole = lambda words: "\n".join([*cue.above, words, *cue.below])  # noqa: B023, E731
        if kind == "vtt":
            safe = lambda text: text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")  # noqa: E731
            words = safe(words)
            if cue.speaker:
                words = f"<v {cue.speaker.replace('>', '').replace('&', '&amp;')}>{words}" + "</v>" * bool(cue.below)
            cue.above, cue.below = [*map(safe, cue.above)], [*map(safe, cue.below)]
            blocks.append(f"{stamps}\n{whole(words)}")
        else:
            if cue.speaker and cue.speaker != speaker:
                words = f"[{escaped(cue.speaker)}] {words}"
            blocks.append(f"{number}\n{stamps.replace('.', ',')}\n{whole(words)}")
        speaker = cue.speaker if cue.speaker is not None else speaker
    return "\n\n".join(blocks) + "\n"
