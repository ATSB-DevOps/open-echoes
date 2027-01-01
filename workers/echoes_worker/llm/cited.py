"""Summary, facts and statement drafts. Every point must name segments that exist; a point that cannot is thrown away."""

from __future__ import annotations

import re
import unicodedata
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass, field

from ..errors import JobError
from ..job import Job
from ..log import log
from ..render.show import place
from ..speech.words import units
from .links import Links
from .translate import disputed

WINDOW_CHARS = 120_000
NOBODY = "not known"  # what the model is told when a segment has no speaker and others have
_MOST_ASKED = 40
_ASK = {
    "en": (
        "{at}: who said {text}?",
        "The recording does not show clearly who said this. Listen to it before it stands in the statement.",
    ),
    "ms": (
        "{at}: siapa yang berkata {text}?",
        "Rakaman tidak menunjukkan dengan jelas siapa yang berkata begini. Dengar sebelum ia dimasukkan ke dalam pernyataan.",
    ),
}
_CUT = {"en": "(shortened)", "ms": "(dipendekkan)"}
_LONGEST = 160
_ASK_MORE = {
    "en": "Who said the words in {count} more places where the transcript does not name a speaker?",
    "ms": "Siapa yang berkata di {count} tempat lagi yang tiada nama penutur dalam transkrip?",
}
_TRIES = 2
_ENOUGH_WORDS = 20  # a text of so many words has something to sum up or to write down
_ENOUGH_IN_A_PART = 200  # the end of a long text can be small talk
_JOINERS = "\N{ZERO WIDTH NON-JOINER}\N{ZERO WIDTH JOINER}"  # Tamil and Malayalam are written with them


@dataclass
class Checked:
    good: list[dict] = field(default_factory=list)
    rejected: int = 0  # points without one real citation, or without text
    invented: int = 0  # citations of segments that do not exist

    @property
    def faults(self) -> int:
        return self.rejected + self.invented


def check(points: object, names: dict[str, str], complete: Callable[[dict], dict | None]) -> Checked:
    """Keep points whose citations are real. `complete` returns the cleaned point or None when a part is missing."""
    out = Checked()
    for point in points if isinstance(points, list) else []:
        clean = complete(point) if isinstance(point, dict) else None
        cited = point.get("segment_ids") if isinstance(point, dict) else None
        cited = [str(c) for c in cited] if isinstance(cited, list) else []
        real = list(dict.fromkeys(names[c] for c in cited if c in names))
        out.invented += sum(1 for c in cited if c not in names)
        if clean is None or not real:
            out.rejected += 1
            continue
        out.good.append({**clean, "segment_ids": real})
    return out


def _unnamed(segments: list[dict]) -> list[dict]:
    """The segments of which nobody knows the speaker, in a recording that names the others."""
    if not any(s.get("speaker") for s in segments):
        return []
    return [s for s in segments if not s.get("speaker") and s["text"].strip()]


def _text(point: dict, *keys: str) -> dict | None:
    out = {}
    for key in keys:
        value = point.get(key)
        if not isinstance(value, str) or not value.strip():
            return None
        out[key] = value.strip()
    return out


def _windows(segments: list[dict]) -> list[list[dict]]:
    out: list[list[dict]] = [[]]
    size = 0
    for segment in segments:
        if not segment["text"].strip():
            continue
        if out[-1] and size + len(segment["text"]) > WINDOW_CHARS:
            out.append([])
            size = 0
        out[-1].append(segment)
        size += len(segment["text"]) + 20
    if not out[0]:
        raise JobError("nothing_to_read", "This item has no text to work with.")
    return out


