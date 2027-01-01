"""ingest_document, ingest_web and translate_file."""

from __future__ import annotations

import base64
import re
from collections.abc import Collection
from pathlib import Path

from ..errors import JobError
from ..job import Job
from ..llm.translate import Line, disputed, numbers_differ, translate, translate_rows
from ..matching import SequenceMatcher
from ..notices import Notices
from ..sandbox import run_op
from ..sandbox.made import read_made
from ..speech.held import Held
from ..speech.words import CHOICES, compared, join, together, tokens, units
from .changes import HIDDEN, clean, now_and_before, struck, versions
from .compared import finds
from .layer import ONLY_LAYER, compare
from .markers import filled, fits, repeats, strip, ticks_to_compare
from .ops import report_unread
from .pdf import clear
from .rules import translatable

_TYPED = re.compile(r"page\d+/(?:field|note)\d")
_FIXED = re.compile(r"(⟦\d+/⟧)")
# How the model writes words that are struck out: two tildes right before the first and right behind the last of them. Rows of
# tildes and tildes with spaces around them are decoration.
_CROSSED = re.compile(r"(?<!~)~~(?=[^\s~])((?:(?!~~).)*)(?<=[^\s~])~~(?!~)", re.S)
_TILDES = re.compile(r"(?<!~)~~(?!~)")
_NEAR = 0.7
_WHOLE = 1_000_000
_PAIRED = re.compile(r"⟦/?\d+⟧")
_MIME = {
    "docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "html": "text/html",
    "txt": "text/plain",
    "md": "text/markdown",
    "csv": "text/csv",
    "srt": "application/x-subrip",
    "vtt": "text/vtt",
}


class _Eyes:
    """Has a model read pictures, and remembers when it may not."""

    def __init__(self, job: Job, total: int):
        self.job, self.total, self.done = job, total, 0
        self.refused: JobError | None = None

    def read(self, image: dict, place: str) -> list[dict] | None:
        """One segment per block of text; None when the picture could not be read."""
        job = self.job
        try:
            if not image.get("path"):
                return None
            path = job.folder / Path(image["path"]).name
            # That AI is off is the same answer for every picture.
            if self.refused is not None and self.refused.code == "policy_denied":
                path.unlink(missing_ok=True)
                return None
            data = read_made(path, job.folder)
            path.unlink()
            return _blocks(job, data, image["mime"], place)
        except JobError as exc:
            if exc.retryable or exc.code == "result_refused":
                raise
            self.refused = exc
            return None
        finally:
            self.done += 1
            job.at("reading", 0.3 + 0.65 * self.done / self.total)


def _blocks(job: Job, data: bytes, mime: str, place: str) -> list[dict]:
    answer = job.api.generate("ocr", {"mime": mime, "image_base64": base64.b64encode(data).decode()})
    output = answer.get("output") or {}
    blocks = output.get("blocks")
    if not isinstance(blocks, list):
        raise JobError("model_output_invalid", "The model gave an unusable answer.", retryable=True)
    texts = [str(b.get("text") or "").strip() for b in blocks if isinstance(b, dict)]
    return [
        {
            "text": text,
            "locator": f"{place}/p{n}",
            "language": output.get("language"),
            "flags": [],
            "model_call_id": answer.get("model_call_id"),
        }
        for n, text in enumerate([t for t in texts if t], 1)
    ]


def _squeezed(text: str) -> str:
    return "".join(text.split()).casefold()


