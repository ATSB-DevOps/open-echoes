"""Functions the worker calls through the sandbox. Arguments and results are plain JSON."""

from __future__ import annotations

import re
from collections import Counter

from ..errors import JobError
from ..notices import Notices
from ..plain import printable
from ..render.alerts import alerts
from ..render.common import View
from ..render.labels import Labels
from ..render.show import place as in_words
from ..speech.held import Held
from . import docx, forms, html, pdf, pictures, pptx, textfiles, whole, xlsx
from .changes import unseen, versions
from .guard import Package, sniff
from .ooxml import Unit
from .rules import translatable

MAX_TEXT = 40_000_000  # characters, more than any text file that is accepted
_OFFICE = {"docx": docx, "pptx": pptx, "xlsx": xlsx}


def _segments(units: list[Unit]) -> list[dict]:
    return [{"text": u.plain, "locator": u.locator, "flags": u.flags} | ({"words": u.words} if u.words else {}) for u in units]


def _html(path: str, notices: Notices | None = None):
    with open(path, "rb") as fh:
        return html.load(fh.read(), notices)


def _guess(name: str | None) -> Notices:
    notices = Notices()
    if name:
        notices.add("encoding_guessed", charset=re.sub(r"[^A-Za-z0-9._-]", "", name)[:40])
    return notices


def _damaged(parts: list[textfiles.Part], notices: Notices) -> None:
    if lines := textfiles.damaged(parts):
        notices.add("cues_damaged", count=len(lines), lines=lines[:200])


def report_unread(notices: Notices, found: list[dict], kind: str) -> None:
    """Pictures that nobody read. Those that every page repeats are logos and letterheads, so they are only mentioned."""
    loud = [p for p in found if not p.get("everywhere")]
    if len(loud) < len(found):
        notices.add("repeated_pictures_not_read", count=len(found) - len(loud))
    if not loud:
        return
    if kind == "pdf":
        notices.add("page_images_not_read", pages=sorted({p["page"] for p in loud}))
        return
    groups = sorted({p["group"] for p in loud if p.get("group")})
    name = {"pptx": "slides", "xlsx": "sheets"}.get(kind)
    notices.add("pictures_not_read", count=len(loud), **({name: groups} if name and groups else {}))


_INSIDE = 0.2


def _covered(box: list[int], other: list[float]) -> float:
    """How much of a box lies in another one."""
    wide, high = min(box[2], other[2]) - max(box[0], other[0]), min(box[3], other[3]) - max(box[1], other[1])
    return max(0, wide) * max(0, high) / max(1, (box[2] - box[0]) * (box[3] - box[1]))


def _repeats(text: str, box: list[int], value: Held, field: list[int], size: list[float]) -> bool:
    """Whether a paragraph of the page is what a form field shows, or a line of it. Some programs also write the text of a field
    with several lines beside the page, where nobody sees it."""
    away = box[0] >= size[0] or box[1] >= size[1] or box[2] <= 0 or box[3] <= 0
    inside = box[0] >= field[0] - 3 and box[1] >= field[1] - 3 and box[2] <= field[2] + 3 and box[3] <= field[3] + 3
    return (inside and value.take(text)) or (away and value.ends_with(text))


def _within_bounds(found: dict) -> dict:
    """A small file can say the same long text in every cell. The worker holds the answer in its own memory, without a limit."""
    size = 0
    for segment in found["segments"]:
        size += len(segment["text"]) + sum(len(w["t"]) + 40 for w in segment.get("words") or [])
    if size > MAX_TEXT:
        raise JobError("file_too_large", "This file holds more text than can be processed. Split it and try again.")
    return found


def extract(path: str, filename: str, mime: str, folder: str) -> dict:
    return _within_bounds(_extracted(path, filename, mime, folder))