class _Asker:
    def __init__(self, job: Job, purpose: str, stage: str, extra: dict):
        self.job, self.purpose, self.stage, self.extra = job, purpose, stage, extra
        self.calls: list[str] = []
        self.rejected = 0
        self.invented = 0
        self.enough = _ENOUGH_WORDS if len(_windows(job.context["segments"])) == 1 else _ENOUGH_IN_A_PART
        self.unnamed = {s["id"] for s in _unnamed(job.context["segments"])}

    def ask(
        self, segments: list[dict], key: str, complete: Callable[[dict], dict | None], may_be_empty: bool = False
    ) -> tuple[list[dict], dict]:
        """One window. A flawed or empty answer is asked for once more, and the better of the two is used. That there is nothing
        to say is believed when both answers say so, and only of a short text or where it is likely (`may_be_empty`)."""
        names = {f"s{n}": s["id"] for n, s in enumerate(segments, 1)}
        payload = {
            **self.extra,
            "segments": [
                {"id": f"s{n}", "speaker": NOBODY if s["id"] in self.unnamed else s.get("speaker"), "text": s["text"]}
                | ({"disputed": d} if (d := disputed(s)) else {})
                for n, s in enumerate(segments, 1)
            ],
        }
        best: tuple[Checked, dict, str] | None = None
        dropped = flawed = False
        for _ in range(_TRIES):
            answer = self.job.api.generate(self.purpose, payload)
            output = answer.get("output") if isinstance(answer.get("output"), dict) else {}
            checked = check(output.get(key), names, complete)
            dropped, flawed = dropped or bool(checked.faults), flawed or not isinstance(output.get(key), list)
            if best is None or (bool(checked.good), -checked.faults) > (bool(best[0].good), -best[0].faults):
                best = (checked, output, answer.get("model_call_id"))
            if checked.good and not checked.faults:
                break
            if checked.faults:
                log(
                    "warn",
                    "citations.invalid",
                    job_id=self.job.id,
                    purpose=self.purpose,
                    rejected=checked.rejected,
                    invented=checked.invented,
                )
        assert best is not None
        checked, output, call = best
        if dropped and not checked.good:
            raise JobError(
                "invalid_citations",
                "The model did not say where its points come from, so nothing was kept.",
                retryable=True,
            )
        if flawed and not checked.good:
            raise JobError("model_output_invalid", "The model gave an unusable answer.", retryable=True)
        asked = self.purpose == "extract" and isinstance(output.get("gaps"), list)  # nobody else asks for questions
        gaps = asked and any(isinstance(g, dict) for g in output["gaps"])
        content = sum(len(units(s["text"])) for s in segments) >= self.enough
        if content and not checked.good and not gaps and not may_be_empty:
            raise JobError("model_empty", "The model gave an empty answer to a text that says something.", retryable=True)
        self.rejected += checked.rejected
        self.invented += checked.invented
        self.calls.append(call)
        return checked.good, output

    def finish(self, output: dict) -> dict:
        """`rejected`: points that were dropped; `invented`: places they named that do not exist. The API takes an empty
        result only with its reason."""
        out = {**output, "model_call_ids": self.calls, "rejected": self.rejected, "invented": self.invented}
        if not (output["blocks"] if "blocks" in output else any(output.values())):
            out["empty_reason"] = "nothing_relevant"
        return out


def summary_job(job: Job) -> dict:
    job.at("summarising", 0.05)
    asker = _Asker(job, "summary", "summarising", {"language": job.context["language"]})
    windows = _windows(job.context["segments"])
    points: list[dict] = []
    for number, window in enumerate(windows, 1):
        points += asker.ask(window, "points", lambda p: _text(p, "text"))[0]
        job.at("summarising", 0.05 + 0.8 * number / len(windows))
    if len(windows) > 1 and points:
        # Shorten the partial summaries into one. Each new point inherits the citations of the points it is made of.
        partial = [{"id": str(n), "text": p["text"]} for n, p in enumerate(points)]
        merged, _ = asker.ask(partial, "points", lambda p: _text(p, "text"))
        points = [
            {
                "text": p["text"],
                "segment_ids": list(dict.fromkeys(s for n in p["segment_ids"] for s in points[int(n)]["segment_ids"])),
            }
            for p in merged
        ] or points
    return asker.finish({"points": points})


