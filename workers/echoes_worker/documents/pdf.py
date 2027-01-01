"""PDF and images: text with its place on the page, and pictures of pages that need reading by a model."""

from __future__ import annotations

import hashlib
import itertools
import math
import re
import unicodedata
from collections import Counter
from collections.abc import Callable, Collection, Iterator
from dataclasses import dataclass
from functools import partial
from pathlib import Path

from ..errors import JobError
from ..speech.words import unspaced
from . import columns, tables
from .changes import clean, hard_to_see, now_and_before
from .changes import struck as struck_out

MAX_PAGES = 600
MAX_OCR_PAGES = 200
MAX_PIXELS = 80_000_000
MAX_SIDE = 3000
MAX_FRAMES = 100
_LITTLE_TEXT = 25
_INVISIBLE = {chr(c) for c in (0xAD, 0x200B, 0x200C, 0x200D, 0x200E, 0x200F, 0x2060, 0xFEFF, 0xFFFE)}
# Scripts whose letters are drawn joined, in another order or from right to left. A PDF can store them in many wrong ways.
_JOINED = re.compile(
    f"[{chr(0x0590)}-{chr(0x08FF)}{chr(0xFB1D)}-{chr(0xFDFF)}{chr(0xFE70)}-{chr(0xFEFC)}{chr(0x0900)}-{chr(0x0DFF)}{chr(0x0E00)}-{chr(0x109F)}{chr(0x1780)}-{chr(0x17FF)}]"
)
_BROKEN = re.compile(r"\(cid:\d+\)|" + chr(0xFFFD))
# Tamil vowel signs that are drawn before their consonant. One that follows no letter shows that a text is stored as drawn.
_STORED_AS_DRAWN = re.compile(f"(?<![{chr(0xB95)}-{chr(0xBB9)}])[{chr(0xBC6)}-{chr(0xBC8)}]")
_DRAWN_FIRST = re.compile(f"([{chr(0xBC6)}-{chr(0xBC8)}])((?:{chr(0xB95)}{chr(0xBCD)}{chr(0xBB7)})|[{chr(0xB95)}-{chr(0xBB9)}])")
_LIGATURE = re.compile(f"[{chr(0xFB00)}-{chr(0xFB06)}]")  # "fi" drawn as one letter, and its relatives
_SIGNS = {0xFC: "✓", 0xFB: "✗", 0xFE: "☑", 0xFD: "☒", 0xA8: "☐", 0x6F: "☐", 0x71: "☐", 0x72: "☐", 0x78: "☒"}
_LOCKED = JobError("password_protected", "This file is protected by a password. Remove it and try again.")
_DAMAGED = JobError("file_damaged", "This PDF is damaged and could not be opened.")


def reading_order(text: str) -> str:
    """Many PDF writers store Tamil as it is drawn. Put such vowel signs back behind their consonant."""
    text = _LIGATURE.sub(lambda m: unicodedata.normalize("NFKC", m[0]), text)
    if _STORED_AS_DRAWN.search(text):
        text = _DRAWN_FIRST.sub(r"\2\1", text)
    return unicodedata.normalize("NFC", text)


def clear(text: str) -> bool:
    """Whether a paragraph has none of the letters that make a text layer doubtful."""
    return not _JOINED.search(text) and not _BROKEN.search(text)


_BROKEN_WORD = re.compile(r"([^\W_]+)-$")
_FIRST_WORD = re.compile(r"[^\W_]+")


# Behind these a hyphen can be all that tells two words apart: re-sign and resign, co-op and coop, pre-position and preposition.
_PREFIXES = {
    "re", "co", "pre", "pro", "anti", "non", "ex", "post", "semi", "multi", "sub", "self", "vice", "un", "pra", "pasca", "dwi",
    "ultra", "inter", "intra", "mid", "over", "under",
}  # fmt: skip


def _keeps_hyphen(left: str, right: str, known: set[str]) -> bool:
    """Whether a hyphen at the end of a line belongs to the word, as in re-sign, anti-rasuah or ibu-bapa. Without it such words
    say something else or are wrong, so it only goes when the document has the joined word elsewhere."""
    if not left[-1].islower() or not right[0].islower():
        return True  # a name or a number, such as Abdul-Rahman or 2024-001
    a, b = left.lower(), right.lower()
    return a in _PREFIXES or a + b not in known or f"{a}-{b}" in known


def _join_lines(lines: list[str], known: set[str] = frozenset()) -> str:  # type: ignore[assignment]
    out = ""
    for line in (" ".join(x.split()) for x in lines):
        if not line:
            continue
        broken, first = _BROKEN_WORD.search(out), _FIRST_WORD.match(line)
        if out.endswith(chr(0xAD)):
            out = out[:-1] + line
        elif broken and first:
            out = (out if _keeps_hyphen(broken[1], first[0], known) else out[:-1]) + line
        elif not out or (unspaced(out[-1]) and unspaced(line[0])):
            out += line
        else:
            out += " " + line
    return out


def _known_words(lines: list[str]) -> set[str]:
    """Words that no line break touches."""
    out: set[str] = set()
    broken = False
    for line in lines:
        words = line.split()
        if words:
            whole = words[broken : len(words) - words[-1].endswith(("-", chr(0xAD)))]
            out.update(w.strip(".,;:!?()\"'“”‘’").lower() for w in whole)
            broken = words[-1].endswith(("-", chr(0xAD)))
    return out


def _merge_wraps(boxes: list[dict], known: set[str]) -> list[dict]:
    """Rejoin a paragraph that the layout step cut in two: same left edge, next line, sentence not finished."""
    out: list[dict] = []
    for box in boxes:
        last = out[-1] if out else None
        if (
            last
            and "row" not in last
            and "row" not in box
            and abs(last["box"][0] - box["box"][0]) < 3
            and 0 <= box["box"][1] - last["box"][3] < last["line"] * 0.9
            and last["text"][-1:] not in ".!?:;。！？：；"
            and box["text"][:1].islower()
        ):
            a, b = last["box"], box["box"]
            last["text"] = _join_lines([last["text"], box["text"]], known)
            last["covert"] = [*last.get("covert", ()), *box.get("covert", ())]
            last["box"] = [min(a[0], b[0]), a[1], max(a[2], b[2]), b[3]]
            continue
        out.append(box)
    return out


_LEAST_SIDE = 5  # points; in a smaller picture there is neither a word nor a tick
_BARE = 30  # points: more than the space between the lines of a letter
_OUTLINES = 20  # as many curves on a page with hardly any text can be letters that were turned into drawings
_MOST_PICTURES = 300


def _walk(element) -> Iterator:
    """Everything on a page, also what sits inside form objects. Programs put stamps, headers or whole pages in those."""
    from pdfminer.layout import LTFigure

    for child in element:
        yield child
        if isinstance(child, LTFigure):
            yield from _walk(child)


def merge_boxes(boxes: list[list[float]]) -> list[list[float]]:
    """Boxes that touch become one. Scanners cut a page into strips."""
    joined = True
    while joined:
        joined = False
        for i, a in enumerate(boxes):
            for j in range(len(boxes) - 1, i, -1):
                b = boxes[j]
                if a[0] <= b[2] + 2 and b[0] <= a[2] + 2 and a[1] <= b[3] + 2 and b[1] <= a[3] + 2:
                    a[:] = [min(a[0], b[0]), min(a[1], b[1]), max(a[2], b[2]), max(a[3], b[3])]
                    del boxes[j]
                    joined = True
    return boxes


_SCAN_SHARE = 0.5  # of the page


def _turned(page) -> Callable[[float, float], tuple[float, float]]:
    """From the coordinates of a page as pdfium counts them to those of pdfminer, which turns the page first."""
    x0, y0, x1, y1 = page.get_mediabox()
    a, b, c, d, e, f = {
        90: (0, -1, 1, 0, -y0, x1),
        180: (-1, 0, 0, -1, x1, y1),
        270: (0, 1, -1, 0, y1, -x0),
    }.get(page.get_rotation(), (1, 0, 0, 1, -x0, -y0))
    return lambda x, y: (a * x + c * y + e, b * x + d * y + f)


def _crossings(page) -> list[tuple[float, float, float, float]]:
    """Where a reviewer struck out words with the tool of a PDF program."""
    import pypdfium2.raw as c

    out = []
    turned = _turned(page)
    for number in range(min(c.FPDFPage_GetAnnotCount(page), 2000)):
        note = c.FPDFPage_GetAnnot(page, number)
        if not note:
            continue
        try:
            if c.FPDFAnnot_GetSubtype(note) != c.FPDF_ANNOT_STRIKEOUT or c.FPDFAnnot_GetFlags(note) & 0b100010:
                continue
            quads = []
            for at in range(min(c.FPDFAnnot_CountAttachmentPoints(note), 500)):
                quad = c.FS_QUADPOINTSF()
                if c.FPDFAnnot_GetAttachmentPoints(note, at, quad):
                    quads.append([(quad.x1, quad.y1), (quad.x2, quad.y2), (quad.x3, quad.y3), (quad.x4, quad.y4)])
            frame = c.FS_RECTF()
            if not quads and c.FPDFAnnot_GetRect(note, frame):
                quads = [[(frame.left, frame.bottom), (frame.right, frame.top)]]
            for corners in quads:
                xs, ys = zip(*(turned(x, y) for x, y in corners), strict=True)
                out.append((min(xs), min(ys), max(xs), max(ys)))
        finally:
            c.FPDFPage_CloseAnnot(note)
    return out