def _extracted(path: str, filename: str, mime: str, folder: str) -> dict:
    """Text of a document. Pages that a model has to read come back as image files too. Their `doubtful` text is only used
    when the model cannot read them."""
    kind = sniff(path, filename, mime)
    if kind in _OFFICE:
        package = Package(path)
        segments = _segments(_OFFICE[kind].read(package))
        unread = package.drawings_left()
        if unread:
            package.notices.add("embedded_content_skipped", count=unread)
        found = pictures.gather(package, folder)
        return {"kind": kind, "segments": segments, "pictures": found, "warnings": package.notices.list()}
    if kind in textfiles.SPLIT:
        parts, guessed = textfiles.parts_of(path, kind)
        times = {p.locator: {"start_ms": p.start_ms, "end_ms": p.end_ms} for p in parts if p.start_ms is not None}
        segments = _segments(textfiles.units(parts))
        for segment in segments:
            segment |= times.get(segment["locator"].partition("/")[0], {})
        notices = _guess(guessed)
        _damaged(parts, notices)
        crossed = sum(bool(p.gone) for p in parts)
        if crossed:
            notices.add("struck_out", count=crossed)
        return {"kind": kind, "segments": segments, "warnings": notices.list()}
    if kind == "html":
        inside = Notices()
        root, guessed = _html(path, inside)
        notices = _guess(guessed)
        notices.extend(inside.list())
        units = html.read(root, notices)
        found = pictures.gather(html.shown(root, units), folder)
        return {"kind": kind, "segments": _segments(units), "pictures": found, "warnings": notices.list()}
    if kind == "image":
        images = [{**i, "doubtful": False} for i in pdf.image_pages(path, folder)]
        notices = Notices()
        if left := pdf.frames_left(path):
            notices.add("pictures_not_read", count=left)
        return {"kind": kind, "segments": [], "images": images, "warnings": notices.list()}
    pages = pdf.read_pdf(path)
    doubtful = {p["page"] for p in pages if p["doubtful"]}
    needed = [p["page"] for p in pages if p["picture"] or p["doubtful"]]
    # Behind the picture of a scanned page a copier leaves what it has read. That is only another machine's reading, so a model
    # reads the page as well. Pages beyond the limit keep the copier's text, with a warning.
    scans = [p["page"] for p in pages if p["scan"] and p["page"] not in needed]
    # Shapes that can be boxes or marks are not worked out here: a model looks at the whole page.
    typed = forms.read(path, len(pages))
    marks = Counter({p["page"]: p["marks"] for p in pages if p["marks"]}) + typed.unnamed
    scans += [page for page in sorted(marks) if page not in {*needed, *scans}]
    over = [p["page"] for p in pages if p["over"]]
    images = pdf.page_images(path, needed + scans[: max(0, pdf.MAX_OCR_PAGES - len(needed))], folder, over)
    pictured = {i["page"] for i in images}
    for page in pages:
        stamps = [{"box": b} for b in typed.drawn.get(page["page"], [])]
        page["insets"] = [] if page["page"] in pictured or page["scan"] else page["insets"] + stamps
    found = pdf.inset_images(path, pages, folder, pdf.MAX_OCR_PAGES)
    segments: list[dict] = []
    crossed = covert = 0
    behind: dict[int, list[str]] = {}  # locators of what a copier read, by page
    for page in pages:
        first = len(segments)
        here = [("p", part["text"], part["box"]) for part in page["paragraphs"]]
        odd = {id(one[2]): part for one, part in zip(here, page["paragraphs"], strict=True)}
        if page["scan"]:
            behind[page["page"]] = [
                f"page{page['page']}/p{n}@" + ",".join(str(v) for v in part["box"])
                for n, part in enumerate(page["paragraphs"], 1)
                if part["hidden"]
            ]
        notes = typed.pages.get(page["page"], [])
        fields = [(Held([text]), box) for name, text, box in notes if name == "field" and box]
        here = [one for one in here if not any(_repeats(one[1], one[2], value, box, page["size"]) for value, box in fields)]
        count: Counter[str] = Counter()
        for name, text, box in [*here, *notes]:
            count[name] += 1
            where = "@" + ",".join(str(v) for v in box) if box else ""
            place, part = f"page{page['page']}/{name}{count[name]}", odd.get(id(box)) if name == "p" else None
            if part and part.get("place"):
                place = f"page{page['page']}/{part['place']}"
                count[name] -= 1
            if part is None or (part["before"] == text and not part["covert"]):
                segments.append({"text": text, "locator": place + where})
                continue
            crossed += part["before"] != text
            covert += bool(part["covert"])
            units = [Unit(place, text, "")] if text else []
            if part["before"] != text:
                units = versions(place, text, "", part["before"])
            units += unseen(place, [part["covert"]])
            segments += [one | {"locator": one["locator"] + where} for one in _segments(units)]
        for picture in found:
            if picture["page"] != page["page"]:
                continue
            box = picture.pop("box")
            above = [n for n, (_, _, b) in enumerate(here, 1) if box and b[1] + b[3] < 2 * box[1]]
            picture["at"] = first + (max(above, default=0) if box else len(here))
            picture["beside"] = [text for _, text, _ in [*here, *notes]]
            if box:  # only text that is drawn over the picture can be in it as well
                picture["over"] = [n for n, (_, _, b) in enumerate([*here, *notes]) if not b or _covered(b, box) > _INSIDE]
    notices = Notices()
    if len(pages) != pdf.page_count(path) or whole.damaged(path):
        notices.add("file_repaired")
    if typed.unread:
        notices.add("form_not_read")
    if typed.files:
        notices.add("embedded_content_skipped", count=typed.files)
    if unsure := [p["page"] for p in pages if p["unsure"] and not p["doubtful"]]:
        notices.add("tables_unsure", pages=unsure[:200])
    if later := [p["page"] for p in pages if p["goes_on"] and not p["doubtful"]]:
        notices.add("table_continues", pages=later[:200])
    if crossed:
        notices.add("struck_out", count=crossed)
    if covert:
        notices.add("hidden_content", count=covert)
    lost = doubtful - {i["page"] for i in images}
    if lost:
        notices.add("text_layer_unreliable", pages=sorted(lost))
    alone = {p["page"] for p in pages if p["scan"]} - pictured
    if alone:
        notices.add("text_layer_from_scan", pages=sorted(alone))
    if typed.marks:
        notices.add("drawings_not_read", pages=sorted(typed.marks))
    if marks := +marks:
        notices.add("marks_not_decided", count=marks.total(), pages=sorted(marks)[:200])
    if typed.captions:
        notices.add("descriptions_not_read", count=typed.captions)
    images = [{**i, "doubtful": i["page"] in doubtful, "layer": behind.get(i["page"])} for i in images]
    return {"kind": kind, "segments": segments, "images": images, "pictures": found, "warnings": notices.list()}