def extraction_job(job: Job) -> dict:
    job.at("summarising", 0.05)
    asker = _Asker(job, "extract", "summarising", {"language": job.context["language"]})
    windows = _windows(job.context["segments"])
    entities: dict[tuple[str, str], dict] = {}
    gaps: dict[str, dict] = {}
    for number, window in enumerate(windows, 1):
        found, output = asker.ask(window, "entities", lambda p: _text(p, "type", "text"), may_be_empty=True)
        for entity in found:
            key = (entity["type"].casefold(), " ".join(entity["text"].casefold().split()))
            known = entities.setdefault(key, {**entity, "segment_ids": []})
            known["segment_ids"] = list(dict.fromkeys(known["segment_ids"] + entity["segment_ids"]))
        for gap in output.get("gaps") if isinstance(output.get("gaps"), list) else []:
            clean = _text(gap, "question", "why") if isinstance(gap, dict) else None
            if clean:
                gaps.setdefault(clean["question"].casefold(), clean)
        job.at("summarising", 0.05 + 0.9 * number / len(windows))
    return asker.finish({"entities": list(entities.values()), "gaps": list(gaps.values())})


def _block(style: str) -> Callable[[dict], dict | None]:
    def complete(point: dict) -> dict | None:
        kind = point.get("type") if point.get("type") in ("qa", "para") else ("qa" if style == "qa" else "para")
        body = _text(point, "question", "answer") if kind == "qa" else _text(point, "text")
        return None if body is None else {"type": kind, **body}

    return complete


def _like_a_quote(char: str) -> bool:
    if char.isascii():
        return char in '"`'
    name = unicodedata.name(char, "")
    return char == "\N{ACUTE ACCENT}" or any(n in name for n in ("QUOTATION", "PRIME", "APOSTROPHE", "DITTO", "GERSHAYIM"))


def _quoted(text: str, language: str) -> str:
    """The words inside our quotation marks, in one line. Whatever looks like a quotation mark becomes an apostrophe, so that
    the words cannot end the quotation and go on in our name."""
    text = "".join(c for c in text if unicodedata.category(c) != "Cf" or c in _JOINERS)
    text = "".join("'" if _like_a_quote(c) else c for c in text)
    text = re.sub(rf"'(?:[\s{_JOINERS}]*')+", "'", " ".join(text.split()))
    if len(text) <= _LONGEST:
        return f'"{text}"'
    text = text[:_LONGEST]
    return f'"{text[: text.rfind(" ") if " " in text[_LONGEST // 2 :] else None].rstrip()} …" {_CUT[language]}'


def _who_said(segments: list[dict], language: str) -> list[dict]:
    """A question for the officer about each place without a speaker. The model may have written the words as an answer."""
    unnamed, language = _unnamed(segments), language if language in _ASK else "en"
    ask, why = _ASK[language]
    out: list[dict] = []
    asked: Counter[str] = Counter()
    for segment in unnamed[:_MOST_ASKED]:
        at = place(segment, language == "ms")
        asked[at] += 1
        if asked[at] > 1:  # two within one second
            at = f"{at} ({asked[at]})"
        out.append({"question": ask.format(at=at, text=_quoted(segment["text"], language)).lstrip(": "), "why": why})
    if len(unnamed) > _MOST_ASKED:
        out.append({"question": _ASK_MORE[language].format(count=len(unnamed) - _MOST_ASKED), "why": why})
    return out


def statement_job(job: Job) -> dict:
    job.at("drafting", 0.05)
    style = job.context.get("style", "qa")
    asker = _Asker(job, "statement_draft", "drafting", {"language": job.context["language"], "style": style})
    windows = _windows(job.context["segments"])
    blocks: list[dict] = []
    linked = 0
    for number, window in enumerate(windows, 1):
        links = Links(window, asker.unnamed)
        for block in asker.ask(window, "blocks", _block(style))[0]:
            more = links.missing(block)
            linked += len(more)
            blocks.append({**block, "segment_ids": [*block["segment_ids"], *more]})
        job.at("drafting", 0.05 + 0.9 * number / len(windows))
    if linked:
        log("info", "statement.links_added", job_id=job.id, count=linked)
    return asker.finish({"blocks": blocks, "gaps": _who_said(job.context["segments"], job.context["language"])})
