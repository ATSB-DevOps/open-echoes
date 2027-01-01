"""What people typed into a PDF: form fields and text notes. None of it is part of the page itself, so page readers miss it."""

from __future__ import annotations

import re
from collections import Counter
from dataclasses import dataclass, field
from itertools import pairwise

from ..plain import printable
from .pdf import merge_boxes

_RADIO, _PUSH, _PASSWORD = 1 << 15, 1 << 16, 1 << 13
_NEVER, _PRINTS, _NOT_ON_SCREEN = 2, 4, 32
_JUST_YES = {"yes", "on", "1", "true", "ya", "checked", "x"}
_NO_NAME = re.compile(
    r"(?:text|text ?box|text ?field|field|input|check ?box|button|group|radio ?button|radio|combo ?box"
    r"|drop ?down(?: ?list)?|list ?box|choice|undefined|untitled|unknown)(?:[ _.#-]*\d+)*[ _.#-]*",
    re.I,
)
_SILENT = {"Widget", "Link", "Popup"}  # a pop-up repeats its note, the text of a link describes the link
# These are read in another way, or only add colour to words that are read.
_NO_MARK = _SILENT | {"Text", "FreeText", "Highlight", "Underline", "Squiggly", "StrikeOut", "Stamp", "Ink", "FileAttachment"}
_LEAST_STAMP = 150  # square points
_MOST_ON_A_PAGE = 5000
_FAR = 25  # points between a box and its label, or between two words of one


@dataclass
class Typed:
    """Texts per page as (kind, text, box), and whether some of the form could not be read."""

    pages: dict[int, list[tuple[str, str, list[int] | None]]] = field(default_factory=dict)
    unread: bool = False
    drawn: dict[int, list[list[int] | None]] = field(default_factory=dict)  # stamps and handwriting, which only a picture shows
    files: int = 0  # attached to the document
    marks: set[int] = field(default_factory=set)  # pages on which somebody drew something that has no words
    captions: int = 0  # of buttons
    unnamed: Counter[int] = field(default_factory=Counter)  # boxes and buttons, by page, whose label nobody can say for sure


def _words(value: object) -> str:
    """A PDF text value as text. It can be a string, a name, a stream or a number."""
    from pdfminer.pdftypes import PDFStream, resolve1
    from pdfminer.psparser import PSLiteral
    from pdfminer.utils import decode_text

    value = resolve1(value)
    if isinstance(value, PDFStream):
        value = value.get_data()
    if isinstance(value, PSLiteral):
        value = value.name
    if isinstance(value, bytes):
        value = value[3:].decode("utf-8", "replace") if value.startswith(b"\xef\xbb\xbf") else decode_text(value)
    if value is None or isinstance(value, (list, dict)):
        return ""
    return printable(str(value).replace("\r\n", "\n").replace("\r", "\n")).strip()


def _chain(node: dict) -> list[dict]:
    """The field and the groups it belongs to, from the inside out."""
    from pdfminer.pdftypes import resolve1

    out = [node]
    while len(out) < 50:
        above = resolve1(out[-1].get("Parent"))
        if not isinstance(above, dict) or any(above is x for x in out):
            break
        out.append(above)
    return out


def _inherited(chain: list[dict], name: str) -> object:
    from pdfminer.pdftypes import resolve1

    return next((resolve1(n[name]) for n in chain if name in n), None)


def _label(chain: list[dict]) -> str:
    """The description people see, else the field's own name when it means something."""
    for node in chain:
        told = _words(node.get("TU"))
        if told:
            return " ".join(told.split())
    for node in chain:
        if "T" in node:
            name = re.sub(r"\[\d+\]$", "", _words(node["T"]))
            return "" if _NO_NAME.fullmatch(name) else name
    return ""


def _state(chain: list[dict]) -> str:
    """Name of the state of a box or radio button, "" when it is not chosen."""
    from pdfminer.pdftypes import resolve1

    widget = chain[0]
    state = _words(widget.get("AS")) if "AS" in widget else ""
    if not state:
        looks = resolve1((resolve1(widget.get("AP")) or {}).get("N"))
        value = _words(_inherited(chain, "V"))
        state = value if isinstance(looks, dict) and value in looks else ""
    return "" if state == "Off" else state


def _chosen(chain: list[dict]) -> str:
    from pdfminer.pdftypes import resolve1

    names = {}
    for option in _inherited(chain, "Opt") or []:  # type: ignore[attr-defined]
        option = resolve1(option)
        if isinstance(option, list) and len(option) > 1:
            names[_words(option[0])] = _words(option[1])
    value = _inherited(chain, "V")
    values = [_words(v) for v in value] if isinstance(value, list) else [_words(value)]
    return ", ".join(names.get(v, v) for v in values if v)