def _crossed(seen: list[dict], known: list[str]) -> list[dict]:
    """Blocks with struck-out words get `now`, their text without these words; `text` keeps all words, so that it can be compared.
    Where the page itself has the same tildes as text, they are part of it. A sign without its other half stays, and is marked."""
    there = _squeezed(" ".join(known))

    def mark(found: re.Match[str]) -> str:
        if _squeezed(found[0]) in there:
            return found[0]
        behind, before = found.string[found.end() :][:1], found.string[: found.start()][-1:]
        return struck(found[1]) + (" " if behind.isalnum() and not before.isalnum() else "")

    out = []
    for block in seen:
        text = _CROSSED.sub(mark, clean(block["text"]))
        now, before = now_and_before(text)
        if now != before:
            block = {**block, "text": before, "now": now}
        elif _TILDES.search(text) and _squeezed(text) not in there:
            block = {**block, "flags": [*block["flags"], "disagreement"]}
        out.append(block)
    return out


def _apart(segments: list[dict], notices: Notices) -> list[dict]:
    """Struck-out words of a picture beside what stands there now, as in every other file."""
    out = []
    for segment in segments:
        if "now" not in segment:
            out.append(segment)
            continue
        rest = {name: value for name, value in segment.items() if name not in ("now", "words")}
        for unit in versions(segment["locator"], segment["now"], "", segment["text"]):
            flags = list(dict.fromkeys([*segment["flags"], *unit.flags]))
            out.append({**rest, "text": unit.plain, "locator": unit.locator, "flags": flags, "words": unit.words})
    count = sum("now" in segment for segment in segments)
    if count:
        earlier = next((w["params"]["count"] for w in notices.list() if w["code"] == "struck_out"), 0)
        notices.add("struck_out", count=earlier + count)
    return out


def _other_reading(segment: dict) -> list[dict]:
    """What a copier read of a paragraph with struck-out words, as a line of its own: beside the words is no place for both. None
    when it only left out what is struck out."""
    said = " ".join(w["alt"] if "alt" in w else "" if w.get("alt_span") else w["t"] for w in segment.get("words") or [])
    if _told(said) in ("", _told(segment["now"]), _told(segment["text"])):
        return []
    words = [{"t": word, "s": None, "e": None, "d": True} for word in tokens(said)]
    text = join([w["t"] for w in words])
    return [{"text": text, "locator": segment["locator"], "flags": ["disagreement", ONLY_LAYER], "words": words}]


def _told(text: str) -> str:
    """The letters and digits of a text, one after the other, to see whether another text holds exactly the same. In a number the
    signs count that can change it, as they do between two speech models."""
    return together(compared(text.split()), letters=True)


def _without_numbers(text: str) -> list[str]:
    return [letters for word in units(text) if (letters := "".join(c for c in word if c.isalpha()))]


class _Page:
    """What a page has as text, for what a model read from its pictures. Each place of the page answers for one text of one
    picture only: when two pictures show RM500 and the page says it once, one of them stays."""

    def __init__(self, known: list[str]) -> None:
        self.known = known
        self.held = Held(known)
        self.told = {_told(text) for text in known}
        self.rows = [(units(text), _without_numbers(text)) for text in known]

    def find(self, seen: list[dict], over: list[int] | None = None, whole: bool = False) -> None:
        """Mark the blocks that the page has as text already, letter for letter: with "whole" a paragraph of it, else a part of
        one that is drawn over the picture ("over": their numbers; None: any can be)."""
        held, least = self.held if whole or over is None else self.held.part(self.known, over), _WHOLE if whole else 3
        for block in sorted(seen, key=lambda b: -len(b["text"])):
            # The page would say that struck-out words stand.
            if "now" not in block and not block.get("known") and held.take(block["text"], least=least):
                block["known"] = True

    def find_short(self, seen: list[dict], some: list[int]) -> None:
        """The same for one or two words, on the picture of a whole page, which shows all that the page says: the page has them as
        a part of a line. A sign of a choice says something that the page does not. `some`: the texts that can be seen."""
        held = self.held.part(self.known, some)
        for block in sorted(seen, key=lambda b: -len(b["text"])):
            free = "now" not in block and not block.get("known") and not any(c in CHOICES for c in block["text"])
            if free and held.take(block["text"]):
                block["known"] = True

    def rest(self, seen: list[dict]) -> list[dict]:
        """The other blocks. One that is nearly the same as a text of the page, or the same with another number, is marked: it can
        be a misreading, but also another line of the picture that says something similar."""
        out = []
        for block in seen:
            if block.pop("known", False):
                continue
            words, letters = units(block["text"]), _without_numbers(block["text"])
            near = len(letters) > 1 and any(letters == other for _, other in self.rows)
            if not near and len(words) > 2:
                near = any(SequenceMatcher(None, words, row, autojunk=False).ratio() >= _NEAR for row, _ in self.rows)
            again = "now" not in block and _told(block["text"]) in self.told  # the same once more is no other reading
            out.append({**block, "flags": [*block["flags"], "disagreement"]} if near and not again else block)
        return out


