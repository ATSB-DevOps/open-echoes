"""Pages of a PDF whose text stands in two columns. What flows down one side and then down the other is read in that order. What
could as well be a table, or as well be none, keeps its reading, and the page is named."""

from __future__ import annotations

import re
from collections import Counter
from dataclasses import dataclass
from itertools import pairwise

from .tables import _AMOUNT, Table, _Line, _lines, _text, rulings, words_of

_NUMBERED = re.compile(r"^[(\[]?(\d{1,3}|[a-z]|[ivx]{1,5})[.)\]]", re.I)
_BULLET = re.compile(r"^[•●○▪■–—*·-]$")
_ROMANS = ("i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii", "xiii", "xiv", "xv", "xvi", "xvii", "xviii")
_ENDS = re.compile(r"\d[.,]\d\d(?!\d)\W*(?:[A-Z]{2})?$")  # an amount at the end of a line
_LEVEL = 0.35  # times the size of the letters: what stands on one line


@dataclass
class Area:
    middle: float  # where the free strip is
    top: float
    bottom: float
    sure: bool  # one side is read after the other; if not, nobody knows whether this is a table
    rows: bool = False  # it looks like one, and is in doubt only when none is found there
    numbered: bool = False  # the list of the first side goes on in the second one
    unsure: bool = False  # to be named


@dataclass
class _Piece:
    """What stands on one line of one side."""

    y: float
    x0: float
    x1: float
    size: float
    first: float  # how wide the first word is
    text: str
    pieces: int
    begins: bool = False  # surely the first line of a paragraph
    goes_on: bool = False  # surely another one


def find(chars: list, shapes: list, width: float) -> list[Area]:
    """The parts of a page with two columns, from top to bottom."""
    lines = _lines(words_of(chars))
    level, _ = rulings(shapes)
    out: list[Area] = []
    free = list(lines)
    for x in _starts(lines, width):
        for run in _runs(free, x):
            area = _area(run, x, level, width)
            if area:
                out.append(area)
                held = {id(line) for line in run if area.bottom <= line.y <= area.top}
                free = [line for line in free if id(line) not in held]
    return sorted(out, key=lambda area: -area.top)


def beside(areas: list[Area], found: list[Table]) -> list[Area]:
    """The areas that are left beside the tables of the page: a table with amounts is one, and so is one with many columns."""
    out = []
    for area in areas:
        over = [table for table in found if table.box[1] < area.top and table.box[3] > area.bottom]
        if area.numbered:
            out.append(area)
            continue
        half = (area.top - area.bottom) / 2
        many = [t for t in over if _many(t) and min(t.box[3], area.top) - max(t.box[1], area.bottom) > half]
        if (area.rows and over) or many or any(map(_sums, over)):
            continue  # rows are in doubt only when no table was found there
        height = 4 * max((run.height for table in found for row in table.rows for cell in row.cells for run in cell), default=0)
        near = [t for t in found if t.box[0] < area.middle < t.box[2] and -height < area.bottom - t.box[3] < height]
        area.sure = area.sure and not any(_sums(table) or _many(table) for table in near)  # perhaps the heads of this table
        area.unsure = not area.sure or any(table.unsure for table in over)
        out.append(area)
    return out


def _many(table: Table) -> bool:
    return 2 * sum(sum(map(bool, row.cells)) > 2 for row in table.rows) >= len(table.rows)


def _sums(table: Table) -> bool:
    said = [[_text([run.words for run in cell]) for cell in row.cells] for row in table.rows]
    if len(table.columns) < 2:  # its lines have the look of rows, and no columns were found
        return 2 * sum(bool(_ENDS.search(row[0])) for row in said) >= len(said)
    columns = zip(*said, strict=True)
    amounts = [[bool(_AMOUNT.match(cell) and _ENDS.search(cell)) for cell in column if cell] for column in columns]
    return any(3 * sum(some) >= len(some) > 0 for some in amounts)


def side(areas: list[Area], x: float, y: float) -> tuple[int, int]:
    """The place in the order of reading: what is above an area, its left side, its right side, what is below."""
    at = 0
    for n, area in enumerate((area for area in areas if area.sure), 1):
        if y > area.top:
            break
        at = n
        if y >= area.bottom:
            return n, 1 + (x > area.middle)
    return at, 3


