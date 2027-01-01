"""Translation in batches. Every segment comes back exactly once, or the job fails; none is dropped quietly."""

from __future__ import annotations

import re
from collections.abc import Callable
from dataclasses import dataclass, field
from itertools import groupby, pairwise

from ..documents.markers import has_markers, intact, strip
from ..documents.rules import translatable
from ..documents.tables import BAR, cells_of, escaped, plain
from ..errors import JobError
from ..figures import numbers_differ as _numbers_differ
from ..job import Job
from ..log import log
from ..numbers import figures, folded
from ..speech.words import join

BATCH_SEGMENTS = 40
BATCH_CHARS = 5000
CONTEXT_SEGMENTS = 4
CONTEXT_CHARS = 400
_UNUSABLE = ("model_output_invalid", "model_error")
_ROUNDS = (40, 10, 1, 1)  # segments per call: first try, then smaller and smaller repeats


@dataclass
class Line:
    """`marked` says that the text holds formatting markers which must come back."""

    text: str
    marked: bool = False
    disputed: list[str] = field(default_factory=list)  # words of it of which there is another reading


def disputed(segment: dict) -> list[str]:
    """The words of a segment whose reading is in dispute, as the API lists them, or taken from its words."""
    listed = segment.get("disputed")
    if isinstance(listed, list):
        return [str(text) for text in listed if text]
    runs = groupby(segment.get("words") or [], key=lambda w: bool(w.get("d")))
    return [join([w["t"] for w in run]) for marked, run in runs if marked]


@dataclass
class Done:
    text: str
    call: str | None
    markers_lost: bool = False


_BETWEEN_COLUMNS = re.compile(r"\t+| {2,}")


def _in_order(text: str, row: bool) -> tuple[list[str], bool]:
    """The amounts of a text, in a row all its numbers, one after the other, and whether two of them stand side by side, as in a
    row of an account."""
    text = folded(text)
    some = [one for one in figures(text) if one.kind == "number" and (row or one.money or "." in text[one.start : one.end])]
    return [one.value for one in some], any(not text[a.end : b.start].strip() for a, b in pairwise(some))


def _side_by_side(source: str, translated: str) -> bool:
    """Whether two numbers with nothing but a tab or a wide gap between them, such as a debit and a credit, changed places."""
    source, translated = folded(source), folded(translated)
    some = [one for one in figures(source) if one.kind == "number"]
    order = [one.value for one in figures(translated) if one.kind == "number"]
    return any(
        a.value != b.value and order.count(a.value) == order.count(b.value) == 1 and order.index(a.value) > order.index(b.value)
        for a, b in pairwise(some)
        if _BETWEEN_COLUMNS.fullmatch(source[a.end : b.start])
    )


def numbers_differ(source: str, translated: str, language: str | None = None) -> bool:
    """Whether a translation has other numbers than its source. Also words that made the model do something else than translate
    mostly show here. A number can be written in words, so this is a place to look at and not a fault. In the row of a table
    each cell is compared with its own, so that an amount cannot move to another column."""
    ours, theirs = cells_of(source), cells_of(translated)
    if len(ours) > 1 and len(ours) == len(theirs):
        return any(_numbers_differ(strip(plain(a)), strip(plain(b)), language) for a, b in zip(ours, theirs, strict=True))
    if _side_by_side(strip(source), strip(translated)):
        return True
    row = len(ours) > 1 or len(_BETWEEN_COLUMNS.split(source.strip())) > 2
    (one, beside), (other, _) = _in_order(strip(source), row), _in_order(strip(translated), row)
    if (row or beside) and one != other and sorted(one) == sorted(other):  # which amount comes first says what it is
        return True
    return _numbers_differ(strip(source), strip(translated), language)


def _batches(wanted: list[int], lines: list[Line], most: int) -> list[list[int]]:
    out: list[list[int]] = []
    size = 0
    for index in wanted:
        length = len(lines[index].text)
        if not out or len(out[-1]) >= most or size + length > BATCH_CHARS:
            out.append([])
            size = 0
        out[-1].append(index)
        size += length
    return out