def _new_only(seen: list[dict], known: list[str], over: list[int] | None = None, shown: list[int] | None = None) -> list[dict]:
    """Blocks that a model read from the picture of a whole page, without those that the page has as text already. `shown`: the
    texts of a page that is no scan and that can be seen, by their numbers."""
    page = _Page(known)
    page.find(seen, over)
    page.find(seen, whole=True)
    if shown:
        page.find_short(seen, shown)
    return page.rest(seen)


def _sure(layer: list[dict], seen: list[dict]) -> list[dict]:
    """On a page whose text cannot be trusted: paragraphs in which nothing is in doubt and that the model did not read alike."""
    held = Held([s["text"] for s in seen if "now" not in s])
    # A paragraph with struck-out words can stand in the layer with them or without.
    changed = [[Held([s["text"]]), Held([s["now"]])] for s in seen if "now" in s]

    def read(text: str) -> bool:
        if held.take(text):
            return True
        for ways in changed:
            fits = next((way for way in ways if way.take(text)), None)
            if fits:
                ways[:] = [fits]
                return True
        return False

    kept = [s for s in layer if clear(s["text"]) and _told(s["text"]) and not read(s["text"])]
    out = []
    for number, segment in enumerate(kept, len(seen) + 1):
        page, box = segment["locator"].split("/")[0], segment["locator"].partition("@")[2]
        out.append({**segment, "locator": f"{page}/p{number}@{box}"})
    return out


def _compared(page: int, seen: list[dict], here: list[dict], hidden: set[str]) -> list[dict]:
    """A scanned page: what the model reads against what a copier left behind the picture. Text that was typed over it stays."""
    typed = [s for s in here if s["locator"] not in hidden]
    found = compare(_new_only(seen, [s["text"] for s in typed]), [s for s in here if s["locator"] in hidden], _told)
    read = [one for s in found for one in ([s, *_other_reading(s)] if "now" in s else [s])]
    out = []
    for number, segment in enumerate([*read, *(s for s in typed if not _TYPED.match(s["locator"]))], 1):
        box = segment["locator"].partition("@")[2]
        out.append({**segment, "locator": f"page{page}/p{number}" + (f"@{box}" if box else "")})
    return out + [s for s in typed if _TYPED.match(s["locator"])]


def _read_pages(eyes: _Eyes, segments: list[dict], images: list[dict], notices: Notices) -> list[dict]:
    """Add what a model reads from pictures of whole pages. It only takes the place of text that cannot be trusted."""
    for image in images:
        page = image["page"]
        here = [s for s in segments if _page(s) == page]
        layer = [s for s in here if not _TYPED.match(s["locator"])]
        typed = [s for s in here if _TYPED.match(s["locator"])]  # form fields are exact, whatever the page looks like
        if image.get("layer") and not image["doubtful"]:
            seen = eyes.read(image, f"page{page}")
            if seen:
                seen = _crossed(seen, [s["text"] for s in here])
                here = _compared(page, seen, here, set(image["layer"]))
                segments = [s for s in segments if _page(s) != page] + here
            else:
                notices.add("text_layer_from_scan", pages=[page])
            continue
        seen = eyes.read(image, f"page{page}/picture1" if layer and not image["doubtful"] else f"page{page}")
        if seen:
            seen = _crossed(seen, [s["text"] for s in here])
            if image["doubtful"]:
                here = seen + _sure(layer, seen) + typed
            else:
                shown = [n for n, s in enumerate(here) if HIDDEN not in s["flags"] and not s.get("words")]
                here = _new_only(seen, [s["text"] for s in here], shown=shown) + here
            segments = [s for s in segments if _page(s) != page] + here
        elif image["doubtful"]:
            notices.add("text_layer_unreliable", pages=[page])
            if image.get("layer"):
                notices.add("text_layer_from_scan", pages=[page])
        elif seen is None:
            notices.add("page_images_not_read", pages=[page])
    return sorted(segments, key=_page)