def _button(chain: list[dict], flags: int, label: str) -> str:
    state = _state(chain)
    if flags & _PUSH:
        return ""
    if not state:
        if flags & _RADIO:  # said once, for the whole group, and only when nothing in it is chosen
            value = _words(_inherited(chain, "V"))
            return "" if value and value != "Off" else f"{_label(chain[1:])}: ☐".removeprefix(": ")
        return f"{label}: ☐" if label else "☐"
    options = _inherited(chain, "Opt")
    if isinstance(options, list) and state.isdigit() and int(state) < len(options):
        state = _words(options[int(state)]) or state
    if flags & _RADIO:
        own, group = _words(chain[0].get("TU")), next((t for t in (_words(n.get("TU")) for n in chain[1:]) if t), "")
        if own and own != group:
            state = own
            label = group or ("" if _label(chain[1:]) == own else _label(chain[1:]))
        return f"{label}: {state}" if label else f"☑ {state}"
    said = "" if state.lower() in _JUST_YES else state
    if not label:
        return f"☑ {said}".strip()
    return f"{label}: ☑ {said}".strip()


def _bare(widget: dict, text: str) -> str:
    """The state of a box or button without a label, "" for all other fields. The name of a state can be only a number."""
    chain = _chain(widget)
    if _words(_inherited(chain, "FT")) != "Btn" or not text:
        return ""
    if text.startswith(("☑", "☐")):
        said = text[1:].strip()
        return text if not said else "☑" if said.isdigit() or said.lower() in _JUST_YES or _NO_NAME.fullmatch(said) else ""
    return ""


def _name_by_place(path: str, out: Typed, waiting: dict[int, list[tuple[int, str]]], boxes: dict[int, list[list[int]]]) -> None:
    """Gives boxes without a label the words beside them, where the row leaves no doubt: each box has words behind it and none
    stand before the first, or the other way round. In all other cases the page is named."""
    import pypdfium2

    document = pypdfium2.PdfDocument(path)
    try:
        for number, some in waiting.items():
            page = document[number - 1]
            left, _, _, top = page.get_mediabox()
            letters = page.get_textpage()
            signs = []
            sign = ""
            for n in range(letters.count_chars()):
                gap, sign = " " * sign.isspace(), letters.get_text_range(n, 1)
                x0, y0, x1, y1 = letters.get_charbox(n)
                if sign.strip():
                    signs.append((x0 - left, x1 - left, top - (y0 + y1) / 2, gap + sign))
            letters.close()
            page.close()
            for at, state in some:
                box = out.pages[number][at][2]
                label = _beside(box, boxes[number], signs) if box else ""
                if label:
                    out.pages[number][at] = ("field", f"{label}: {state}", box)
                else:
                    out.unnamed[number] += 1
    finally:
        document.close()


def _beside(box: list[int], boxes: list[list[int]], signs: list[tuple[float, float, float, str]]) -> str:
    middle = (box[1] + box[3]) / 2
    row = sorted(b for b in boxes if b[1] - 2 <= middle <= b[3] + 2)
    here = sorted(s for s in signs if box[1] - 3 <= s[2] <= box[3] + 3)
    edges = [float("-inf"), *(v for b in row for v in ((b[0] + b[2]) / 2,) * 2), float("inf")]
    between = [[s for s in here if low < (s[0] + s[1]) / 2 < high] for low, high in zip(edges[::2], edges[1::2], strict=True)]
    at = row.index(box)
    if not between[0] and all(between[1:]):
        words, far = between[at + 1], between[at + 1][0][0] - box[2]
    elif not between[-1] and all(between[:-1]):
        words, far = between[at], box[0] - between[at][-1][1]
    else:
        return ""
    if far > _FAR or any(b[0] - a[1] > _FAR for a, b in pairwise(words)):
        return ""  # some of it belongs to something else
    return "".join(word[3] for word in words).strip(" :")


def _pushed(chain: list[dict]) -> bool:
    raw = _inherited(chain, "Ff")
    return _words(_inherited(chain, "FT")) == "Btn" and isinstance(raw, int) and bool(raw & _PUSH)


def _field(widget: dict) -> tuple[str, str]:
    """Full name and text of a filled field, no text when it is empty."""
    chain = _chain(widget)
    kind = _words(_inherited(chain, "FT"))
    raw = _inherited(chain, "Ff")
    flags = raw if isinstance(raw, int) else 0
    name = ".".join(_words(n["T"]) for n in reversed(chain) if "T" in n)
    label = _label(chain)
    if kind == "Btn":
        return name, _button(chain, flags, label)
    if kind not in ("Tx", "Ch"):
        return name, ""
    value = _chosen(chain) if kind == "Ch" else _words(_inherited(chain, "V"))
    if flags & _PASSWORD and kind == "Tx":
        value = "•" * min(len(value), 8)
    return name, (f"{label}: {value}" if label else value) if value else ""


def _box(raw: object, page) -> list[int] | None:
    from pdfminer.pdftypes import resolve1

    values = [resolve1(v) for v in resolve1(raw) or []]  # type: ignore[attr-defined]
    if page.rotate or len(values) != 4:
        return None
    left, _, _, top = page.mediabox
    x0, x1 = sorted((values[0], values[2]))
    y0, y1 = sorted((values[1], values[3]))
    return [round(v) for v in (x0 - left, top - y1, x1 - left, top - y0)]