def _starts(lines: list[_Line], width: float) -> list[float]:
    """Where a second column can begin, the most steady place first."""
    found = Counter(
        round(b[0].x0) for line in lines for a, b in pairwise(line.chunks) if b[0].x0 - max(w.x1 for w in a) >= 0.8 * line.size
    )
    left = min((line.words[0].x0 for line in lines), default=0)
    # Lines of the second column that have nothing beside them.
    found.update(round(line.words[0].x0) for line in lines if line.words[0].x0 > left + 0.3 * (width - 2 * left))
    near = {x: sum(found[x + d] for d in (-1, 0, 1)) for x in found}
    out: list[float] = []
    for x in sorted(near, key=lambda x: (-near[x], x)):
        if near[x] > 1 and all(abs(x - other) > 3 for other in out):
            out.append(x)
    return out[:8]


def _runs(lines: list[_Line], x: float) -> list[list[_Line]]:
    """Lines one after another that leave the strip before x free."""
    out: list[list[_Line]] = [[]]
    last = None
    for line in lines:
        room = 0.8 * line.size
        crossed = any(w.x0 < x - 1.6 and w.x1 > x - room for w in line.words)
        if crossed or (last is not None and last.y - line.y > 6 * line.size):
            out.append([])
        if not crossed:
            out[-1].append(line)
        last = line
    return [run for run in out if sum(line.words[-1].x0 >= x - 1.6 for line in run) > 1]


def _pieces(run: list[_Line], x: float, right: bool) -> list[_Piece]:
    out = []
    for line in run:
        words = [w for w in line.words if (w.x0 >= x - 1.6) == right]
        if words:
            wide = sum(b.x0 - a.x1 > 1.6 * line.size for a, b in pairwise(words[1:]))
            first = words[0]
            out.append(_Piece(line.y, first.x0, words[-1].x1, line.size, first.x1 - first.x0, _text([words]), 1 + wide))
    if not out:
        return out
    edge, step = max(p.x1 for p in out), min((a.y - b.y for a, b in pairwise(out)), default=0)
    out[0].begins = True
    for a, b in pairwise(out):
        fits = a.x1 + 0.3 * b.size + b.first < edge - 0.1 * b.size
        b.begins = fits or bool(_mark(b.text)) or a.y - b.y > 1.2 * step or abs(a.size - b.size) > 0.5
        b.goes_on = not b.begins and b.text[:1].islower() and a.text[-1:] not in ".!?:;"
    return out


def _mark(text: str) -> str:
    found = _NUMBERED.match(text)
    return found[1].lower() if found else "•" if _BULLET.match(text[:1]) and text[1:2] == " " else ""


def _follows(one: str, two: str) -> bool:
    """Whether the second mark is the next one of the same list."""
    if one.isdigit() or two.isdigit():
        return one.isdigit() and two.isdigit() and int(two) == int(one) + 1
    if len(one) == len(two) == 1 and one != "•" and ord(two) == ord(one) + 1:
        return True
    return (one, two) in pairwise(_ROMANS)