def _read_pictures(eyes: _Eyes, segments: list[dict], pictures: list[dict], kind: str, notices: Notices) -> list[dict]:
    """Add what a model reads from pictures inside a document, each at its place."""
    out = list(segments)
    unread = []
    read: list[tuple[dict, list[dict], _Page]] = []
    pages: dict[int | None, _Page] = {}
    for picture in pictures:
        seen = eyes.read(picture, picture["place"])
        if seen is None:
            unread.append(picture)
        beside = picture.get("beside") or []
        if beside and picture.get("page") not in pages:
            pages[picture.get("page")] = _Page(beside)
        page = pages[picture.get("page")] if beside else _Page([])
        read.append((picture, _crossed(seen or [], beside), page))
    for whole in (False, True):  # what is drawn over a picture belongs to this one before any other
        for picture, seen, page in read:
            page.find(seen, picture.get("over"), whole)
    read.sort(key=lambda r: r[0]["at"])
    for picture, seen, page in reversed(read):  # from the end, so that places stay true
        out[picture["at"] : picture["at"]] = page.rest(seen)
    report_unread(notices, unread, kind)
    return out


def _page(segment: dict) -> int:
    locator = segment["locator"]
    return int(locator[4:].split("/")[0]) if locator.startswith("page") else 0


def _extract(job: Job, source: Path) -> tuple[list[dict], Notices]:
    item = job.context["item"]
    found = run_op(
        "documents.ops.extract",
        workdir=job.folder,
        timeout=600,
        check=job.check,
        path=str(source.resolve()),
        filename=item.get("filename") or "",
        mime=item.get("mime") or "",
        folder=str(job.folder.resolve()),
    )
    segments = [{"flags": [], **s} for s in found["segments"]]
    notices = Notices(found["warnings"])
    images, pictures = found.get("images") or [], found.get("pictures") or []
    if images or pictures:
        eyes = _Eyes(job, len(images) + len(pictures))
        segments = _read_pictures(eyes, segments, pictures, found["kind"], notices)
        segments = _apart(_read_pages(eyes, segments, images, notices), notices)
        if eyes.refused is not None and not segments:
            raise eyes.refused
        if not segments and any(i.get("path") or i.get("nonblank") for i in images + pictures):
            notices.add("no_words_found")
        segments = _opposed(segments)
    return segments, notices


def _opposed(segments: list[dict]) -> list[dict]:
    """Marks lines that say the same with another sign of a choice, when a model read one of them from a picture."""
    alike: dict[tuple[int, str], list[int]] = {}
    for n, segment in enumerate(segments):
        words = _told("".join(c for c in segment["text"] if c not in CHOICES))
        if words:
            alike.setdefault((_page(segment), words), []).append(n)
    out = list(segments)
    for some in alike.values():
        ways = {"".join(CHOICES.get(c, "") for c in segments[n]["text"]) for n in some}
        if len(ways) > 1 and any(segments[n].get("model_call_id") for n in some):
            for n in some:
                out[n] = {**out[n], "flags": list(dict.fromkeys([*out[n]["flags"], "disagreement"]))}
    return out