def web(path: str, url: str) -> dict:
    notices = Notices()
    with open(path, "rb") as fh:
        title, found, guessed, partly = html.web_page(fh.read(), url, notices)
    segments = _segments(found)
    notices.extend(_guess(guessed).list())
    if partly:
        notices.add("main_text_only")
    return _within_bounds({"title": title, "segments": segments, "warnings": notices.list()})


def marked(path: str, kind: str, wanted: list[str] | None = None) -> dict:
    """Translatable text with formatting markers, for a translation that goes back into the same file. `wanted`: places for
    which there is a text of a person. They are named even when a model would have nothing to translate there."""
    asked = set(wanted or [])
    if kind in _OFFICE:
        package = Package(path)
        units = xlsx.translatable_units(package, asked) if kind == "xlsx" else _OFFICE[kind].read(package)
        notices = package.notices
        found = pictures.gather(package)
        report_unread(notices, found, kind)  # whatever they say stays in the language of the original
        if any(re.match(r"(?:comment\d+/|.*/comment\d)", u.locator) for u in units):
            notices.add("comments_skipped")
        if around := sum(u.locator.startswith("layout") for u in units):
            notices.add("layout_text_not_read", count=around)
        if package.drawings():
            notices.add("chart_text_skipped")
        if package.unread:
            notices.add("embedded_content_skipped", count=package.unread)
    elif kind == "html":
        inside = Notices()
        root, guessed = _html(path, inside)
        notices = _guess(guessed)
        notices.extend(inside.list())
        units = html.read(root, notices)
        report_unread(notices, pictures.gather(html.shown(root, units)), kind)
    else:
        parts, guessed = textfiles.parts_of(path, kind)
        units, notices = textfiles.units(parts), _guess(guessed)
        _damaged(parts, notices)
    return {
        "units": [
            {"locator": u.locator, "plain": u.plain, "marked": u.marked}
            | ({"words": u.words} if u.words else {})
            | ({"stays": u.stays} if u.stays else {})
            | ({"kept": u.kept} if u.kept else {})
            | ({"never": u.never} if u.never else {})
            for u in units
            if u.marked and (translatable(u.plain) or u.locator in asked)
        ],
        "warnings": notices.list(),
    }