def _read(answer: dict, batch: list[int]) -> dict[int, str]:
    """Match answers to segments strictly by id. An unknown, empty or doubled id counts as missing."""
    names = {f"s{n}": index for n, index in enumerate(batch, 1)}
    found: dict[int, str] = {}
    doubled: set[int] = set()
    entries = (answer.get("output") or {}).get("segments")
    for entry in entries if isinstance(entries, list) else []:
        if not isinstance(entry, dict):
            continue
        index = names.get(str(entry.get("id")))
        text = entry.get("text")
        if index is None or not isinstance(text, str) or not text.strip():
            continue
        if index in found and found[index] != text.strip():
            doubled.add(index)
        found[index] = text.strip()
    return {i: t for i, t in found.items() if i not in doubled}


def translate(job: Job, lines: list[Line], target: str, source: str | None, progress: Callable[[float], None]) -> list[Done]:
    done: dict[int, Done] = {}
    spare: dict[int, Done] = {}  # good text whose markers were damaged, used if no repeat does better
    for index, line in enumerate(lines):
        if not translatable(strip(line.text) if line.marked else line.text):
            done[index] = Done(line.text, None)
    missing = [i for i in range(len(lines)) if i not in done]
    refused: JobError | None = None
    for number, most in enumerate(_ROUNDS):
        if not missing:
            break
        if number:
            log("warn", "translate.repeat", job_id=job.id, round=number, missing=len(missing))
        for batch in _batches(missing, lines, most):
            before = [strip(lines[i].text)[-CONTEXT_CHARS:] for i in range(max(0, batch[0] - CONTEXT_SEGMENTS), batch[0])]
            payload: dict = {
                "target_language": target,
                "before": before,
                "segments": [
                    {"id": f"s{n}", "text": lines[i].text} | ({"disputed": lines[i].disputed} if lines[i].disputed else {})
                    for n, i in enumerate(batch, 1)
                ],
            }
            if source:
                payload["source_language"] = source
            try:
                answer = job.api.generate("translate", payload, model_tries=1)
            except JobError as exc:
                # The API refuses an answer that lacks a segment as a whole. Smaller batches find the one at fault.
                if exc.code not in _UNUSABLE:
                    raise
                refused = exc
                continue
            call = answer.get("model_call_id")
            for index, text in _read(answer, batch).items():
                if lines[index].marked and not intact(lines[index].text, text):
                    spare[index] = Done(strip(text), call, markers_lost=True)
                    continue
                if not lines[index].marked and has_markers(text) and not has_markers(lines[index].text):
                    text = strip(text)
                done[index] = Done(text, call)
            progress(len(done.keys() | spare.keys()) / len(lines))
        missing = [i for i in missing if i not in done]
    for index in list(missing):
        if index in spare:
            done[index] = spare[index]
            missing.remove(index)
    if refused and len(missing) == len(lines):
        raise refused  # nothing worked at all, so say why
    if missing:
        raise JobError(
            "translation_incomplete",
            f"The model left out {len(missing)} of {len(lines)} segments even after repeats. Nothing was saved.",
            retryable=True,
        )
    return [done[i] for i in range(len(lines))]


def translate_rows(
    job: Job, lines: list[Line], target: str, source: str | None, progress: Callable[[float], None]
) -> list[Done]:
    """Like `translate`, but the cells of a row are sent one by one, and put back between the same bars."""
    rows = [cells_of(line.text) for line in lines]
    parts: list[Line] = []
    for line, cells in zip(lines, rows, strict=True):
        if len(cells) < 2:
            parts.append(line)
            continue
        words = [plain(cell) for cell in cells]
        parts += [Line(cell, disputed=[text for text in line.disputed if text in cell]) for cell in words]
    done = iter(translate(job, parts, target, source, progress))
    out = []
    for cells in rows:
        if len(cells) < 2:
            out.append(next(done))
            continue
        mine = [next(done) for _ in cells]
        text = BAR.join(escaped(" ".join(one.text.split())) for one in mine).strip()
        out.append(Done(text, next((one.call for one in reversed(mine) if one.call), None)))
    return out


def translate_job(job: Job) -> dict:
    context = job.context
    segments = context["segments"]
    job.at("translating", 0.02)
    out = translate_rows(
        job,
        [Line(s["text"], disputed=disputed(s)) for s in segments],
        context["target_language"],
        context.get("source_language"),
        job.within("translating", 0.02, 0.98),
    )
    pairs = list(zip(segments, out, strict=True))
    return {
        "segments": [{"segment_id": s["id"], "text": d.text, "model_call_id": d.call} for s, d in pairs],
        "numbers_differ": [s["id"] for s, d in pairs if numbers_differ(s["text"], d.text, context["target_language"])],
    }