def ingest_document(job: Job) -> dict:
    job.at("reading", 0.05)
    item = job.context["item"]
    source = job.api.download(job.context["source_blob_id"], job.folder / "source", item.get("sha256"))
    segments, notices = _extract(job, source)
    if not segments and not any(w["code"] == "no_words_found" for w in notices.list()):
        raise JobError("no_text", "No text was found in this file.")
    return {"segments": segments, "warnings": notices.list()}


def ingest_web(job: Job) -> dict:
    job.at("reading", 0.05)
    context = job.context
    source = job.api.download(context["source_blob_id"], job.folder / "source", context["item"].get("sha256"))
    args = {"path": str(source.resolve())}
    name = str(context.get("url") or "").split("?")[0].split("#")[0].rsplit("/", 1)[-1]
    kind = run_op(
        "documents.guard.sniff", workdir=job.folder, check=job.check, filename=name,
        mime=context.get("content_type") or "", **args,
    )["kind"]  # fmt: skip
    if kind != "html":
        # The address led to a file, for example a PDF.
        context["item"] = {**context["item"], "filename": name, "mime": context.get("content_type") or ""}
        segments, notices = _extract(job, source)
        title = None
    else:
        found = run_op("documents.ops.web", workdir=job.folder, check=job.check, url=context.get("url") or "", **args)
        segments = [{"flags": [], **s} for s in found["segments"]]
        title, notices = found["title"], Notices(found["warnings"])
        if not segments:
            context["item"] = {**context["item"], "filename": "page.html", "mime": "text/html"}
            segments, extra = _extract(job, source)
            notices.extend(extra.list())
    if not segments and not any(w["code"] == "no_words_found" for w in notices.list()):
        raise JobError("no_text", "No readable text was found on this page.")
    return {"title": title, "segments": segments, "warnings": notices.list()}


def _tell(notices: Notices, code: str, known: list[str], some: Collection[str]) -> None:
    """A warning that names lines of the source by their number."""
    if some:
        notices.add(code, count=len(some), lines=[n for n, locator in enumerate(known, 1) if locator in some][:200])