_MARKED = "[edited / disunting]"  # both languages, as in the notice
_MARKED_OLDER = "[edited for an earlier wording / disunting untuk teks terdahulu]"
_MARKED_NUMBERS = "[numbers differ / nombor berbeza]"
_MOST_QUOTED = 60


def _named(texts: dict[str, str], malay: bool, whole: bool = False) -> str:
    """Places of a file in words, each with what stands there as it is, since nobody counts paragraphs: the beginning of it, or
    with "whole" all of it, where the file has it nowhere else."""
    out = []
    for locator, text in texts.items():
        said = " ".join(re.sub("[“”]", '"', text).split())
        said = said if whole or len(said) <= 40 else said[:40].rstrip() + "…"
        quote = f" (“{said}”)" if said and (whole or len(texts) <= _MOST_QUOTED) else ""
        out.append(in_words({"locator": locator.replace("*", " ")}, malay) + quote)
    return "; ".join(out)


def rewrite(
    path: str,
    kind: str,
    translations: dict[str, str],
    language: str,
    target: str,
    corrected: list[str],
    left: dict[str, str] | None = None,
    older: list[str] | None = None,
    odd: list[str] | None = None,
    ticked: list[str] | None = None,
    source: dict | None = None,
) -> dict:
    """`corrected`: places whose translation a person has corrected. `left`: such texts that have no place in the file. `older`:
    those that a person wrote before the source was changed. `odd`: those whose numbers are not the ones of the source.
    `ticked`: those with several signs of a choice, whose answers are in other words now.
    `source`: the item with its warnings."""
    by_hand = [place in set(corrected) for place in translations]
    translations = {place: printable(text) for place, text in translations.items()}
    mixed = any(by_hand) and not all(by_hand)
    older = {place: translations[place] for place in older or () if place in translations}
    odd = {place: translations[place] for place in odd or () if place in translations}
    ticks = {place: translations[place] for place in ticked or () if place in translations}
    # Each line of subtitles has room for a mark, and a list would cover the picture.
    in_place = (mixed or older or odd) and kind in ("srt", "vtt")
    if in_place:

        def own(text: str) -> str:
            for mark in (_MARKED, _MARKED_OLDER, _MARKED_NUMBERS):
                text = text.replace(mark, mark.strip("[]"))
            return text

        def signs(place: str, hand: bool) -> str:
            by_person = f" {_MARKED_OLDER if place in older else _MARKED}" if hand and (mixed or older) else ""
            return by_person + f" {_MARKED_NUMBERS}" * (place in odd)

        translations = {
            place: own(text) + signs(place, hand) for (place, text), hand in zip(translations.items(), by_hand, strict=True)
        }
    changed = {} if in_place else {place: text for (place, text), hand in zip(translations.items(), by_hand, strict=True) if hand}
    said = []
    for locale in ("en", "ms"):  # a file goes to people who never see the product
        words, malay = Labels(locale), locale == "ms"
        now = [words.translation_notice(by_hand, _named(changed, malay))] if translations else []
        if older:
            now.append(words("corrections_older") if in_place else words("corrections_older_places", places=_named(older, malay)))
        if left:
            now.append(words("corrections_left_out", places=_named(left, malay, whole=True)))
        if odd:
            now.append(words("numbers_lines") if in_place else words("numbers_places", places=_named(odd, malay)))
        if ticks:
            now.append(words("ticks_places", places=_named(ticks, malay)))
        if about := alerts(View({**(source or {}), "locale": locale})):
            # There is no room for the sentences on the picture.
            short = words("file_warnings_count", count=len(about), id=source["item"]["id"]) if kind in ("srt", "vtt") else ""
            now.append(short or words("file_warnings", list=" ".join(w["text"] for w in about)))
        said.append(" ".join(now))
    notice = "\n".join(filter(None, said))
    if kind in _OFFICE:
        package = Package(path)
        _OFFICE[kind].write(package, translations, language)
        if notice:
            package.remark(notice)
        package.save(target)
        return {"warnings": package.notices.list()}
    if kind == "html":
        html.write(_html(path)[0], translations, language, notice.replace("\n", " / "), target)
    else:
        textfiles.write(textfiles.parts_of(path, kind)[0], translations, kind, notice.replace("\n", " / "), target)
    return {"warnings": []}