_SHARP = 2.0  # pixels for each point, enough for the lines of small letters
_LEAST_CHANGE = 24  # of 255: what a letter has to change where it stands
_MOST_CHANGE = 60  # of 255: what differs more behind a letter has no single colour
_LEAST_LETTER = 1.3  # points: lower letters are dust
_SMALL_PART = 0.25  # of a letter, that one of another text can cover
_MOST_LAYERS = 6  # of texts that lie on one another


@dataclass
class _Letter:
    char: str
    text: int  # the number of the text that it is a part of
    ink: tuple[int, ...] | None
    box: tuple[float, float, float, float]
    at: tuple[float, float]  # where the pen begins
    size: float  # of its font
    middle: tuple[float, float] = (0, 0)
    seen: bool = True
    again: bool = False  # something is seen here of texts that pdfium has no letters of


_DOTS = "._…·"


def _overlaid(letters: list[_Letter]) -> tuple[dict[int, int], set[int], bool]:
    """A layer for each text of a page, so that none touches another one of its layer, the letters that later ones of about the
    same size cover, and whether two letters of different texts share more than a small part of their place. The same letter at
    nearly the same place is one, drawn twice to look bold."""
    layer: dict[int, int] = {}
    named = False
    cells: dict[tuple[int, int], list[int]] = {}
    under: Counter[int] = Counter()
    beside: dict[int, set[int]] = {}
    order = sorted(range(len(letters)), key=lambda n: letters[n].text)
    for n in order:
        one = letters[n]
        x0, y0, x1, y1 = one.box
        if (x1 - x0) * (y1 - y0) <= 0:
            continue
        own = one.char in _DOTS or unicodedata.category(one.char)[0] == "M"  # dots to write on, and signs over a letter
        near = set()
        for cell in itertools.product(range(int(x0 // 12), int(x1 // 12) + 1), range(int(y0 // 12), int(y1 // 12) + 1)):
            some = cells.setdefault(cell, [])
            near.update(some[-200:])
            some.append(n)
        for m in near:
            other = letters[m]
            a, b, d, e = other.box
            wide, high = min(x1, d) - max(x0, a), min(y1, e) - max(y0, b)
            shared = max(0.0, wide) * max(0.0, high)
            place = (d - a) * (e - b)
            joins = own or other.char in _DOTS or unicodedata.category(other.char)[0] == "M"
            if other.text == one.text or min(wide, high) <= -0.5 * joins:  # one point of the picture can hold both
                continue
            if other.char == one.char and math.dist(other.at, one.at) <= 0.12 * one.size:
                continue
            beside.setdefault(one.text, set()).add(other.text)
            if joins:
                continue
            named = named or shared > _SMALL_PART * min(place, (x1 - x0) * (y1 - y0))
            if 0.5 <= (y1 - y0) / (e - b) <= 2:
                under[m] += round(100 * shared / place)
    for text in sorted(beside):
        taken = {layer.get(other, 0) for other in beside[text]}
        layer[text] = next(n for n in range(_MOST_LAYERS + 1) if n not in taken or n == _MOST_LAYERS)
    return layer, {n for n, share in under.items() if share >= 50}, named


def _hidden(document, number: int) -> tuple[list[_Letter], bool, list[tuple[float, float, float, float]]]:
    """The letters of a page and whether anybody can see them, whether texts lie on one another, and the places that a reviewer
    struck out. How letters can be hidden has no end: in the colour behind them, under a box, a picture, a remark or other words
    that were drawn over them, without ink, cut off, outside of the page. So the page is drawn without its text, and with each
    layer of it by itself. A letter that changes nothing, or less than half of its height or width, or whose colour is hardly
    another one than that of its place, is not seen. `number` counts from 1; places are in points from the bottom left corner."""
    import ctypes

    import pypdfium2
    import pypdfium2.raw as c
    from PIL import ImageChops

    try:
        page = document[number - 1]
    except (pypdfium2.PdfiumError, IndexError):
        return [], False, []
    turned, crossed = _turned(page), _crossings(page)
    reader = page.get_textpage()
    scale = min(_SHARP, MAX_SIDE / max(page.get_width(), page.get_height(), 1))
    # The number of each text in the order in which they are drawn; its colour and how strong it is, where that is all of it.
    texts: dict[int, tuple[int, tuple[int, ...] | None]] = {}
    modes = []
    red, green, blue, strength = (ctypes.c_uint() for _ in range(4))
    for thing in page.get_objects(filter=[c.FPDF_PAGEOBJ_TEXT], max_depth=8):
        mode = c.FPDFTextObj_GetTextRenderMode(thing)
        known = mode == c.FPDF_TEXTRENDERMODE_FILL and c.FPDFPageObj_GetFillColor(thing, red, green, blue, strength)
        ink = (red.value, green.value, blue.value, strength.value) if known else None
        texts[ctypes.addressof(thing.raw.contents)] = len(modes), ink
        modes.append((thing, mode))
    letters: list[_Letter] = []
    room = c.FS_RECTF()
    x0, x1, y0, y1, x, y = (ctypes.c_double() for _ in range(6))
    for at in range(reader.count_chars()):
        thing, code = c.FPDFText_GetTextObject(reader, at), c.FPDFText_GetUnicode(reader, at)
        if not thing or code <= 32 or 0xD800 <= code < 0xE000 or code > 0x10FFFF:
            continue
        c.FPDFText_GetCharBox(reader, at, x0, x1, y0, y1)
        c.FPDFText_GetCharOrigin(reader, at, x, y)
        text, ink = texts.get(ctypes.addressof(thing.contents), (0, None))
        box = x0.value, y0.value, x1.value, y1.value
        c.FPDFText_GetLooseCharBox(reader, at, room)
        size = max(room.right - room.left, room.top - room.bottom)
        letters.append(_Letter(chr(code), text, ink, box, (x.value, y.value), size))
    layer, covered, named = _overlaid(letters)
    known_texts = {one.text for one in letters}  # pdfium leaves out letters that lie on the same ones

    def drawn(shown: int):
        for n, (thing, mode) in enumerate(modes):
            now = mode if (layer.get(n, 0) if n in known_texts else -1) == shown else c.FPDF_TEXTRENDERMODE_INVISIBLE
            c.FPDFTextObj_SetTextRenderMode(thing, now)
        return page.render(scale=scale).to_pil().convert("RGB")

    empty = drawn(-2)
    changes = []
    for shown in [*range(max(layer.values(), default=0) + 1), *([-1] if len(known_texts) < len(modes) else [])]:
        parts = ImageChops.difference(drawn(shown), empty).split()
        change = ImageChops.lighter(ImageChops.lighter(parts[0], parts[1]), parts[2])
        changes.append(change.point(lambda v: 255 * (v >= _LEAST_CHANGE)))
    wide, high = empty.size
    across, down = ctypes.c_int(), ctypes.c_int()

    def on_picture(x: float, y: float) -> tuple[float, float]:
        c.FPDF_PageToDevice(page, 0, 0, wide * 16, high * 16, 0, x, y, across, down)
        return across.value / 16, down.value / 16

    for n, one in enumerate(letters):
        a, b, d, e = one.box
        one.middle, one.at = turned((a + d) / 2, (b + e) / 2), turned(*one.at)
        if d <= a or e <= b:  # the font does not say how large it is
            continue
        corners = on_picture(a, b), on_picture(d, e)
        (left, right), (top, bottom) = (sorted(p[i] for p in corners) for i in (0, 1))
        box = max(0, int(left)), max(0, int(top)), min(wide, int(right) + 1), min(high, int(bottom) + 1)
        inside = box[0] < box[2] and box[1] < box[3]
        one.again = inside and len(known_texts) < len(modes) and bool(changes[-1].crop(box).getbbox())
        visible = n not in covered and inside
        if visible:
            some = changes[layer.get(one.text, 0)].crop(box).getbbox() or (0, 0, -1, -1)
            visible = 2 * (some[2] - some[0]) + 2 >= right - left and 2 * (some[3] - some[1]) + 2 >= bottom - top and some[2] > 0
        if visible and one.char.isalnum():
            visible = max(bottom - top, right - left) >= _LEAST_LETTER * scale
        if visible and one.ink:
            behind = empty.crop(box)
            if all(low >= top_ - _MOST_CHANGE for low, top_ in behind.getextrema()):
                back = behind.resize((1, 1)).getpixel((0, 0))
                mixed = tuple((i * one.ink[3] + b * (255 - one.ink[3])) // 255 for i, b in zip(one.ink[:3], back, strict=True))
                visible = not hard_to_see(mixed, back)
        one.seen = visible
    reader.close()
    page.close()
    return letters, named, crossed


def _goes_on(last, char) -> bool:
    """Whether a letter is the next one of a text, whichever way the text runs."""
    a, b = char.matrix[:2]
    long = math.hypot(a, b) or 1
    a, b = a / long, b / long
    x, y = char.matrix[4] - last.matrix[4], char.matrix[5] - last.matrix[5]
    size = max(char.size, char.width) if abs(b) > abs(a) else char.size
    room = x * a + y * b - abs(a) * last.width - abs(b) * last.height
    return abs(y * a - x * b) <= 0.3 * size and -0.3 * size <= room <= size


def _words(chars: list) -> Iterator[list]:
    """The letters of each word that was drawn by itself. Letters that were drawn one by one can still be one word."""
    drawn = [list(some) for _, some in itertools.groupby(chars, key=lambda char: char.said)]
    word: list = []
    for before, some in itertools.pairwise([[], *drawn]):
        if word and not (len(before) == len(some) == 1 and _goes_on(before[0], some[0])):
            yield word
            word = []
        for char in some:
            if char.get_text().strip():
                word.append(char)
            elif word:
                yield word
                word = []
    if word:
        yield word


def _unseen(chars: list, letters: list[_Letter]) -> tuple[set[int], set[int], bool]:
    """Which of pdfminer's letters nobody can see, and which are there a second time to make a word bold, by their id. Both
    programs have the letters in the order in which they are drawn, so of several at one place the first is the first. The last:
    whether a part of a word was drawn again, such as 500 and 1500 over it. That is another amount and no bold one."""
    cells: dict[tuple[int, int], list[_Letter]] = {}
    for one in sorted(letters, key=lambda one: one.text):
        for place in {(int(one.at[0] // 10), int(one.at[1] // 10)), (int(one.middle[0] // 10), int(one.middle[1] // 10))}:
            cells.setdefault(place, []).append(one)
    unseen: set[int] = set()
    used: set[int] = set()
    partner, same_as = {}, {}  # the first of pdfminer's letters for one of pdfium's, and that one
    before: dict[tuple[int, int], list] = {}  # what was drawn so far
    runs: list[list] = []  # letters that follow one another
    pairs, left_out = [], []
    twice: set[int] = set()
    first_of: dict[int, list] = {}  # what a letter was drawn over
    for char in chars:
        x, y = char.matrix[4:6]
        text = char.get_text()
        corners = (int(min(x - 1, char.x0) // 10), int(min(y - 1, char.y0) // 10)), (int(char.x1 // 10), int(char.y1 // 10))
        around = [*itertools.product(range(corners[0][0], corners[1][0] + 1), range(corners[0][1], corners[1][1] + 1))][:400]
        last = runs[-1][-1] if runs else None
        if not last or not _goes_on(last, char):
            runs.append([])
        runs[-1].append(char)
        if text.strip():
            near = [one for cell in around for one in cells.get(cell, ())]
            some = [one for one in near if math.dist(one.at, (x, y)) <= 1]
            some = some or [one for one in near if char.x0 <= one.middle[0] <= char.x1 and char.y0 <= one.middle[1] <= char.y1]
            if some:
                ranks = [(round(5 * math.dist(one.at, (x, y))), one.char != text) for one in some]
                best = [one for one, rank in zip(some, ranks, strict=True) if rank == min(ranks)]
                best = sorted({id(one): one for one in best}.values(), key=lambda one: one.text)
                one = next((one for one in best if id(one) not in used), None)
                if not one or math.dist(one.at, (x, y)) > 1 or one.char != text:
                    left_out.append((char, runs[-1]))
                one = one or best[-1]
                used.add(id(one))
                partner.setdefault(id(one), char)
                same_as[id(char)] = one
                if not one.seen:
                    unseen.add(id(char))
        for other, run in {id(o): (o, r) for cell in around for o, r in before.get(cell, ())}.values():
            room = min(0.15 * char.size, 0.5 * char.width)
            same = other.get_text() == text and math.dist(other.matrix[4:6], (x, y)) < room
            over = min(other.x1, char.x1) - max(other.x0, char.x0) > _SMALL_PART * min(other.width, char.width)
            over = over and min(other.y1, char.y1) - max(other.y0, char.y0) > _SMALL_PART * min(other.height, char.height)
            if run is not runs[-1] and over and text.strip():
                pairs.append((run, runs[-1]))
            if same and id(other) not in unseen and id(char) not in unseen:
                twice.add(id(char))
                first_of.setdefault(id(char), []).append(other)
        for cell in around:
            before.setdefault(cell, []).append((char, runs[-1]))
    # pdfium leaves out some letters where others are. They are as the rest of their text.
    away = {id(char) for char, _ in left_out}
    for char, run in left_out:
        rest = {id(other) in unseen for other in run if other.get_text().strip() and id(other) not in away}
        one = same_as[id(char)]
        if rest:
            (unseen.discard if False in rest else unseen.add)(id(char))
        elif one.again and partner[id(one)] is not char and one.char == char.get_text():  # the same text again
            unseen -= {id(char), id(partner[id(one)])}
            twice.add(id(char))
    # A text whose place another one took is hidden also where both have the same letter.
    for first, second in {(id(a), id(b)): (a, b) for a, b in pairs}.values():
        for char in first if any(id(char) in unseen for char in first) else ():
            for other in second:
                if other.get_text() == char.get_text() and math.dist(other.matrix[4:6], char.matrix[4:6]) < 0.5 * char.size:
                    unseen.add(id(char))
                    twice.discard(id(other))
    parted = False
    for word in _words(chars) if twice else ():
        again = [char for char in word if id(char) in twice]
        if again and any(id(char) not in twice and id(char) not in unseen and _CORE.match(char.get_text()) for char in word):
            parted = True
            twice.difference_update(map(id, again))
            unseen.update(id(other) for char in again for other in first_of.get(id(char), ()))
    return unseen, twice, parted


_CORE = re.compile(r"[\w+()−-]")


def _pages(path: str) -> Iterator:
    """The pages with everything on them in the order in which it is drawn."""
    from pdfminer.converter import PDFPageAggregator
    from pdfminer.pdfinterp import PDFPageInterpreter, PDFResourceManager
    from pdfminer.pdfpage import PDFPage

    class Numbered(PDFPageAggregator):
        """Each letter knows with which others it was drawn."""

        said = 0

        def render_string(self, *args) -> None:
            self.said += 1
            super().render_string(*args)

        def render_char(self, *args) -> float:
            wide = super().render_char(*args)
            self.cur_item._objs[-1].said = self.said
            return wide

    with open(path, "rb") as source:
        manager = PDFResourceManager()
        device = Numbered(manager)
        interpreter = PDFPageInterpreter(manager, device)
        for page in PDFPage.get_pages(source):
            interpreter.process_page(page)
            yield device.get_result()


def _raise(chars: list) -> None:
    """A small figure that stands higher than the one before it, such as the mark of a footnote, is no digit of it: 12,000^1."""
    last = None
    raised = False
    for char in chars:
        text = char.get_text()
        if not text.strip() or not _upright(char):
            last, raised = None, False
            continue
        if last is not None and text.isdigit():
            up, small = char.matrix[5] - last.matrix[5], char.size / max(last.size, 0.1)
            beside = -0.2 * last.size <= char.x0 - last.x1 <= 0.35 * last.size
            before = last.get_text()[-1:]
            if beside and not raised and (before.isalnum() or before in "%)]\"'”’.,") and (
                (small <= 0.87 and up >= 0.12 * last.size)
                or (small <= 1.02 and 0.28 * last.size <= up <= 0.8 * last.size)
                or (small <= 0.75 and abs(up) < 0.12 * last.size and before.isdigit())
            ):
                char._text = "^" + text
                raised = True
                last = char
                continue
            raised = raised and beside and abs(small - 1) < 0.05
        else:
            raised = False
        last = char


def _boxes_of(found: list, height: float) -> list[list[dict]]:
    """The rows of tables as boxes, those of each table by themselves."""
    out = []
    for table in found:
        rows = []
        for cells in (row.cells for row in table.rows):
            runs = [run for cell in cells for run in cell]
            top, bottom = max(r.y1 for r in runs), min(r.y0 for r in runs)
            box = [min(r.x0 for r in runs), height - top, max(r.x1 for r in runs), height - bottom]
            lines = [run.get_text() for run in runs]
            rows.append({"lines": lines, "box": box, "line": runs[0].height, "of": runs, "row": [len(cell) for cell in cells]})
        out.append(rows)
    return out


def _areas(chars: list, shapes: list, width: float) -> list:
    try:
        return columns.find(chars, shapes, width)
    except Exception:  # no layout may keep a file from being read
        return []


def _side(areas: list, one) -> tuple[int, int]:
    return columns.side(areas, (one.x0 + one.x1) / 2, one.matrix[5] if hasattr(one, "matrix") else (one.y0 + one.y1) / 2)


def _by_side(boxes: list[dict], areas: list, height: float) -> dict[tuple[int, int], list[dict]]:
    """The boxes of a page by their place in the order of reading. One that goes over the border of a column is cut there."""
    if not any(area.sure for area in areas):
        return {(0, 3): boxes}
    out: dict[tuple[int, int], list[dict]] = {}
    for box in boxes:
        parts: dict[tuple[int, int], list[int]] = {}
        for n, line in enumerate(box["of"]):
            letters = [one for one in line if hasattr(one, "matrix")]
            parts.setdefault(_side(areas, letters[0] if letters else line), []).append(n)
        for at, some in parts.items():
            of = [box["of"][n] for n in some]
            place = [min(x.x0 for x in of), height - max(x.y1 for x in of), max(x.x1 for x in of), height - min(x.y0 for x in of)]
            cut = {"lines": [box["lines"][n] for n in some], "box": place, "line": of[0].height, "of": of}
            out.setdefault(at, []).append(box | cut)
    return {at: _down(some) if at[1] < 3 else some for at, some in out.items()}


def _down(boxes: list[dict]) -> list[dict]:
    """The boxes of one column from top to bottom. Pieces of one line, which stand far apart in justified text, come together."""
    out: list[dict] = []
    for box in sorted(boxes, key=lambda b: (b["box"][1], b["box"][0])):
        last = out[-1] if out else None
        if last is None or not any(abs(a.y0 - b.y0) < 0.35 * a.height for a in last["of"] for b in box["of"]):
            out.append(box)
            continue
        both = sorted(zip(last["of"] + box["of"], last["lines"] + box["lines"], strict=True), key=lambda one: -one[0].y0)
        rows: list[list] = []
        for one in both:
            if rows and rows[-1][0][0].y0 - one[0].y0 < 0.35 * one[0].height:
                rows[-1].append(one)
            else:
                rows.append([one])
        inline = [one for row in rows for one in sorted(row, key=lambda one: one[0].x0)]
        last["of"], last["lines"] = [one for one, _ in inline], [text for _, text in inline]
        a, b = last["box"], box["box"]
        last["box"] = [min(a[0], b[0]), min(a[1], b[1]), max(a[2], b[2]), max(a[3], b[3])]
    return out


def _placed(boxes: list[dict], rows: list[dict]) -> list[dict]:
    """The boxes of a page with a table at its place: behind what stands above it, and before what stands below it."""
    left, right = min(r["box"][0] for r in rows), max(r["box"][2] for r in rows)
    top = rows[0]["box"][1]
    over = [n for n, b in enumerate(boxes) if min(b["box"][2], right) > max(b["box"][0], left)]
    above = [n for n in over if _middle(boxes[n]) <= top]
    at = max(above) + 1 if above else min(over, default=len(boxes))
    return [*boxes[:at], *rows, *boxes[at:]]


def _middle(box: dict) -> float:
    return (box["box"][1] + box["box"][3]) / 2


def _row_text(box: dict, known: set[str]) -> str:
    """The cells of a row between bars. Nothing between two bars is an empty cell."""
    lines, cells = iter(box["lines"]), []
    for count in box["row"]:
        cells.append(tables.escaped(_join_lines([next(lines) for _ in range(count)], known)))
    return tables.BAR.join(cells).strip()


def _without(container, some: set[int]) -> None:
    from pdfminer.layout import LTFigure

    container._objs = [one for one in container if id(one) not in some]
    for one in container:
        if isinstance(one, LTFigure):
            _without(one, some)


def _strokes(everything: list) -> list[tuple[float, float, float]]:
    """Thin level lines of a page: left, right and height."""
    from pdfminer.layout import LTCurve

    level = [e for e in everything if isinstance(e, LTCurve) and e.x1 - e.x0 > 3 * max(e.y1 - e.y0, 0.5) and e.y1 - e.y0 < 3]
    return [(e.x0, e.x1, (e.y0 + e.y1) / 2) for e in level]


def _odd_letters(line, strokes: list, crossed: list, behind: set[int]) -> tuple[set[int], set[int]]:
    """The letters of a line that are struck out, and those that nobody can see, by their number."""
    from pdfminer.layout import LTChar

    letters = [(n, c) for n, c in enumerate(line) if isinstance(c, LTChar)]
    struck: set[int] = set()
    for left, right, height in strokes:
        through = [
            (n, c)
            for n, c in letters
            if left <= (c.x0 + c.x1) / 2 <= right and 0.28 <= (height - c.y0) / max(c.y1 - c.y0, 0.1) <= 0.68
        ]
        # A line of a table or a drawing goes on beyond the words.
        room = 1.5 * line.height
        if through and left >= through[0][1].x0 - room and right <= through[-1][1].x1 + room:
            struck.update(n for n, _ in through)
    for n, c in letters:
        x, y = (c.x0 + c.x1) / 2, (c.y0 + c.y1) / 2
        if any(a <= x <= b and low <= y <= high for a, low, b, high in crossed):
            struck.add(n)
    return struck, {n for n, c in letters if id(c) in behind}


def _upright(char) -> bool:
    return char.matrix[0] > abs(char.matrix[1])


def _runs_level(lines: list) -> bool | None:
    """Whether the letters of a box stand upright. pdfminer reads other lines letter by letter, some of them backwards."""
    from pdfminer.layout import LTChar

    letters = [_upright(c) for line in lines for c in line if isinstance(c, LTChar) and c.get_text().strip()]
    return 2 * sum(letters) > len(letters) if letters else None


def _other_ways(document, number: int, height: float) -> list[dict]:
    """The lines of a page that run up, down or upside down, in the order in which the file has them."""
    import ctypes

    import pypdfium2
    import pypdfium2.raw as c

    try:
        page = document[number - 1]
    except (pypdfium2.PdfiumError, IndexError):
        return []
    turned = _turned(page)
    zero, one, two = turned(0, 0), turned(1, 0), turned(0, 1)
    letters = page.get_textpage()
    x0, x1, y0, y1 = (ctypes.c_double() for _ in range(4))
    way = c.FS_MATRIX()
    out: list[dict] = []
    last: tuple[float, float] | None = None
    for at in range(letters.count_chars()):
        sign = c.FPDFText_GetUnicode(letters, at)
        letter = chr(sign) if 0 < sign < 0x110000 and not 0xD800 <= sign < 0xE000 else ""
        if sign <= 32 or not c.FPDFText_GetMatrix(letters, at, way):
            if last and out[-1]["lines"] and letter:
                out[-1]["lines"][-1] += " " if sign == 32 else ""
                last = None if sign in (10, 13) else last
            continue
        along = way.a * (one[0] - zero[0]) + way.b * (two[0] - zero[0]), way.a * (one[1] - zero[1]) + way.b * (two[1] - zero[1])
        if along[0] > abs(along[1]):
            last = None
            continue
        c.FPDFText_GetCharBox(letters, at, x0, x1, y0, y1)
        a, b = turned(x0.value, y0.value), turned(x1.value, y1.value)
        box = [min(a[0], b[0]), height - max(a[1], b[1]), max(a[0], b[0]), height - min(a[1], b[1])]
        if last is None:
            out.append({"lines": [""], "box": box, "line": 10, "of": [], "turned": True})
        old, last = out[-1]["box"], along
        out[-1]["lines"][-1] += letter
        out[-1]["box"] = [min(old[0], box[0]), min(old[1], box[1]), max(old[2], box[2]), max(old[3], box[3])]
    letters.close()
    page.close()
    return out


def _other_ways_apart(chars: list, unseen: set[int], twice: set[int], height: float) -> list[dict]:
    """The same for a page on which some words cannot be seen. pdfium leaves out letters that lie on others, and what is hidden
    has to be a text of its own."""
    out: list[dict] = []
    last = None
    for char in chars:
        if _upright(char) or id(char) in twice:
            last = last if id(char) in twice else None
            continue
        covert = id(char) in unseen
        box = [char.x0, height - char.y1, char.x1, height - char.y0]
        if not last or not _goes_on(last, char) or (char.get_text().strip() and covert != out[-1].get("hidden", covert)):
            out.append({"lines": [""], "box": box, "line": 10, "of": [], "turned": True})
        elif math.dist(char.matrix[4:6], last.matrix[4:6]) > 1.2 * max(last.width, last.height) and last.get_text().strip():
            out[-1]["lines"][-1] += " "
        if char.get_text().strip():
            out[-1]["hidden"] = covert
        old, last = out[-1]["box"], char
        out[-1]["lines"][-1] += char.get_text()
        out[-1]["box"] = [min(old[0], box[0]), min(old[1], box[1]), max(old[2], box[2]), max(old[3], box[3])]
    return [one for one in out if one["lines"][0].strip()]


def _parted(line, struck: set[int], unseen: set[int]) -> tuple[str, str]:
    """What a line shows, with signs around what is struck out, and what it hides."""
    shown, covert, crossing = "", "", ""
    before: float | None = None
    items = list(line)
    for n, char in enumerate(items):
        text = clean(char.get_text())
        # A space belongs to the letters on both sides of it.
        around = {n - 1, n + 1} if not text.strip() else {n}
        if around & unseen and (n in unseen or around <= unseen | {-1, len(items)}):
            covert += (" " if covert and before is not None and getattr(char, "x0", before) < before else "") + text
            before = getattr(char, "x0", before)  # what begins again further left is another text
        elif n in struck or (around & struck and around <= struck):
            crossing += text
            continue
        else:
            shown += (struck_out(crossing) if crossing else "") + text
            crossing = ""
            covert += " " if covert and not covert.endswith(" ") else ""
    return shown + (struck_out(crossing) if crossing else ""), covert


def _covered(page, pictures: list) -> bool:
    """Whether a picture covers most of the page."""
    for x0, y0, x1, y1 in merge_boxes([[p.x0, p.y0, p.x1, p.y1] for p in pictures]):
        width, height = min(x1, page.width) - max(x0, 0), min(y1, page.height) - max(y0, 0)
        if width > 0 and height > 0 and width * height >= _SCAN_SHARE * page.width * page.height:
            return True
    return False


def _holds(box: list[float], letters: list[tuple[float, float]]) -> bool:
    return any(box[0] <= x <= box[2] and box[1] <= y <= box[3] for x, y in letters)


def _insets(page, pictures: list, lines: list, inventory: bool = False) -> list[dict]:
    """Places (left, top, right, bottom) of larger pictures. Where text lies over one, `bare` holds the stretches without any:
    a picture with text all over it has none, a scan with a stamp or a letterhead behind a letter has."""
    out = []
    # By their size and by the picture in the file, so that a logo at another place of another page is known again.
    kinds = [(p, [getattr(p.stream, "objid", None), round(p.width), round(p.height)]) for p in pictures]
    for x0, y0, x1, y1 in merge_boxes([[p.x0, p.y0, p.x1, p.y1] for p in pictures]):
        inside = [(p, kind) for p, kind in kinds if x0 <= (p.x0 + p.x1) / 2 <= x1 and y0 <= (p.y0 + p.y1) / 2 <= y1]
        whole = x0 >= -1 and y0 >= -1 and x1 <= page.width + 1 and y1 <= page.height + 1
        x0, y0, x1, y1 = max(x0, 0), max(y0, 0), min(x1, page.width), min(y1, page.height)
        if min(x1 - x0, y1 - y0) < _LEAST_SIDE:
            continue
        inset: dict = {"box": [x0, page.height - y1, x1, page.height - y0]}
        if whole and len(inside) == 1:
            picture, kind = inside[0]
            if kind[0]:
                inset["same"] = kind
            if inventory and (raw := picture.stream.get_rawdata()):
                inset["original_sha256"] = hashlib.sha256(raw).hexdigest()
        if inventory:
            out.append(inset)
            continue
        over = [t for t in lines if x0 <= (t.x0 + t.x1) / 2 <= x1 and y0 <= (t.y0 + t.y1) / 2 <= y1]
        if sum(len(t.get_text().strip()) for t in over) >= _LITTLE_TEXT:
            bare, free, at = [], 0.0, y0
            for low, high in [*sorted((t.y0, t.y1) for t in over), (y1, y1)]:
                if low - at >= _BARE:
                    bare.append([x0, page.height - low, x1, page.height - at])
                free += max(0.0, low - at)
                at = max(at, high)
            if not bare:
                continue
            inset |= {"bare": bare, "mostly": free > (y1 - y0) / 2 or len(bare) > 2}
        out.append(inset)
    return sorted(out, key=lambda i: (i["box"][1], i["box"][0]))


# Shapes that can be a box, an option or a mark ---------------------------------------------------------------------------------
# What they mean is not worked out: how a tick is drawn has no end. The page goes to ocr as a picture and is named in a warning.

_BOX = 5, 45  # points: the smallest and the largest side of a tick box
_MOST_PICTURE = 24  # of one that is a picture; larger ones are logos and photographs, which are read by themselves
_WIDE = 180  # points: a frame of this size stands around a part of the page, and not around an answer
_BULLET = 7  # full squares or dots up to this size, all alike, stand before the lines of a list
_THIN = 3  # what is thinner is a line
_LEVEL = 0.5  # points by which a long level or upright line may be off; short ones less, for a ring can be made of them
_DUST = 1  # points: what is smaller is no drawing by itself
_BESIDE = 3  # points between two cells of a table
_MOST_MARKS = 40  # drawings on a page; a page with more is read from its picture
_CROSSES = set("xX✓✔✗✘×√/")  # typed into a drawn box


def _points(shape) -> list[tuple[float, float]]:
    """All points of a drawn line, also those that a curve only bends towards."""
    return [p for step in getattr(shape, "original_path", None) or () for p in step[1:]] or getattr(shape, "pts", None) or []


def _extent(shape) -> list[float]:
    """The room that a drawing can take. The reader only gives the ends of its curves, so a wave or a ring can look flat."""
    points = [(shape.x0, shape.y0), (shape.x1, shape.y1), *_points(shape)]
    return [min(x for x, _ in points), min(y for _, y in points), max(x for x, _ in points), max(y for _, y in points)]


def _frame(shape, box: list[float]) -> bool:
    """Whether all of a drawn line runs along the sides of a box, as with squares, round corners and circles."""
    x0, y0, x1, y1 = box
    room = max(1.0, min(8.0, min(x1 - x0, y1 - y0) * 0.3))
    return all(min(abs(x - x0), abs(x - x1)) <= room or min(abs(y - y0), abs(y - y1)) <= room for x, y in _points(shape))


def _bent(shape) -> bool:
    """Whether a drawing has a curve, or a line that is neither level nor upright. Only level and upright lines and closed plain
    rectangles are harmless by themselves."""
    path = getattr(shape, "original_path", None) or ()
    if not path:  # only its ends are known
        points = list(getattr(shape, "pts", None) or [])
        path = [("m", points[0]), *(("l", p) for p in points[1:])] if points else ()
    first = last = None
    # A side of a frame, whose ends are cut off at a slant where it meets the next one.
    side = shape.fill and 4 <= len(path) <= 6 and min(shape.x1 - shape.x0, shape.y1 - shape.y0) <= _THIN
    for step in path:
        if step[0] in ("c", "v", "y"):
            return True
        here = first if step[0] == "h" else step[-1]
        if step[0] == "m":
            first = here
        elif here and last:
            along, across = sorted((abs(here[0] - last[0]), abs(here[1] - last[1])))[::-1]
            if across > min(_LEVEL, 0.05 + along / 50) and not (side and along <= _THIN):
                return True
        last = here
    return False


def _alike(a: list[float], b: list[float]) -> bool:
    return all(abs(p - q) <= 5 for p, q in zip(a, b, strict=True))


def _widgets(page) -> list[tuple[float, float, float, float]]:
    """Where the fields of a form are. forms.py reads what they hold."""
    import pypdfium2.raw as c

    out = []
    turned = _turned(page)
    for number in range(min(c.FPDFPage_GetAnnotCount(page), 5000)):
        note = c.FPDFPage_GetAnnot(page, number)
        if not note:
            continue
        frame = c.FS_RECTF()
        if c.FPDFAnnot_GetSubtype(note) == c.FPDF_ANNOT_WIDGET and c.FPDFAnnot_GetRect(note, frame):
            (a, b), (d, e) = turned(frame.left, frame.bottom), turned(frame.right, frame.top)
            out.append((min(a, d), min(b, e), max(a, d), max(b, e)))
        c.FPDFPage_CloseAnnot(note)
    return out


def _lined(everything: list) -> list[list[float]]:
    """Boxes made of four single lines. Those that are divided by lines, or whose corners
    meet further ones, are tables and their cells."""
    from pdfminer.layout import LTLine, LTRect

    level: list[tuple[float, float, float]] = []  # where it is, and its ends
    upright: list[tuple[float, float, float]] = []
    for e in everything:
        if isinstance(e, (LTLine, LTRect)) and min(e.x1 - e.x0, e.y1 - e.y0) < _THIN:
            if e.x1 - e.x0 >= e.y1 - e.y0:
                level.append(((e.y0 + e.y1) / 2, e.x0, e.x1))
            else:
                upright.append(((e.x0 + e.x1) / 2, e.y0, e.y1))

    def through(some: list[tuple[float, float, float]], at: float, along: float) -> int:
        return sum(abs(place - at) <= 1.5 and low - 1.5 <= along <= high + 1.5 for place, low, high in some)

    short = [one for one in level if _BOX[0] <= one[2] - one[1] <= _WIDE][:400]
    out = []
    for y0, x0, x1 in short:
        for y1, a, b in short:
            if abs(a - x0) > 1.5 or abs(b - x1) > 1.5 or not _BOX[0] <= y1 - y0 <= _WIDE:
                continue
            corners = [(x, y) for x in (x0, x1) for y in (y0, y1)]
            split = any(y0 + 2 < at < y1 - 2 and low - 1.5 <= x0 and high + 1.5 >= x1 for at, low, high in level)
            split = split or any(x0 + 2 < at < x1 - 2 and low - 1.5 <= y0 and high + 1.5 >= y1 for at, low, high in upright)
            if not split and all(through(level, y, x) == through(upright, x, y) == 1 for x, y in corners):
                out.append([x0, y0, x1, y1])
    return out


def _in_a_row(boxes: list[list[float]]) -> list[bool]:
    """Which boxes stand side by side or on one another, like the cells of a table and the squares for the letters of a name."""
    sides: dict[tuple[int, int], list[tuple[float, float]]] = {}
    for x0, y0, x1, y1 in boxes:
        sides.setdefault((0, round(x0)), []).append((y0, y1))
        sides.setdefault((1, round(y0)), []).append((x0, x1))
        sides.setdefault((2, round(x1)), []).append((y0, y1))
        sides.setdefault((3, round(y1)), []).append((x0, x1))

    def meets(side: int, at: float, step: int, low: float, high: float) -> bool:
        near = (sides.get((side, round(at) + step * n), ()) for n in range(_BESIDE + 1))
        return any(min(high, b) - max(low, a) > 0.8 * min(high - low, b - a) for some in near for a, b in some[:50])

    return [
        meets(2, x0, -1, y0, y1) or meets(0, x1, 1, y0, y1) or meets(3, y0, -1, x0, x1) or meets(1, y1, 1, x0, x1)
        for x0, y0, x1, y1 in boxes
    ]


def _patterned(shape) -> bool:
    """Whether an area or a line is filled with a drawing, or with a colour that runs, instead of a colour."""
    colours = (shape.fill and shape.non_stroking_color, shape.stroke and shape.stroking_color)
    return any(isinstance(c, str) or (isinstance(c, (tuple, list)) and any(isinstance(p, str) for p in c)) for c in colours)


def _cut_out(sheet) -> int:
    """How many areas get their shape from something else than their own outline: from an edge along which they are cut off, from
    a colour that runs, or from a pen that is broader than its line is long."""
    import ctypes

    import pypdfium2.raw as c

    x, y, width = (ctypes.c_float() for _ in range(3))

    def bent(count: int, part: Callable) -> bool:
        """The same as _bent, for an edge."""
        last = first = None
        places, slanting = [], False
        for at in range(min(count, 200)):
            step = part(at)
            kind = c.FPDFPathSegment_GetType(step)
            if kind == c.FPDF_SEGMENT_BEZIERTO:
                return True
            c.FPDFPathSegment_GetPoint(step, x, y)
            here = x.value, y.value
            first = here if kind == c.FPDF_SEGMENT_MOVETO else first
            ways = [(last, here)] if last and kind != c.FPDF_SEGMENT_MOVETO else []
            ways += [(here, first)] if first and c.FPDFPathSegment_GetClose(step) else []
            slanting = slanting or any(min(abs(a[0] - b[0]), abs(a[1] - b[1])) > 0.05 for a, b in ways)
            places.append(here)
            last = here
        thin = count <= 6 and any(max(p[n] for p in places) - min(p[n] for p in places) <= _THIN for n in (0, 1) if places)
        return count > 200 or (slanting and not thin)  # one side of a frame is cut at its ends

    found = 0
    for n, thing in enumerate(sheet.get_objects(filter=[c.FPDF_PAGEOBJ_PATH, c.FPDF_PAGEOBJ_SHADING], max_depth=8)):
        if n >= 5000 or found >= _MOST_MARKS:
            break
        clip = c.FPDFPageObj_GetClipPath(thing)
        edges = range(min(max(c.FPDFClipPath_CountPaths(clip), 0), 20)) if clip else ()
        if thing.type == c.FPDF_PAGEOBJ_SHADING or any(
            bent(c.FPDFClipPath_CountPathSegments(clip, edge), partial(c.FPDFClipPath_GetPathSegment, clip, edge))
            for edge in edges
        ):
            found += 1
        elif c.FPDFPath_CountSegments(thing) == 2 and c.FPDFPageObj_GetStrokeWidth(thing, width):
            fill, stroke = ctypes.c_int(), ctypes.c_int()
            ends = []
            for at in (0, 1):
                c.FPDFPathSegment_GetPoint(c.FPDFPath_GetPathSegment(thing, at), x, y)
                ends.append((x.value, y.value))
            long = max(abs(ends[0][0] - ends[1][0]), abs(ends[0][1] - ends[1][1]))
            c.FPDFPath_GetDrawMode(thing, fill, stroke)
            m = thing.get_matrix()
            found += bool(stroke) and long < width.value and width.value * max(abs(m.a) + abs(m.b), abs(m.c) + abs(m.d)) >= _THIN
    return found


def _typed(box: list[float], letters: list[tuple[float, float, str]]) -> set[str]:
    return {c for x, y, c in letters if box[0] <= x <= box[2] and box[1] <= y <= box[3]}


def _drawn(document, number: int, everything: list, lines: list) -> tuple[list[list[float]], int]:
    """The places of drawings, which a model has to look at, and how many drawn things are not on the list of the harmless ones:
    level and upright lines, wide frames, the cells of a table, plain areas of colour behind words, and dots that are all alike.
    Whatever has a curve or a slanting line is not harmless, wherever it stands."""
    from pdfminer.layout import LTChar, LTCurve, LTImage, LTLine, LTRect

    named, drawings = _lined(everything), []
    boxes: list[tuple[list[float], bool]] = []  # and whether it is a plain area
    dots: list[tuple[list[float], tuple]] = []  # and how it looks
    dust: list[list[float]] = []
    for e in everything:
        if not isinstance(e, (LTCurve, LTImage)):
            continue
        box = _extent(e)
        wide, high = box[2] - box[0], box[3] - box[1]
        if isinstance(e, LTImage):
            if _BOX[0] <= min(wide, high) and max(wide, high) <= _MOST_PICTURE:
                named.append(box)
        elif not (e.stroke or e.fill):
            continue
        elif _patterned(e):  # what it shows is drawn elsewhere
            named.append(box)
        elif max(wide, high) < _DUST:
            dust += [box] if _bent(e) else []
        elif e.fill and not e.stroke and 0.8 * max(wide, high) <= min(wide, high) <= _BULLET and _frame(e, box):
            dots.append((box, (round(wide), _bent(e), re.sub(r"\.0+\b|[^\w.]+", " ", str(e.non_stroking_color or 0)).strip())))
        elif _bent(e):
            named.append(box)
            drawings += [] if _frame(e, box) else [box]
        elif min(wide, high) < _THIN:
            continue
        elif isinstance(e, LTLine) or not _frame(e, box):
            named.append(box)
            drawings.append(box)
        elif max(wide, high) < _WIDE:
            boxes.append((box, bool(e.fill and not e.stroke and isinstance(e, LTRect))))
    named += dust if len(dust) > _BOX[0] else []  # many together can be a ring
    if len({look for _, look in dots}) > 1 or named:  # one of them can be the one that was chosen
        named += [box for box, _ in dots]
    boxes = boxes[:2000]
    sheet = document[number - 1]
    fields, cut_out = _widgets(sheet), _cut_out(sheet)
    sheet.close()
    letters = [
        ((c.x0 + c.x1) / 2, (c.y0 + c.y1) / 2, c.get_text())
        for line in lines
        for c in line
        if isinstance(c, LTChar) and c.get_text().strip()
    ]
    row = _in_a_row([box for box, _ in boxes])
    for (box, plain), cell in zip(boxes, row, strict=True):
        if cell and not (plain and max(box[2] - box[0], box[3] - box[1]) <= _BOX[1] and not _typed(box, letters)):
            continue  # but a small full one without a word can be the one that was chosen
        typed = _typed(box, letters)
        # A frame can be made of two areas, one a little smaller than the other; when one or two of their sides differ, they make
        # a line.
        twins = [sum(abs(p - q) > 0.1 for p, q in zip(box, b, strict=True)) for b, full in boxes if full and _alike(box, b)]
        if plain and {1, 2} & set(twins):
            continue
        behind = plain and typed and not typed <= _CROSSES and not any(twins)
        if not behind and not any(box[0] < f[2] and f[0] < box[2] and box[1] < f[3] and f[1] < box[3] for f in fields):
            named.append(box)
    places = [o for o in merge_boxes(drawings[:2000]) if max(o[2] - o[0], o[3] - o[1]) >= _LEAST_SIDE]
    return places, len(merge_boxes(named[:2000])) + cut_out


def _folded(text: str) -> str:
    return "".join(c for c in reading_order(text) if not c.isspace() and c not in _INVISIBLE)


def _read_alike(lines: list[str], other: str) -> bool:
    """Whether a second PDF reader finds the same letters. The order of the lines may differ, their content may not."""
    other = _folded(other)
    mine = [_folded(line).replace("^", "") for line in lines if _JOINED.search(line)]
    if any(line not in other for line in mine):
        return False
    return Counter(c for line in mine for c in line if _JOINED.match(c)) == Counter(c for c in other if _JOINED.match(c))


def _finds_more(lines: list[str], other: str) -> bool:
    """Whether a second PDF reader finds letters or digits that this one has not."""
    mine = Counter(c for line in lines for c in _folded(line) if c.isalnum())
    return any(n > mine[c] for c, n in Counter(c for c in _folded(other) if c.isalnum()).items())


_MOST_GROUPED = 700


def _quick_order() -> None:
    """pdfminer finds the order of the paragraphs of a page by joining the nearest two again and again. For a drawing with
    thousands of labels that takes hours. Such a page is read from top to bottom."""
    from pdfminer.layout import LTLayoutContainer, LTTextGroupLRTB

    grouped = LTLayoutContainer.group_textboxes
    if grouped.__module__ == __name__:
        return

    def group_textboxes(self, laparams, boxes):
        return grouped(self, laparams, boxes) if len(boxes) <= _MOST_GROUPED else [LTTextGroupLRTB(boxes)]

    LTLayoutContainer.group_textboxes = group_textboxes


def read_pdf(path: str, inventory: bool = False) -> list[dict]:
    """Paragraphs per page. `picture` says that the whole page must also be read from its picture, because it holds no text that
    a program can read; `doubtful` that its text cannot be trusted; `scan` that it is a picture with the reading of a copier
    behind it, whose paragraphs are `hidden`; `insets` where it shows larger pictures; `marks` how many shapes near words can be a
    box, an option or a mark."""
    import pypdfium2
    from pdfminer.layout import LAParams, LTChar, LTCurve, LTImage, LTLine, LTRect, LTTextContainer, LTTextLine
    from pdfminer.pdfdocument import PDFPasswordIncorrect
    from pdfminer.psexceptions import PSException

    _quick_order()
    try:
        document = pypdfium2.PdfDocument(path)
        count = len(document)
    except pypdfium2.PdfiumError as exc:
        raise (_LOCKED if "password" in str(exc).lower() else _DAMAGED) from None
    if count > MAX_PAGES:
        raise JobError("file_too_large", f"PDF files with more than {MAX_PAGES} pages are not supported.")
    pages: list[dict] = []
    all_lines: list[str] = []
    before: tables.Table | None = None  # the last table of the page before
    try:
        for number, page in enumerate(_pages(path), 1):
            chars = [one for one in _walk(page) if isinstance(one, LTChar)]
            found, overlaid, crossed = _hidden(document, number) if chars and not inventory else ([], False, [])
            absent, twice, parted = _unseen(chars, found) if not inventory else (set(), set(), False)
            overlaid = overlaid or parted
            _without(page, twice)
            for char in chars:
                sign = char.get_text()  # a font of signs, whose tick is stored as the letter ü
                known_sign = len(sign) == 1 and (ord(sign) < 0x100 or 0xF000 <= ord(sign) <= 0xF0FF)
                if known_sign and "wingdings" in char.fontname.lower():
                    char._text = _SIGNS.get(ord(sign) & 0xFF, sign)
            seen = [one for one in chars if id(one) not in absent and id(one) not in twice]
            _raise(seen)
            over = 2 * sum(-one.matrix[0] > abs(one.matrix[1]) for one in seen) > len(seen)  # the page stands on its head
            pictures = [e for e in _walk(page) if isinstance(e, LTImage)]
            away = [one.middle for one in found if not one.seen]
            scan = bool(away) and _covered(page, pictures) and (len(away) >= _LITTLE_TEXT or 2 * len(away) >= len(found))
            rows: list = []
            areas: list = []
            doubt = False
            ordered: list = []  # the tables, each with its place in the order of reading
            if not scan and not any(_BROKEN.search(one.get_text()) for one in seen):
                shapes = [e for e in _walk(page) if isinstance(e, LTCurve) and (e.stroke or e.fill)]
                level_ones = [one for one in seen if _upright(one)]
                rows = tables.find(level_ones, shapes, before)
                areas = columns.beside(_areas(level_ones, shapes, page.width), rows)
                doubt = any(table.unsure for table in rows) and not all(area.numbered for area in areas)
                parts: dict[tuple[int, int], list] = {}
                for one in level_ones:
                    parts.setdefault(_side(areas, one), []).append(one)
                if len(parts) < 2:
                    ordered = [((0, 3), table) for table in rows]
                else:
                    for at, some in sorted(parts.items()):
                        ordered += [(at, table) for table in tables.find(some, shapes, None if ordered or at[0] else before)]
                    rows = [table for _, table in ordered]
            before = rows[-1] if rows else None
            held = [run for table in rows for row in table.rows for cell in row.cells for run in cell]
            _without(page, {id(char) for run in held for word in run.words for char in word.chars})
            page.analyze(LAParams(boxes_flow=0.5, all_texts=True))
            boxes: list[dict] = []
            unnamed = 0  # glyphs for which the file does not say which letter they are
            everything = list(_walk(page))
            lines = []
            for element in everything:
                if not isinstance(element, LTTextContainer):
                    continue
                # A line without width, whose font does not say how wide its letters are, stands beside the boxes.
                parts = [element] if isinstance(element, LTTextLine) else element
                mine = [part for part in parts if isinstance(part, LTTextLine)]
                unnamed += sum(1 for line in mine for char in line if isinstance(char, LTChar) and not char.get_text())
                if any(line.get_text().strip() for line in mine):
                    lines += [line for line in mine if line.get_text().strip()]
                    box = [element.x0, page.height - element.y1, element.x1, page.height - element.y0]
                    boxes.append({"lines": [line.get_text() for line in mine], "box": box, "line": mine[0].height, "of": mine})
            sides = _by_side(boxes, areas, page.height)
            for number_of, table in enumerate(_boxes_of(rows, page.height), 1):
                for at, row in enumerate(table, 1):
                    row["place"] = f"t{number_of}/r{at}"
                where = ordered[number_of - 1][0]
                sides[where] = _placed(sides.get(where, []), table)
                lines += [run for row in table for run in row["of"]]
            boxes = [box for _, some in sorted(sides.items()) for box in some]
            level = not any(_runs_level(b["of"]) is False for b in boxes)
            drawings, marks = _drawn(document, number, everything, lines)
            if not level:
                boxes = [b for b in boxes if _runs_level(b["of"]) is not False] + (
                    _other_ways_apart(chars, absent, twice, page.height)
                    if overlaid or over or any(id(c) in absent and not _upright(c) for c in chars)
                    else _other_ways(document, number, page.height)
                )
            here = [line for b in boxes for line in b["lines"]]
            all_lines += here
            body = reading_order("".join(here)).strip()
            doubtful = len(_BROKEN.findall(body)) > max(3, len(body) // 40)
            if _JOINED.search(body):
                # In Tamil such glyphs are vowel signs. Losing them changes words without looking wrong, so read the picture.
                doubtful = doubtful or unnamed > 0 or not _read_alike(here, _second_reading(document, number))
            elif body:
                doubtful = doubtful or unnamed > 0 or _finds_more(here, _second_reading(document, number))
            doubtful = doubtful or (over and not scan)
            floor = page.height

            def from_below(box: list[float], floor: float = floor) -> list[float]:
                return [box[0], floor - box[3], box[2], floor - box[1]]

            hidden = {
                n
                for n, b in enumerate(boxes)
                if any(id(char) in absent for line in b["of"] for char in line)
                or b.get("hidden")
                or ("turned" in b and "hidden" not in b and _holds(from_below(b["box"]), away))
            }
            marks += overlaid and not scan
            for n in hidden:
                boxes[n]["hidden"] = True
            strokes = _strokes(everything)
            for box in boxes:
                box["covert"] = []
                for at, line in enumerate(box.pop("of")):
                    crossing, unseen = _odd_letters(line, strokes, crossed, set() if scan else absent)
                    # What a line over words means only shows in its looks. A remark of the kind StrikeOut says it.
                    marks += bool(unseen and not scan)  # so that a model looks at what covers the words, or at how pale they are
                    marks += bool(crossing and (not crossed or _odd_letters(line, strokes, [], set())[0]))
                    if crossing or unseen:
                        box["lines"][at], covert = _parted(line, crossing, unseen)
                        box["covert"] += [covert] if covert.strip() else []
                if box.get("turned") and box.get("hidden") and not scan:
                    marks += 1
                    box["covert"], box["lines"] = box["lines"], []
            lines = [line for line in lines if not any(id(char) in absent for char in line)]
            outlined = sum(isinstance(e, LTCurve) and not isinstance(e, (LTLine, LTRect)) for e in everything) >= _OUTLINES
            pages.append(
                {
                    "page": number,
                    "doubtful": doubtful,
                    "scan": scan or (inventory and _covered(page, pictures)),
                    "tiny": sum(min(p.width, p.height) < _LEAST_SIDE for p in pictures) if inventory else 0,
                    "over": over and not scan,
                    "picture": not body
                    or len(pictures) > _MOST_PICTURES
                    or len(drawings) > _MOST_MARKS
                    or (len(body) < _LITTLE_TEXT and outlined),
                    "insets": (_insets(page, pictures, lines, inventory) if len(pictures) <= _MOST_PICTURES else [])
                    + [{"box": [b[0], page.height - b[3], b[2], page.height - b[1]]} for b in drawings[:_MOST_MARKS]],
                    "marks": marks,
                    "size": [page.width, page.height],
                    "boxes": boxes,
                    "unsure": doubt or any(one.unsure for one in [*rows, *areas]),
                    "goes_on": bool(rows) and rows[0].goes_on,
                }
            )
        if not pages:  # another program may still find some
            raise _DAMAGED
        known = _known_words(all_lines)
        for entry in pages:
            boxes = entry.pop("boxes")
            for box in boxes:
                box["text"] = reading_order(_row_text(box, known) if "row" in box else _join_lines(box["lines"], known))
            whole = _merge_wraps([b for b in boxes if b["text"] or b["covert"]], known)
            entry["paragraphs"] = []
            for b in whole:
                now, before = now_and_before(b["text"])
                covert = reading_order(_join_lines(b["covert"], known))
                entry["paragraphs"].append(
                    {"text": now, "before": before, "covert": covert, "box": [round(v) for v in b["box"]]}
                    | {"hidden": b.get("hidden", False), "place": b.get("place")}
                )
    except PDFPasswordIncorrect:
        raise _LOCKED from None
    except PSException:
        raise _DAMAGED from None
    finally:
        document.close()
    return pages


def page_count(path: str) -> int:
    """How many pages another program finds than the one that reads the text."""
    import pypdfium2

    document = pypdfium2.PdfDocument(path)
    try:
        return len(document)
    finally:
        document.close()


def _second_reading(document, number: int) -> str:
    import pypdfium2

    try:
        page = document[number - 1]
        try:
            return page.get_textpage().get_text_range()
        finally:
            page.close()
    except (pypdfium2.PdfiumError, IndexError):
        return ""


def _backdrop(layer) -> tuple[int, int, int]:
    """What to put behind a picture that is partly transparent. White letters were made for a dark page, and cannot be seen on
    white. So it is the colour that the fewest points of the picture come near to."""
    from PIL import Image, ImageChops

    colours, alpha = layer.convert("RGB"), layer.getchannel("A").point(lambda v: 255 if v > 40 else 0)
    best, least = (255, 255, 255), None
    for behind in ((255, 255, 255), (0, 0, 0), (128, 128, 128), (255, 0, 255), (0, 255, 0)):
        away = ImageChops.difference(colours, Image.new("RGB", layer.size, behind)).split()
        far = ImageChops.lighter(ImageChops.lighter(away[0], away[1]), away[2]).point(lambda v: 0 if v > 60 else 255)
        near = ImageChops.darker(far, alpha).histogram()[255]
        if least is None or near < least:
            best, least = behind, near
    return best


def plain(image, *, keep_blank=False):
    """A picture without transparency, not too large and without any of its metadata. None when it is all one colour, the only
    case in which there is nothing to see: red letters on green can be as dark as what is behind them."""
    from PIL import Image

    if image.mode in ("CMYK", "YCbCr"):
        image = image.convert("RGB")
    if image.mode.startswith("I") or image.mode == "F":  # finer shades of grey than others can show
        low, high = image.convert("F").getextrema()
        image = image.convert("F").point(lambda v: (v - low) * 255 / max(high - low, 1e-6)).convert("L")
    if image.mode not in ("L", "RGB"):
        layer = image.convert("RGBA")
        clear = layer.getchannel("A").getextrema()[0] < 255
        backdrop = Image.new("RGB", image.size, _backdrop(layer) if clear else "white")
        backdrop.paste(layer, mask=layer.getchannel("A"))
        image = backdrop
    extremes = image.getextrema()
    if not keep_blank and all(low == high for low, high in (extremes if image.mode == "RGB" else [extremes])):
        return None
    image.thumbnail((MAX_SIDE, MAX_SIDE))
    image.info.clear()
    return image


def store(image, target: Path) -> dict:
    image.thumbnail((MAX_SIDE, MAX_SIDE))
    image.info.clear()
    out, mime = target.with_suffix(".png"), "image/png"
    image.save(out)
    if out.stat().st_size > 6 * 1024 * 1024:
        out.unlink()
        out, mime = target.with_suffix(".jpg"), "image/jpeg"
        image.convert("RGB").save(out, quality=90)
    return {"path": str(out), "mime": mime, "width": image.width, "height": image.height}


def _save(image, target: Path) -> dict | None:
    """Store a page as a clean picture. None when the page is empty."""
    image = plain(image)
    return None if image is None else store(image, target)


def _render(page):
    scale = min(200 / 72, MAX_SIDE / max(page.get_width(), page.get_height(), 1))
    return page.render(scale=scale).to_pil(), scale


def page_images(path: str, pages: list[int], folder: str, over: Collection[int] = ()) -> list[dict]:
    """Pictures of pages. `over`: those that stand on their head, whose picture is turned."""
    import pypdfium2

    if len(pages) > MAX_OCR_PAGES:
        raise JobError("file_too_large", f"PDF files with more than {MAX_OCR_PAGES} scanned pages are not supported.")
    out = []
    document = pypdfium2.PdfDocument(path)
    for number in pages:
        page = document[number - 1]
        image = _render(page)[0]
        saved = _save(image.rotate(180) if number in over else image, Path(folder) / f"page{number}")
        if saved:
            out.append({"page": number, **saved})
        page.close()
    document.close()
    return out


_INK_SHARE = 0.0003


def _has_ink(part) -> bool:
    """Whether there is more on a strip of paper than its own colour and some dust."""
    from PIL import Image, ImageChops

    part = part.convert("RGB")
    paper = tuple(max(range(256), key=channel.histogram().__getitem__) for channel in part.split())
    away = ImageChops.difference(part, Image.new("RGB", part.size, paper)).split()  # type: ignore[arg-type]
    counts = ImageChops.lighter(ImageChops.lighter(away[0], away[1]), away[2]).histogram()
    return sum(counts[41:]) > _INK_SHARE * sum(counts)


def inventory_images(path: str, pages: list[dict], folder: str, most: int, index: int | None) -> list[dict]:
    """Group by source stream before drawing. Page renders have no independent stream identity."""
    import pypdfium2

    out: list[dict] = []
    seen = {}
    document = pypdfium2.PdfDocument(path)
    for entry in pages:
        number = entry["page"]
        if not entry["insets"]:
            continue
        page = document[number - 1]
        media, crop = page.get_mediabox(), page.get_cropbox()
        lost = tuple(media) != tuple(crop) and page.get_rotation()
        whole = None
        for n, inset in enumerate(entry["insets"], 1):
            box = None if lost else inset["box"]
            place = f"page{number}/picture{n}" if box else f"page{number}"
            digest = inset.get("original_sha256") if box else None
            identity = digest or (str(inset["same"]) if box and "same" in inset else place)
            if identity in seen:
                seen[identity]["places"].append(place)
                continue
            i = len(out)
            item = {"places": [place], "original_sha256": digest}
            seen[identity] = item
            out.append(item)
            if index != i and (index is not None or entry.get("skip_scan") or i >= most):
                item["reason"] = "page_scan" if entry.get("skip_scan") else "over_limit"
                continue
            if whole is None:
                whole, scale = _render(page)
            if box:
                dx, dy = crop[0] - media[0], media[3] - crop[3]
                raw = whole.crop([round(v * scale) for v in (box[0] - dx, box[1] - dy, box[2] - dx, box[3] - dy)])
            else:
                raw = whole.copy()
            if min(raw.size):
                part = plain(raw)
                item["blank"] = part is None
                item.update(store(part or raw.convert("RGB"), Path(folder) / f"page{number}picture{n}"))
        page.close()
    for item in out:
        item["everywhere"] = len({p.split("/")[0] for p in item["places"]}) == len(document) > 1
    document.close()
    return out


def inset_images(path: str, pages: list[dict], folder: str, most: int) -> list[dict]:
    """Pictures of the parts of a page that are pictures themselves, such as a receipt pasted into a letter. Each once.
    `everywhere` marks one that every page repeats. `box` is None where the place on the page is not known."""
    import pypdfium2

    out: list[dict] = []
    seen: dict[bytes, tuple[dict, set[int]]] = {}
    document = pypdfium2.PdfDocument(path)
    for entry in pages:
        if not entry["insets"]:
            continue
        page = document[entry["page"] - 1]
        whole, scale = _render(page)
        media, crop = page.get_mediabox(), page.get_cropbox()
        lost = tuple(media) != tuple(crop) and page.get_rotation()
        dx, dy = crop[0] - media[0], media[3] - crop[3]

        def cut(box: list[float], whole=whole, scale=scale, dx=dx, dy=dy):
            return whole.crop([round(v * scale) for v in (box[0] - dx, box[1] - dy, box[2] - dx, box[3] - dy)])

        number = 0
        for inset in entry["insets"]:
            places = [inset["box"]]
            if lost or not inset["box"]:
                places = [None]
            elif "bare" in inset:
                bare = [b for b in inset["bare"] if _has_ink(cut(b))]
                places = [inset["box"]] if bare and inset["mostly"] else bare
            same = str(inset["same"]).encode() if "same" in inset and places == [inset["box"]] else b""
            for box in places:
                part = plain(cut(box) if box else whole.copy())
                if part is None:
                    continue
                number += 1
                digest = hashlib.sha256(part.tobytes()).digest()
                known = next((seen[key] for key in (digest, same) if key in seen), None)
                if known:
                    known[1].add(entry["page"])
                    continue
                saved = store(part, Path(folder) / f"page{entry['page']}picture{number}") if len(out) < most else {}
                out.append({"place": f"page{entry['page']}/picture{number}", "page": entry["page"], "box": box, **saved})
                seen[digest] = (out[-1], {entry["page"]})
                if same:
                    seen[same] = seen[digest]
        page.close()
    for found, shown in seen.values():
        found["everywhere"] = len(shown) == len(document) > 1
    document.close()
    return out


def frames_left(path: str) -> int:
    """How many pictures of a moving picture come after the first one, which alone is read."""
    from PIL import Image

    try:
        with Image.open(path, formats=("GIF",)) as image:
            return getattr(image, "n_frames", 1) - 1
    except (OSError, ValueError, SyntaxError):
        return 0


def image_pages(path: str, folder: str, inventory: bool = False, index: int | None = None) -> list[dict]:
    from PIL import Image, ImageOps, ImageSequence, UnidentifiedImageError

    Image.MAX_IMAGE_PIXELS = MAX_PIXELS
    out = []
    try:
        with Image.open(path, formats=("PNG", "JPEG", "WEBP", "TIFF", "BMP", "GIF")) as image:
            frames = 1 if image.format == "GIF" else getattr(image, "n_frames", 1)
            if frames > MAX_FRAMES:
                raise JobError("file_too_large", f"Images with more than {MAX_FRAMES} pages are not supported.")
            for number, frame in enumerate(ImageSequence.Iterator(image), 1):
                if number > frames:
                    break
                if index is not None and number != index + 1:
                    out.append({"page": number})
                    continue
                if frame.width * frame.height > MAX_PIXELS:
                    raise Image.DecompressionBombError
                raw = ImageOps.exif_transpose(frame.copy())
                target = Path(folder) / f"page{number}"
                saved = _save(raw, target)
                if inventory and not saved:
                    saved = store(plain(raw, keep_blank=True), target) | {"blank": True}
                if saved:
                    out.append({"page": number, **saved})
    except Image.DecompressionBombError:
        raise JobError("image_too_large", "This image has too many pixels to process.") from None
    except (UnidentifiedImageError, OSError, ValueError, SyntaxError):
        raise JobError("file_damaged", "This image is damaged and could not be opened.") from None
    return out