def translate_file(job: Job) -> dict:
    context, item = job.context, job.context["item"]
    language = context["target_language"]
    job.at("reading", 0.03)
    source = job.api.download(context["source_blob_id"], job.folder / "source", item.get("sha256"))
    path = str(source.resolve())
    kind = run_op(
        "documents.guard.sniff",
        workdir=job.folder,
        check=job.check,
        path=path,
        filename=item.get("filename") or "",
        mime=item.get("mime") or "",
    )["kind"]
    known = {s["locator"]: s for s in context.get("segments") or [] if s.get("locator")}
    by_hand = {t["segment_id"] for t in context.get("translations") or [] if t.get("edited")}
    # What a machine made of an earlier wording is made again. The text of a person always holds, also when the source was changed
    # after it. Then the file and a warning say so.
    by_id = {
        t["segment_id"]: t["text"]
        for t in context.get("translations") or []
        if t["segment_id"] in by_hand or (t["text"] and not t.get("stale"))
    }
    ready = {locator: by_id[s["id"]] for locator, s in known.items() if s.get("id") in by_id}
    corrected = [locator for locator in ready if known[locator]["id"] in by_hand]
    by_person = set(corrected)
    outdated = {t["segment_id"] for t in context.get("translations") or [] if t.get("edited") and t.get("stale")}
    older = [locator for locator in corrected if known[locator]["id"] in outdated]
    if kind in ("pdf", "image") or item.get("kind") == "web":
        return _bilingual(job, source, ready, corrected, older, language)

    wanted = [locator for locator, s in known.items() if locator in corrected or translatable(s["text"])]
    found = run_op(
        "documents.ops.marked", workdir=job.folder, timeout=600, check=job.check, path=path, kind=kind, wanted=wanted
    )
    notices = Notices(found["warnings"])
    places = {unit["locator"] for unit in found["units"]}
    left = {p: ready[p] for p in corrected if p not in places and ready[p].strip() != known[p]["text"].strip()}
    # What stands in a field of a form stays in the file as it is. A translation that says something else there cannot be written:
    # the machine makes a new one, and what a person wrote is named.
    stays = {u["locator"]: u.get("stays") or [] for u in found["units"]}
    plain = {u["locator"]: u["plain"] for u in found["units"]}
    kept = {u["locator"]: u.get("kept") or {} for u in found["units"]}
    # What a formula of a workbook compares, and did not find in the source, it may not find in the translation.
    never = {u["locator"]: u.get("never") or [] for u in found["units"]}
    unfit = {p for p, text in ready.items() if p in plain and not repeats(text, stays[p], plain[p], language)}
    unfit |= {p for p, text in ready.items() if p in plain and finds(never[p], strip(text))}
    left |= {p: ready[p] for p in corrected if p in unfit}
    ready = {p: text for p, text in ready.items() if p not in unfit}
    corrected = [p for p in corrected if p not in unfit]
    by_person -= unfit
    _tell(notices, "corrections_not_written", list(known), left)
    older = [locator for locator in older if locator not in left]
    _tell(notices, "corrections_outdated", list(known), older)
    translations: dict[str, str] = {}
    made_from: dict[str, str] = {}  # what a translation was made from, and how it will stand in the file, both with what stays
    final: dict[str, str] = {}
    waiting: dict[tuple[str, bool], list[str]] = {}  # the same text is translated once and used everywhere
    for unit in found["units"]:
        locator = unit["locator"]
        if locator in ready:
            translations[locator] = final[locator] = ready[locator]
            made_from[locator] = known[locator]["text"]
            if "⟦" in unit["marked"]:
                notices.add("formatting_simplified")
            continue
        now = (known.get(locator) or {}).get("text")
        if not translatable(unit["plain"]) and (not now or now.strip() == unit["plain"]):
            continue
        if now and now.strip() != unit["plain"]:
            waiting.setdefault((now.strip(), False), []).append(locator)
            if "⟦" in unit["marked"]:
                notices.add("formatting_simplified")
        else:
            waiting.setdefault((unit["marked"], True), []).append(locator)
    unsure = {u["locator"]: disputed({"words": u.get("words"), **(known.get(u["locator"]) or {})}) for u in found["units"]}
    lines = [
        Line(text, marked, sorted({word for place in places for word in unsure[place]}))
        for (text, marked), places in waiting.items()
    ]
    if lines:
        done = translate(job, lines, language, context.get("source_language"), job.within("translating", 0.1, 0.75))
        texts = [result.text for result in done]
        split = {}
        for number, (line, result) in enumerate(zip(lines, done, strict=True)):
            if result.markers_lost:
                notices.add("formatting_simplified")
                if _FIXED.search(line.text):
                    split[number] = _FIXED.split(_PAIRED.sub("", line.text))
        # Where the model lost the place of a page number or a picture, the text on each side of it is translated by itself.
        sides = [(n, i) for n, parts in split.items() for i, part in enumerate(parts) if i % 2 == 0 and translatable(part)]
        if sides:
            again = [Line(split[n][i].strip()) for n, i in sides]
            done = translate(job, again, language, context.get("source_language"), job.within("translating", 0.75, 0.85))
            for (n, i), result in zip(sides, done, strict=True):
                part = split[n][i]
                front, back = part[: len(part) - len(part.lstrip())], part[len(part.rstrip()) :]
                split[n][i] = front + strip(result.text) + back
        for number, parts in split.items():
            texts[number] = "".join(parts)
        unplaced = []
        for ((line, whole), places), text in zip(waiting.items(), texts, strict=True):
            for locator in places:
                # Also a new translation can lack what a field says, or bring another answer. Then the line stays as it was.
                if whole:  # its markers say which is which
                    good = fits(filled(text, kept[locator]), stays[locator], plain[locator], language, ordered=False)
                else:
                    good = repeats(text, stays[locator], plain[locator], language)
                if not good or finds(never[locator], strip(text)):  # nor may a formula find it that did not
                    unplaced.append(locator)
                    continue
                translations[locator], final[locator] = text, filled(text, kept[locator]) if whole else text
                made_from[locator] = filled(line, kept[locator]) if whole else line
        _tell(notices, "lines_not_translated", list(known) or [unit["locator"] for unit in found["units"]], unplaced)
    # Every line that a machine made is held against its source, also one that was made before.
    odd = [p for p, text in final.items() if p not in by_person and numbers_differ(made_from[p], text, language)]
    _tell(notices, "numbers_differ", list(known) or [unit["locator"] for unit in found["units"]], odd)
    ticked = [p for p, text in final.items() if ticks_to_compare(text, plain[p])]
    _tell(notices, "ticks_to_compare", list(known) or [unit["locator"] for unit in found["units"]], ticked)
    job.at("rendering", 0.88)
    target = job.folder / f"translated.{kind}"
    written = run_op(
        "documents.ops.rewrite",
        workdir=job.folder,
        timeout=600,
        check=job.check,
        path=path,
        kind=kind,
        translations=translations,
        language=language,
        target=str(target.resolve()),
        corrected=corrected,
        left=left,
        older=older,
        odd=odd,
        ticked=ticked,
        source={"item": {name: item.get(name) for name in ("id", "kind")}, "warnings": context.get("warnings") or []},
    )
    notices.extend(written["warnings"])
    blob = job.api.upload(target, kind="translated_file", name=target.name, mime=_MIME[kind])
    missing = {"not_written": [known[locator]["id"] for locator in left]} if left else {}
    return {"blob_id": blob["id"], "warnings": notices.list(), **missing}