def _area(run: list[_Line], x: float, level: list, width: float) -> Area | None:
    left, right = _pieces(run, x, False), _pieces(run, x, True)
    if len(right) < 2:
        return None
    # Lines above the right side are read before it in any case.
    left = [p for p in left if p.y <= right[0].y + 2.5 * p.size]
    left, foot = _without_foot(left, right)
    if len(left) < 2:
        return None
    size = max(p.size for p in left + right)
    top, bottom = min(left[0].y, right[0].y), max(left[-1].y, right[-1].y)  # where both sides have lines
    if right[0].y - left[0].y > 2.5 * size or top <= bottom:
        return None
    both = [y for y, a, b in level if bottom < y < top and a < x - size and b > x + size]
    if len(both) > 1:
        return None  # the lines of a table
    for some in (left, right):
        said = [p.text for p in some]
        figures = sum(bool(_AMOUNT.match(t)) or 2 * sum(map(str.isdigit, t)) >= len(re.sub(r"\s", "", t)) for t in said)
        if 2 * figures >= len(said) or sum(p.pieces > 1 for p in some) > 0.2 * len(some):
            return None
        if 2 * sum(len(t) < 4 for t in said) >= len(said):
            return None  # crosses and ticks
    if 2 * sum(p.text.endswith(":") for p in left) >= len(left) or sum(p.text[:1] == ":" for p in right) > 1:
        return None  # a form
    middle = x - 0.4 * size
    found = Area(middle, max(left[0].y, right[0].y) + 0.8 * size, min(left[-1].y, right[-1].y) - 0.3 * size, True)
    marks = [[m for p in some if (m := _mark(p.text))] for some in (left, right)]
    listed = all(len(m) >= 0.5 * sum(p.begins for p in some) for m, some in zip(marks, (left, right), strict=True))
    sums = [len(set(m)) == 1 and m[0] == "•" for m in marks if m]
    if marks[0] and marks[1] and (_follows(marks[0][-1], marks[1][0]) or (listed and len(sums) == 2 and all(sums))):
        found.numbered = not foot
        found.sure, found.unsure = not foot, foot
        return found
    apart, starts = _apart(left, right, bottom, top)
    if apart > 1 and apart >= 0.25 * starts:
        found.sure, found.unsure = not foot, foot
        return found
    found.sure, found.unsure = False, True
    found.rows = not apart and _rows(left, right) > 1
    if max(len(left), len(right)) < 4 and not all(any(p.text[-1:] in ".!?" for p in some) for some in (left, right)):
        return None  # two names below two lines to sign on
    if apart or found.rows or (listed and marks[0]) or 0.47 * width < x < 0.57 * width:
        return found
    return None


def _without_foot(left: list[_Piece], right: list[_Piece]) -> tuple[list[_Piece], bool]:
    """The left side without a line at the foot of the page that belongs to no side, and whether nobody can say."""
    beside = [p for p in left if p.y >= right[-1].y - 0.35 * p.size]
    steps = [a.y - b.y for some in (beside, right) for a, b in pairwise(some)]
    for n, (a, b) in enumerate(pairwise(left), 1):
        if b.y < right[-1].y - 0.35 * b.size and a.y - b.y > 1.3 * max(steps) and not _mark(b.text):
            return left[:n], False
    marked = sum(bool(_mark(p.text)) for p in left if p.begins)
    last = left[-1] if left else None
    alone = bool(last and last.y < right[-1].y - 0.35 * last.size and last.begins and not _mark(last.text))
    return left, alone and marked > 1


def _apart(left: list[_Piece], right: list[_Piece], bottom: float, top: float) -> tuple[int, int]:
    """How many paragraphs begin on one side in the middle of a line or of a paragraph of the other one, and how many begin. The
    cells of a row begin on one line."""
    count = starts = 0
    step = min(a.y - b.y for some in (left, right) for a, b in pairwise(some))
    for some, others in ((left, right), (right, left)):
        for p in some[1:]:
            if not p.begins or not bottom - 0.1 <= p.y <= top:
                continue
            starts += 1
            near = min(others, key=lambda q: abs(q.y - p.y))
            off = abs(near.y - p.y)
            if off <= _LEVEL * p.size:
                count += near.goes_on
            else:  # half a line: a cell in the middle of its row
                half = abs(off / max(step, 1) % 1 - 0.5) < 0.08
                count += off < 1.2 * step and not half
    return count, starts


def _rows(left: list[_Piece], right: list[_Piece]) -> int:
    """How many times both sides go on at one height after a paragraph that was longer on one side."""
    count = 0
    for a, b in pairwise(left):
        if not b.begins or b.goes_on:
            continue
        beside = [q for q in right if abs(q.y - b.y) <= _LEVEL * b.size and q.begins]
        above = [q for q in right if b.y + _LEVEL * b.size < q.y <= a.y + _LEVEL * a.size]
        longer = [p for p in left if p.y > b.y and p.goes_on], [q for q in right if q.y > b.y and q.goes_on]
        ends = a.goes_on, any(q.goes_on for q in above)
        count += bool(beside) and (ends[0] != ends[1]) and any(longer)
    return count