def _attached(document) -> set[int]:
    """Files attached to the document as a whole."""
    from pdfminer.pdftypes import PDFObjRef, resolve1

    names = resolve1(document.catalog.get("Names"))
    waiting = [names.get("EmbeddedFiles")] if isinstance(names, dict) else []
    out: set[int] = set()
    for _ in range(10_000):
        if not waiting:
            break
        node = resolve1(waiting.pop())
        if not isinstance(node, dict):
            continue
        waiting += resolve1(node.get("Kids")) or []
        for one in (resolve1(node.get("Names")) or [])[1::2]:
            out.add(one.objid if isinstance(one, PDFObjRef) else -1 - len(out))
    return out


def _hidden(flags: object) -> bool:
    """Neither on the screen nor on paper."""
    return isinstance(flags, int) and bool(flags & _NEVER or (flags & _NOT_ON_SCREEN and not flags & _PRINTS))


def read(path: str, most_pages: int) -> Typed:
    from pdfminer.pdfdocument import PDFDocument
    from pdfminer.pdfpage import PDFPage
    from pdfminer.pdfparser import PDFParser
    from pdfminer.pdftypes import PDFObjRef, resolve1

    out = Typed()
    widgets = 0
    ink: dict[int, list[list[float]]] = {}
    waiting: dict[int, list[tuple[int, str]]] = {}
    boxes: dict[int, list[list[int]]] = {}
    with open(path, "rb") as fh:
        document = PDFDocument(PDFParser(fh))
        form = resolve1(document.catalog.get("AcroForm"))
        attached = _attached(document)
        for number, page in enumerate(PDFPage.create_pages(document), 1):
            if number > most_pages:
                break
            found: list[tuple[str, str, list[int] | None]] = []
            names: set[tuple[str, str]] = set()
            notes = resolve1(page.annots)
            for one in notes[:_MOST_ON_A_PAGE] if isinstance(notes, list) else []:
                try:
                    one = resolve1(one)
                    kind = _words(one.get("Subtype"))
                    widgets += kind == "Widget"
                    if kind == "FileAttachment":
                        link = one.get("FS")
                        attached.add(link.objid if isinstance(link, PDFObjRef) else -1 - len(attached))
                    if _hidden(resolve1(one.get("F"))):
                        continue
                    box = _box(one.get("Rect"), page) if one.get("Rect") else None
                    if kind == "Widget":
                        name, text = _field(one)
                        chain = _chain(one)
                        look = resolve1(one.get("MK"))
                        out.captions += isinstance(look, dict) and bool(_words(look.get("CA"))) and _pushed(chain)
                        signed = _words(_inherited(chain, "FT")) == "Sig" and (resolve1(one.get("AP")) or {}).get("N") is not None
                        if signed and box and (box[2] - box[0]) * (box[3] - box[1]) >= _LEAST_STAMP:
                            out.drawn.setdefault(number, []).append(box)
                        if box:
                            boxes.setdefault(number, []).append(box)
                        state = _bare(one, text)
                        if text and (f"{name} {box}" if state else name, text) not in names:
                            names.add((f"{name} {box}" if state else name, text))
                            found.append(("field", state or text, box))
                    elif kind not in _SILENT and "StateModel" not in one and _words(one.get("Contents")):
                        found.append(("note", _words(one["Contents"]), box))
                    if kind not in _NO_MARK and not _words(one.get("Contents")):
                        out.marks.add(number)
                    if kind in ("Stamp", "Ink") and (resolve1(one.get("AP")) or {}).get("N") is not None:
                        if kind == "Ink" and box:
                            ink.setdefault(number, []).append([float(v) for v in box])
                        elif not box or (box[2] - box[0]) * (box[3] - box[1]) >= _LEAST_STAMP:
                            out.drawn.setdefault(number, []).append(box)
                except Exception:  # a field built in a way this code does not expect is reported, not passed over
                    out.unread = True
            out.unread = out.unread or (isinstance(notes, list) and len(notes) > _MOST_ON_A_PAGE)
            for strokes in merge_boxes(ink.get(number, [])[:300]):  # written by hand
                if (strokes[2] - strokes[0]) * (strokes[3] - strokes[1]) >= _LEAST_STAMP:
                    out.drawn.setdefault(number, []).append([round(v) for v in strokes])
            if found:
                found.sort(key=lambda f: (f[2][1] // 8, f[2][0]) if f[2] else (10**6, 0))
                out.pages[number] = found
                if bare := [(n, text) for n, (_, text, _) in enumerate(found) if text in ("☑", "☐")]:
                    waiting[number] = bare
        # A form of the newer XFA kind draws itself in Adobe Reader. The pages only say "Please wait".
        if isinstance(form, dict) and form.get("XFA") is not None:
            out.unread = out.unread or not widgets or bool(resolve1(document.catalog.get("NeedsRendering")))
    out.files = len(attached)
    if waiting:
        _name_by_place(path, out, waiting, boxes)
    return out