def _bilingual(job: Job, source: Path, ready: dict[str, str], corrected: list[str], older: list[str], language: str) -> dict:
    """PDF, pictures and web pages: a new PDF with the source and the translation side by side."""
    context, by_person = job.context, set(corrected)
    segments = context.get("segments") or []
    notices = Notices()
    if not segments:
        segments, notices = _extract(job, source)
    wanted = [s for s in segments if s["locator"] not in ready]
    done = translate_rows(
        job,
        [Line(s["text"], disputed=disputed(s)) for s in wanted],
        language,
        context.get("source_language"),
        job.within("translating", 0.3, 0.85),
    ) if wanted else []  # fmt: skip
    translations = {**ready, **{s["locator"]: d.text for s, d in zip(wanted, done, strict=True)}}
    machine = [s for s in segments if s["locator"] not in by_person]
    odd = [s["locator"] for s in machine if numbers_differ(s["text"], translations[s["locator"]], language)]
    _tell(notices, "numbers_differ", [s["locator"] for s in segments], odd)
    _tell(notices, "corrections_outdated", [s["locator"] for s in segments], older)
    job.at("rendering", 0.88)
    target = job.folder / "translated.pdf"
    run_op(
        "render.ops.bilingual",
        workdir=job.folder,
        timeout=900,
        check=job.check,
        context={k: v for k, v in context.items() if k not in ("segments", "translations")},
        rows=[
            {
                "page": _page(s),
                "locator": s["locator"],
                "source": s["text"],
                "language": s.get("language"),
                "translation": translations[s["locator"]],
                "edited_translation": s["locator"] in by_person,
                "older_translation": s["locator"] in older,
                "numbers_translation": s["locator"] in odd,
                **{name: s.get(name) for name in ("flags", "words", "edited")},
            }
            for s in segments
        ],
        language=language,
        target=str(target.resolve()),
    )
    blob = job.api.upload(target, kind="translated_file", name=target.name, mime="application/pdf")
    return {"blob_id": blob["id"], "warnings": notices.list()}