def inventory(
    path: str, filename: str, mime: str, folder: str, page_counts: dict | None = None, index: int | None = None
) -> dict:
    """Run the document readers again without asking for OCR."""
    import hashlib

    kind = sniff(path, filename, mime)
    tiny = 0
    found = []
    if kind in _OFFICE:
        package = Package(path)
        _OFFICE[kind].read(package)
        found = pictures.gather(package, folder, True, index)
    elif kind == "html":
        root, _ = _html(path)
        shown = html.shown(root, html.read(root), inventory=True)
        tiny = shown.tiny
        found = pictures.gather(shown, folder, True, index)
    elif kind == "image":
        with open(path, "rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        found = pdf.image_pages(path, folder, True, index)
        for image in found:
            image.update(original_sha256=digest, places=[f"page{image['page']}"])
    elif kind == "pdf":
        pages = pdf.read_pdf(path, inventory=True)
        typed = forms.read(path, len(pages))
        for page in pages:
            number = page["page"]
            tiny += page["tiny"]
            # OCR sometimes needs the whole page even when there are several separate photographs.
            if page["scan"] or (page["picture"] and len(page["insets"]) <= 1 and not page["tiny"]) or (
                page["doubtful"] and not page["insets"]
            ):
                page["insets"] = [{"box": None}]
            else:
                page["insets"].extend({"box": b} for b in typed.drawn.get(number, []))
            if page["insets"] and page["insets"][0]["box"] is None:
                count = (page_counts or {}).get(f"page{number}", 0)
                page["skip_scan"] = max(count, sum(c.isalnum() for p in page["paragraphs"] for c in p["text"])) >= 200
        found = pdf.inventory_images(path, pages, folder, pdf.MAX_OCR_PAGES, index)
    entries = []
    for image in found:
        if image.get("tiny"):
            tiny += 1
            continue
        image.setdefault("places", [image.get("place")])
        reason = None
        if not image.get("path"):
            reason = image.get("reason") or ("linked_only" if image.get("linked") else "unreadable_format")
        elif image.get("blank"):
            image["outcome"] = "blank"
        elif image.get("everywhere"):
            reason = "repeated"
        entries.append(image | {"reason": reason})
    return {"pictures": entries, "tiny": tiny}


OPS = {"inventory": inventory, "extract": extract, "web": web, "marked": marked, "rewrite": rewrite}
