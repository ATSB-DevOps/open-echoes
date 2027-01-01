"""Tables of a PDF, row by row. A PDF has no tables, only letters and lines at places. What stands side by side in columns that
repeat over several lines is a table; text that flows through two columns of a page is none."""

from __future__ import annotations

import re
import statistics
from bisect import bisect_left
from dataclasses import dataclass, field
from itertools import pairwise

BAR = " | "  # between two cells of a row
_COLUMN_GAP = 1.0  # times the size of the letters: so far apart two words of one sentence are not
_RIVER = 0.45  # what is left free between two columns, at least
_THIN = 3  # points: what is thinner is a line
_AMOUNT = re.compile(r"^[-+(]?\s*(?:[A-Z]{2,3}|[$£€¥])?\s*[-+(]?\d[\d,. ]*(?:\^\d+)?\s*(?:%|[-)]|CR|DR|KT|DT)?\)?$", re.I)
_MARK = re.compile(r"^(?:[(\[]?(?:\d{1,3}|[a-zA-Z]|[ivxIVX]{1,5})[.)\]]|[•●○▪■–—*·/xX√✓✔✗☐☑☒-]|\[.?\]|\d{1,2}(?:\.\d{1,2})+\.?)$")
_NUMBER = re.compile(r"^[-+(]*(?:[A-Z]{2,3}|[$£€¥])?[-+(]?\d[\d,.]*(?:\^\d+)?[)%-]*(?:CR|DR)?$", re.I)
_BEFORE = re.compile(r"^(?:[-+(]|\(?(?:RM|MYR|USD|SGD|EUR|GBP|[$£€¥]))$", re.I)
_BEHIND = re.compile(r"^(?:[-)%]|\(?(?:CR|DR|KT|DT)\)?)$", re.I)
_SIDES = {"debit", "kredit", "credit", "baki", "balance"}  # heads that never share a column
# 210.001,230.00: two amounts without room between them
_TOGETHER = re.compile(r"\.\d\d\d{1,3}(?:,\d{3})*\.\d\d(?!\d)|,\d\d\d{1,3}(?:\.\d{3})*,\d\d(?!\d)")
_GLUED = re.compile(r"^\(?(?:RM ?)?\d[\d,]*\.\d\d\)? ?[^\W\d_]{3}")  # 500.00 Gaji
_BEHIND_WORDS = re.compile(r"[^\W\d_]{3} ?\(?(?:RM ?)?\d[\d,]*\.\d\d\)?$")  # Gaji 500.00
_SHORT = 12  # letters in a line of prose: columns that are narrower hold no sentences


def escaped(text: str) -> str:
    """A bar that is printed on the page is no border between cells."""
    return text.replace("|", "\\|")


def plain(cell: str) -> str:
    """The words of a cell as they are on the page."""
    return cell.replace("\\|", "|")


def cells_of(row: str) -> list[str]:
    """The cells of a row as it stands in a passage, each as it is written there."""
    return [cell.strip() for cell in re.split(r"(?<!\\)\|", row)]


@dataclass
class Word:
    chars: list
    x0: float
    x1: float
    y: float  # where the letters stand on the line
    size: float
    new: bool = False  # drawn by itself, and not together with the word before it

    @property
    def text(self) -> str:
        return "".join(c.get_text() for c in self.chars)


class Run(list):
    """The letters of one line of a cell, for whatever reads the lines of the layout step."""

    def __init__(self, words: list[Word]):
        self.words = words
        items: list = []
        for word in words:
            items += [_Space()] if items else []
            items += word.chars
        super().__init__(items)
        chars = [c for w in words for c in w.chars]
        self.x0, self.x1 = min(w.x0 for w in words), max(w.x1 for w in words)
        self.y0, self.y1 = min(c.y0 for c in chars), max(c.y1 for c in chars)

    @property
    def height(self) -> float:
        return self.y1 - self.y0

    @property
    def width(self) -> float:
        return self.x1 - self.x0

    def get_text(self) -> str:
        return "".join(c.get_text() for c in self)


class _Space:
    def get_text(self) -> str:
        return " "


@dataclass
class _Line:
    words: list[Word]
    y: float
    size: float
    chunks: list[list[Word]] = field(default_factory=list)
    whole: bool = False  # nowhere more room than between two words

    @property
    def low(self) -> float:
        return self.y - 0.2 * self.size

    @property
    def high(self) -> float:
        return self.y + 0.72 * self.size


@dataclass
class Row:
    cells: list[list[Run]]
    head: bool = False


@dataclass
class Table:
    rows: list[Row]
    columns: list[tuple[float, float]]
    unsure: bool = False
    goes_on: bool = False  # the table of the page before, without a head of its own

    @property
    def box(self) -> tuple[float, float, float, float]:
        runs = [run for row in self.rows for cell in row.cells for run in cell]
        return min(r.x0 for r in runs), min(r.y0 for r in runs), max(r.x1 for r in runs), max(r.y1 for r in runs)


def words_of(chars: list) -> list[Word]:
    """Words in the order of the file: letters of some scripts are not drawn from left to right."""
    out: list[Word] = []
    last, drawn = None, None
    for char in chars:
        if not char.get_text().strip():
            last = None
            continue
        y, size = char.matrix[5], max(char.size, 1)
        raised = char.get_text()[0] == "^"
        if last is not None and out:
            word = out[-1]
            level = abs(y - word.y) <= 0.12 * size or (raised and 0 <= y - word.y <= word.size)
            level = level or (len(word.chars) > 1 and char.size < 0.9 * word.size and abs(y - last.matrix[5]) < 0.1)
            room = char.x0 - last.x1
            apart = getattr(char, "said", 0) != getattr(last, "said", 0) and len(word.chars) > 1 and room > 0.06 * size
            if level and -0.35 * size <= room <= 0.2 * size and not apart:
                word.chars.append(char)
                word.x0, word.x1, last = min(word.x0, char.x0), max(word.x1, char.x1), char
                continue
        said = getattr(char, "said", 0)
        out.append(Word([char], char.x0, char.x1, y, size, said != drawn))
        last, drawn = char, said
    return out


def _lines(words: list[Word]) -> list[_Line]:
    out: list[_Line] = []
    for word in sorted(words, key=lambda w: (-w.y, w.x0)):
        last = out[-1] if out else None
        if last and last.y - word.y <= 0.18 * max(last.size, word.size):
            last.words.append(word)
            last.size = max(last.size, word.size)
        else:
            out.append(_Line([word], word.y, word.size))
    for line in out:
        joined: list[Word] = []
        for word in sorted(line.words, key=lambda w: w.x0):
            if joined and word.x0 - joined[-1].x1 < 0.06 * word.size and word.x0 > joined[-1].x0:
                last = joined[-1]  # drawn in two parts
                size = max(last.size, word.size)
                joined[-1] = Word(last.chars + word.chars, last.x0, max(last.x1, word.x1), last.y, size, last.new)
            else:
                joined.append(word)
        line.words = joined
        gaps = [b.x0 - a.x1 for a, b in pairwise(joined)]
        widths = {round(c.x1 - c.x0, 1) for w in joined for c in w.chars}
        typed = len(widths) == 1 and sum(len(w.chars) for w in joined) > 5  # each letter as wide as the next, also the space
        most = (0.85 if typed else 0.42) * line.size
        line.chunks = [[joined[0]]]
        for gap, word in zip(gaps, joined[1:], strict=True):
            if gap > most:
                line.chunks.append([word])
            else:
                line.chunks[-1].append(word)
        line.whole = len(line.chunks) == 1
    return _cut(out)


def _numbers(line: _Line) -> list[tuple[int, int]]:
    """The amounts of a line, each as the places of its first and its last word: RM 500.00 CR is one."""
    out = []
    for n, word in enumerate(line.words):
        if _NUMBER.match(word.text):
            first, last = n, n
            if n and _BEFORE.match(line.words[n - 1].text):
                first = n - 1
            if n + 1 < len(line.words) and _BEHIND.match(line.words[n + 1].text):
                last = n + 1
            out.append((first, last))
    return out


def _edges(lines: list[_Line]) -> list[float]:
    """Where amounts of several lines end one under the other, and where the heads of an account end."""
    ends = []
    for n, line in enumerate(lines):
        starts = {id(chunk[0]) for chunk in line.chunks}
        ends += [(line.words[b].x1, n, id(line.words[a]) in starts) for a, b in _numbers(line)]
        ends += [(chunk[-1].x1, -1 - n, True) for chunk in line.chunks if _head_of(chunk)]
    ends.sort()
    out: list[float] = []
    some: list[tuple[float, int, bool]] = []
    for one in [*ends, (1e9, 0, False)]:
        if some and one[0] - some[-1][0] > 0.6:
            if (len({n for _, n, _ in some}) > 1 and any(alone for *_, alone in some)) or some[0][1] < 0:
                out.append(statistics.median(x for x, *_ in some))
            some = []
        some.append(one)
    return out


def _head_of(chunk: list[Word]) -> bool:
    return any(_side(w) for w in chunk) and not any(ch.isdigit() for w in chunk for ch in w.text)


def _side(word: Word) -> bool:
    return word.text.casefold().strip("():") in _SIDES


def _whole_texts(lines: list[_Line]) -> bool:
    """Whether the program draws several words in one go, and not each word by itself."""
    new = [word.new for line in lines for chunk in line.chunks for word in chunk[1:]]
    return bool(new) and sum(new) < 0.9 * len(new)


def _cut(lines: list[_Line]) -> list[_Line]:
    """Cells can stand closer to one another than words do. What tells them apart then is that their edges repeat."""
    for line in lines:  # Debit Kredit Baki
        for n, chunk in reversed([*enumerate(line.chunks)]):
            sides = [k for k, word in enumerate(chunk) if _side(word)]
            if len(sides) > 1 and _head_of(chunk):
                line.chunks[n : n + 1] = [chunk[a:b] for a, b in pairwise([0, *sides[1:], len(chunk)])]
    # A program that draws several words in one go draws each cell by itself.
    whole = _whole_texts(lines)
    edges = _edges(lines)
    starts: dict[int, set[int]] = {}  # where pieces begin, in points
    for n, line in enumerate(lines):
        for chunk in line.chunks[1:]:
            starts.setdefault(round(chunk[0].x0), set()).add(n)
    for line in lines:
        cuts = set()
        found = _numbers(line)
        for k, (first, last) in enumerate(found):
            end = line.words[last].x1
            if any(abs(end - edge) <= 0.6 for edge in edges) or (k and found[k - 1][1] == first - 1):
                cuts.add(id(line.words[first]))
        for word in line.words:
            if (whole and word.new) or len(starts.get(round(word.x0), ())) > 1:
                cuts.add(id(word))
        chunks: list[list[Word]] = []
        for chunk in line.chunks:
            at = [n for n, word in enumerate(chunk) if n and id(word) in cuts]
            chunks += [chunk[a:b] for a, b in pairwise([0, *at, len(chunk)])]
        line.chunks = chunks
    return lines


def rulings(shapes: list) -> tuple[list[tuple[float, float, float]], list[tuple[float, float, float]]]:
    """Level lines (height, left, right) and upright ones (place, bottom, top), also the edges of filled areas."""
    level: list[tuple[float, float, float]] = []
    upright: list[tuple[float, float, float]] = []
    for s in shapes:
        wide, high = s.x1 - s.x0, s.y1 - s.y0
        if high < _THIN <= wide:
            level.append(((s.y0 + s.y1) / 2, s.x0, s.x1))
        elif wide < _THIN <= high:
            upright.append(((s.x0 + s.x1) / 2, s.y0, s.y1))
        elif min(wide, high) >= 7:
            level += [(s.y0, s.x0, s.x1), (s.y1, s.x0, s.x1)]
            upright += [(s.x0, s.y0, s.y1), (s.x1, s.y0, s.y1)]
    return level, upright


def _joined(level: list[tuple[float, float, float]]) -> list[tuple[float, float, float]]:
    """Level lines that are drawn cell by cell become one."""
    out: list[list[float]] = []
    for y, x0, x1 in sorted(level, key=lambda one: (round(one[0]), one[1])):
        near = next((o for o in reversed(out[-12:]) if abs(o[0] - y) <= 1.6 and x0 <= o[2] + 4 and x1 >= o[1] - 4), None)
        if near:
            near[1], near[2] = min(near[1], x0), max(near[2], x1)
        else:
            out.append([y, x0, x1])
    return sorted(((y, a, b) for y, a, b in out), reverse=True)


def _gaps(line: _Line) -> list[tuple[float, float]]:
    """Free room between the pieces of a line, and beside them."""
    ends = [(c[0].x0, max(w.x1 for w in c)) for c in line.chunks]
    inner = [(a[1], b[0]) for a, b in pairwise(ends)]
    return [(-1e6, ends[0][0]), *inner, (ends[-1][1], 1e6)]


def _shared(a: list[tuple[float, float]], b: list[tuple[float, float]], least: float) -> list[tuple[float, float]]:
    out = []
    for x0, x1 in a:
        for y0, y1 in b:
            low, high = max(x0, y0), min(x1, y1)
            if high - low >= least:
                out.append((low, high))
    return out


def _listed(line: _Line) -> bool:
    """A point of a list, or a box and what it says."""
    return len(line.chunks) == 2 and bool(_MARK.match(_text([line.chunks[0]])))


def _wide(line: _Line, upright: list[tuple[float, float, float]]) -> bool:
    if _listed(line):
        return False
    if len(line.chunks) > 2 and len(_numbers(line)) > 1:
        return True
    for a, b in pairwise(line.chunks):
        left, right = max(w.x1 for w in a), b[0].x0
        if right - left >= _COLUMN_GAP * line.size:
            return True
        if any(left - 1 <= x <= right + 1 and low <= line.y + 0.3 * line.size <= high for x, low, high in upright):
            return True
    return False


def _regions(lines: list[_Line], level: list, upright: list) -> list[list[_Line]]:
    """Lines that follow one another and leave the same room free between their pieces."""
    out: list[list[_Line]] = []
    here: list[_Line] = []
    free: list[tuple[float, float]] = []
    waiting: list[_Line] = []  # lines without a gap: they belong to a table only when it goes on behind them

    def close() -> None:
        nonlocal here, free, waiting
        if here:
            for one in waiting:  # the last cell can have more lines
                if not _belongs(one, here[-1], here):
                    break
                here.append(one)
            out.append(here)
        here, free, waiting = [], [], []

    heights = [y for y, _, _ in level]
    for line in lines:
        gapped = _wide(line, upright) or (bool(here) and len(line.chunks) > 1 and not _listed(line))
        begun = [one.words[0].text[:1].isdigit() for one in here[1:] if len(one.chunks) > 1]
        if line.whole and len(line.words) > 3 and line.words[0].text.isalpha() and 2 * sum(begun) > len(begun):
            gapped = False  # a sentence behind the table, whose words stand under its columns by chance
        if here:
            above = (waiting or here)[-1]
            step = above.y - line.y
            ruled = any(line.y < y < above.y for y in heights)
            before = any(y > here[0].y for y in heights if y - here[0].y < 2.2 * here[0].size) or any(
                here[-1].y < y < here[0].y for y in heights
            )
            same = gapped and len(line.chunks) >= len(here[-1].chunks) > 2  # the line under every fifth row is not the end
            far = 5 if (ruled and before) or (len(line.chunks) > 2 and _alike(line, here)) else 2.6
            if step > far * max(line.size, above.size) or (
                ruled and not before and not same and len(here) > 1
            ):
                close()
        if not here:
            if gapped:
                here, free = [line], _gaps(line)
            continue
        least = (0.06 if gapped and len(here[-1].chunks) > 2 else 0.3) * line.size
        left = _shared(free, _gaps(line), least)
        x0, x1 = min(w.x0 for one in here for w in one.words), max(w.x1 for one in here for w in one.words)
        inner = [g for g in left if g[0] > x0 and g[1] < x1]
        had = sum(g[0] > x0 and g[1] < x1 for g in free)
        pieces = max(len(one.chunks) for one in here)
        usual = statistics.median_low([len(one.chunks) for one in here])
        own = [g for g in _gaps(line)[1:-1] if _shared([g], [f for f in free if f[0] > x0 and f[1] < x1], 0.1)]
        size = statistics.median(one.size for one in here)
        if gapped and not own and pieces > 2:
            inner = []  # its pieces stand in one column: it is no row of this table
        if not gapped and (line.size > 1.08 * size or (len(inner) < had and not (ruled and before))):
            inner = []  # a heading or a paragraph behind it
        form = len(here) > 1 and usual == len(here[0].chunks) == 2  # labels and what stands beside them
        row = _alike(line, here) and here[-1].y - line.y < 1.2 * max([a.y - b.y for a, b in pairwise(here)] or [0])
        if gapped and ((had > 2 and 2 * len(inner) < had and not row) or (form and len(line.chunks) > 3)):
            inner = []  # another table begins right behind the first
        if not gapped:
            if (inner and len(waiting) < 4) or _belongs(line, (waiting or here)[-1], here):
                waiting.append(line)
            else:
                close()
            continue
        if not inner:
            close()
            here, free = [line], _gaps(line)
            continue
        for w in waiting:
            left = _shared(left, _gaps(w), least)
        here += [*waiting, line]
        free, waiting = left, []
    close()
    return [one for one in out if sum(len(line.chunks) > 1 for line in one) > 1]


def _alike(line: _Line, here: list[_Line]) -> bool:
    """Whether each piece of a line stands under one of the lines before: at its left or right edge, or in its middle."""
    places = [(c[0].x0, max(w.x1 for w in c)) for one in here[-9:] for c in one.chunks]
    mine = [(c[0].x0, max(w.x1 for w in c)) for c in line.chunks]
    near = [any(min(abs(a - c), abs(b - d), abs(a + b - c - d) / 2) < 0.7 for c, d in places) for a, b in mine]
    return len(mine) > 1 and all(near)


def _belongs(line: _Line, last: _Line, here: list[_Line]) -> bool:
    """Whether a last line without a gap still belongs to a table: close under it, and as one more line of a cell."""
    x0, x1 = min(w.x0 for one in here for w in one.words), max(w.x1 for one in here for w in one.words)
    a, b = line.words[0].x0, line.words[-1].x1
    first = min(one.chunks[0][0].x0 for one in here)
    if a <= first + line.size or last.y - line.y > 2 * line.size:
        return False
    cells = [(c[0].x0, max(w.x1 for w in c)) for one in here for c in one.chunks if c[0].x0 > first + line.size]
    beside = any(min(abs(a - c), abs(b - d), abs(a + b - c - d) / 2) < 0.7 for c, d in cells)
    close = last.y - line.y <= 1.45 * line.size and b - a < 0.5 * (x1 - x0)
    return b <= x1 + (0.25 * (x1 - x0) if beside else 1) and (beside or close)


def _frames(upright: list[tuple[float, float, float]]) -> list[tuple[float, float, float, float]]:
    """The grids that are drawn on a page: left, bottom, right, top. Their upright lines can be drawn cell by cell."""
    long: list[list[float]] = []
    for x, low, high in sorted(upright, key=lambda one: (round(one[0]), one[1])):
        near = next((o for o in reversed(long[-9:]) if abs(o[0] - x) <= 1.6 and low <= o[2] + 2 and high >= o[1] - 2), None)
        if near:
            near[1], near[2] = min(near[1], low), max(near[2], high)
        else:
            long.append([x, low, high])
    out: list[list[list[float]]] = []
    for one in sorted(long):
        some = next((o for o in out if abs(o[0][1] - one[1]) <= 3 and abs(o[0][2] - one[2]) <= 3), None)
        if some:
            some.append(one)
        else:
            out.append([one])
    return [(some[0][0], some[0][1], some[-1][0], some[0][2]) for some in out if len({round(o[0] / 3) for o in some}) > 2]


def _in_frames(lines: list[_Line], level: list, upright: list) -> list[list[_Line]]:
    """The lines inside of each drawn grid."""
    out = []
    for x0, low, x1, high in _frames(upright):
        inside = [line for line in lines if low < line.y + 0.2 * line.size < high]
        rows = any(low + 3 < y < high - 3 and a < x0 + 3 and b > x1 - 3 for y, a, b in level)  # else it is one shaded row
        if len(inside) > 1 and rows and all(x0 - 2 < line.words[0].x0 and line.words[-1].x1 < x1 + 2 for line in inside):
            out.append(inside)
    return out


def _borders(lines: list[_Line], level: list, upright: list) -> list[float] | None:
    """The borders between the columns where a drawn grid says them, else nothing."""
    low, high = lines[-1].low, lines[0].high
    left = min(w.x0 for line in lines for w in line.words)
    right = max(w.x1 for line in lines for w in line.words)
    size = statistics.median(line.size for line in lines)
    places: list[list[tuple[float, float, float]]] = []
    for one in sorted(upright):  # lines that are drawn cell by cell
        if min(one[2], high) > max(one[1], low) and left - 3 * size < one[0] < right + 3 * size:
            if places and one[0] - places[-1][-1][0] <= 1.6:
                places[-1].append(one)
            else:
                places.append([one])
    drawn = []
    for some in places:
        covered, at = 0.0, low
        for _, a, b in sorted(some, key=lambda one: one[1]):
            covered += max(0.0, min(b, high) - max(a, at))
            at = max(at, min(b, high))
        if covered > 0.8 * (high - low):
            drawn.append(statistics.median(x for x, *_ in some))
    if len(drawn) < 3 or drawn[0] > left + 1 or drawn[-1] < right - 1:
        return None
    # Room between two tables is no column.
    empty = [
        n
        for n, (a, b) in enumerate(pairwise(drawn))
        if not any(a < (w.x0 + w.x1) / 2 < b for line in lines for w in line.words)
        and not any(x0 <= a + 1 and x1 >= b - 1 and low < y < high for y, x0, x1 in level)
    ]
    return [x for n, x in enumerate(drawn[1:-1], 1) if n - 1 not in empty]


def _columns(lines: list[_Line], upright: list) -> list[tuple[float, float]]:
    """The rooms between the columns, each as its left and right end."""
    size = statistics.median(line.size for line in lines)
    pieces = [(c[0].x0, max(w.x1 for w in c)) for line in lines for c in line.chunks]
    left, right = min(a for a, _ in pieces), max(b for _, b in pieces)
    allowed = 0 if len(lines) < 12 else int(0.06 * len(lines))
    edges = _edges(lines)
    whole = _whole_texts(lines)
    steps = sorted([(a, 1) for a, _ in pieces] + [(b, -1) for _, b in pieces], key=lambda one: (one[0], -one[1]))
    rooms, over, start = [], 0, left
    for x, change in steps:
        was = over
        over += change
        if was > allowed >= over:
            start = x
        elif was <= allowed < over and x > start > left:
            rooms.append((start, x))
    # What stands in such a room by itself is no odd line across it, but a column with few entries, or with only a head.
    several = [
        (c[0].x0, max(w.x1 for w in c))
        for line in lines
        for c in line.chunks
        if len(line.chunks) > 1 or _AMOUNT.match(_text([c]))
    ]
    out = []
    for a, b in rooms:
        for x0, x1 in sorted(one for one in several if one[0] > a and one[1] < b) if allowed else ():
            out.append((a, x0))
            a = max(a, x1)
        out.append((a, b))

    def is_room(a: float, b: float) -> bool:
        if b - a >= _RIVER * size:
            return True
        if b - a < 0.08 * size:
            return False
        if whole and sum(c[0].new and c[0].x0 - b < 0.1 for line in lines for c in line.chunks[1:]) > 0:
            return True
        behind = next((edge for edge in edges if edge > b), None)
        return any(abs(a - edge) <= 0.6 for edge in edges) or (
            behind is not None and sum(x0 >= b - 0.1 and abs(x1 - behind) <= 0.6 for x0, x1 in pieces) > 1
        )

    out = [one for one in out if is_room(*one)]
    low, high = lines[-1].low, lines[0].high
    for x in sorted({round(x, 1) for x, a, b in upright if min(b, high) - max(a, low) > 0.6 * (high - low) and left < x < right}):
        if not any(a - 2 <= x <= b + 2 for a, b in out) and not any(abs(x - (a + b) / 2) < size for a, b in out):
            crossing = sum(a < x - 1 and b > x + 1 for a, b in pieces)
            if crossing <= max(1, allowed):
                out.append((x, x))
    return sorted(out)


def _by_column(line: _Line, middles: list[float], drawn: bool = False) -> tuple[list[tuple[int, list[Word]]], bool]:
    """The pieces of a line with the number of their column, and whether one of them reaches over two."""
    out: list[tuple[int, list[Word]]] = []
    across = False
    for chunk in line.chunks:
        x0, x1 = chunk[0].x0, max(w.x1 for w in chunk)
        first, last = bisect_left(middles, x0 + 0.5), bisect_left(middles, x1 - 0.5)
        if first == last:
            out.append((first, chunk))
            continue
        # A heading over several columns stays whole. Where words end right at the border, they are two cells.
        parts: dict[int, list[Word]] = {}
        for word in chunk:
            parts.setdefault(bisect_left(middles, (word.x0 + word.x1) / 2), []).append(word)
        numbers = [any(ch.isdigit() for ch in "".join(w.text for w in part)) for part in parts.values()]
        pairs = list(pairwise(parts.values()))
        cut = all(a[-1].x1 <= m <= b[0].x0 for a, b in pairs for m in middles if a[-1].x0 < m < b[0].x1)
        if len(parts) > 1 and cut and (drawn or any(numbers[1:])):
            out += parts.items()
        elif out and out[-1][0] == first and x0 - max(w.x1 for w in out[-1][1]) >= _RIVER * line.size:
            out.append((first + 1, chunk))  # a wide head: the column before has its own
        else:
            out.append((first, chunk))
        across = across or any(numbers)
    return out, across


@dataclass
class _Band:
    cells: dict[int, list[list[Word]]]
    top: float
    bottom: float
    y: float
    size: float
    first: float = 0.0  # where its uppermost line stands


def _bands(lines: list[_Line], middles: list[float], drawn: bool = False) -> tuple[list[_Band], bool]:
    """Lines as cells. Those that stand half beside one another, as in cells that are centred, are one."""
    out: list[_Band] = []
    unsure = False
    for line in lines:
        pieces, across = _by_column(line, middles, drawn)
        unsure = unsure or across
        last = out[-1] if out else None
        if not last or last.bottom - line.high >= -0.12 * line.size:
            last = _Band({}, line.high, line.low, line.y, line.size, line.y)
            out.append(last)
        for column, words in pieces:
            runs = last.cells.setdefault(column, [])
            if runs and abs(runs[-1][0].y - words[0].y) < 0.18 * line.size:
                runs[-1] = runs[-1] + words
            else:
                runs.append(words)
        last.bottom, last.y = min(last.bottom, line.low), min(last.y, line.y)
    return out, unsure


def _text(cell: list[list[Word]]) -> str:
    return " ".join(w.text for run in cell for w in run)


def _amounts(cells: dict[int, list[list[Word]]]) -> set[int]:
    return {c for c, cell in cells.items() if _AMOUNT.match(_text(cell[:1])) or _AMOUNT.match(_text(cell))}


def _fits(above: _Band, below: _Band, ends: list[float]) -> bool:
    """Whether what stands below would have had room above in every column of both. Then it did not go on there."""
    both = set(above.cells) & set(below.cells)
    for column in both:
        end, first = above.cells[column][-1][-1], below.cells[column][0][0]
        if end.x1 + 0.35 * end.size + (first.x1 - first.x0) > ends[column]:
            return False
    return True


def _clash(part: list[_Band], money: set[int]) -> bool:
    """Whether bands cannot be one row: two amounts in one column, or two entries that begin."""
    seen = [_amounts(b.cells) & money for b in part]
    first = part[0].cells
    head = 0 in first and len(first) > 1 and not any(ch.isdigit() for cell in first.values() for ch in _text(cell))
    if head and any(0 in b.cells and some for b, some in zip(part[1:], seen[1:], strict=True)):
        return True  # the head and the first row
    again = any(a & b for n, a in enumerate(seen) for b in seen[n + 1 :])
    return again or sum(0 in b.cells and bool(some) for b, some in zip(part, seen, strict=True)) > 1


def _rows(bands: list[_Band], level: list, x0: float, x1: float, count: int) -> tuple[list[list[_Band]], bool]:
    """The bands of each row, and whether that is certain. Lines of one cell stand closer than two rows do. Where they do not,
    all of the table has to say in one way whether a line belongs to the row above it or to the one below it."""
    ends = [max((w.x1 for b in bands for run in b.cells.get(c, []) for w in run), default=0.0) for c in range(count)]
    heights = [y for y, a, b in level if min(b, x1) - max(a, x0) > 0.6 * (x1 - x0)]
    ruled = [any(b.first + 0.35 * b.size < y < a.y + 0.2 * a.size for y in heights) for a, b in pairwise(bands)]
    steps = [(a.y - b.first) / max(a.size, b.size) for a, b in pairwise(bands)]
    # Columns of amounts: 2026 at the end of "Yuran tahunan 2026" is none.
    held = [_amounts(b.cells) for b in bands]
    money = {c for c in range(count) if 2 * sum(c in some for some in held) >= sum(c in b.cells for b in bands)}
    full = [bool(_amounts(b.cells) & money) or (0 in b.cells and len(b.cells) > 1) for b in bands]
    rowish = [step for step, a, b in zip(steps, full, full[1:], strict=False) if a and b]
    lead = min(steps, default=0.0)
    wide = [step for step in rowish if step > 1.1 * lead] or ([] if rowish else [step for step in steps if step > 1.1 * lead])
    typical = statistics.median(wide or rowish or [0.0])

    def joined(typical: float) -> list[list[int]]:
        out = [[0]]
        for n, step in enumerate(steps, 1):
            if step < 0.92 * typical and not ruled[n - 1]:
                out[-1].append(n)
            else:
                out.append([n])
        return out

    def of(numbers: list[int]) -> list[_Band]:
        return [bands[n] for n in numbers]

    unsure = False
    lined = sum(line for line, a, b in zip(ruled, full, full[1:], strict=False) if a and b)
    if sum(ruled) > 1 and lined >= 0.6 * max(1, len(rowish)):  # a line under each row
        parts = [[0]]
        entry = [bool(_amounts(b.cells) & money) and 0 in b.cells for b in bands]
        entry[0] = True  # the head
        between = statistics.median(step for step, line in zip(steps, ruled, strict=True) if line)
        for n, line in enumerate(ruled, 1):
            apart = full[n - 1] and full[n] and steps[n - 1] >= 0.92 * between
            unsure = unsure or (apart and not line and between < 1.1 * lead and not (entry[n - 1] and entry[n]))
            if line or apart:
                parts.append([n])
            else:
                parts[-1].append(n)
        if not any(_clash(of(part), money) for part in parts):
            return [of(part) for part in parts], unsure
        unsure = True
    groups = joined(typical)
    several = [group for group in groups if len(group) > 1]
    clashing = sum(_clash(of(group), money) for group in several)
    pairs = [(a, b) for group in several for a, b in pairwise(group)]
    loose = pairs and all(full[a] and full[b] and _fits(bands[a], bands[b], ends) for a, b in pairs)
    if several and (2 * clashing > len(several) or loose):  # not the lines of cells are that close, but the rows
        typical = statistics.median(rowish) if rowish else 0.0
        groups = joined(typical)
        clashing = sum(_clash(of(group), money) for group in groups if len(group) > 1)
    unsure = unsure or clashing > 0
    # Lines without an amount or a beginning, as far from the row above as from the one below.
    votes = {"up": 0, "down": 0}
    open_: list[tuple[int, bool, bool]] = []
    for n, group in enumerate(groups):
        if any(full[k] for k in group):
            continue
        whole = _whole(of(group))
        if n == 0 and len(whole.cells) > 1:
            continue  # the head
        heading = set(whole.cells) == {0} and _text(whole.cells[0])[:1].isupper()
        up, down = n > 0 and not ruled[group[0] - 1], n + 1 < len(groups) and not ruled[group[-1]]
        above, below = steps[group[0] - 1] if n else 9.0, steps[group[-1]] if n + 1 < len(groups) else 9.0
        up = up and above < 1.75 and set(whole.cells) <= set(_whole(of(groups[n - 1])).cells)
        down = down and below < 1.75 and set(whole.cells) <= set(_whole(of(groups[n + 1])).cells)
        up = up and not _fits(_whole(of(groups[n - 1])), whole, ends)
        down = down and not _fits(whole, _whole(of(groups[n + 1])), ends)
        if heading and typical > 1.6:
            continue
        if up or down:
            open_.append((n, up, down))
            votes["up"] += up and not down
            votes["down"] += down and not up
        elif 0 not in whole.cells:
            unsure = True  # words that belong to no row
    out = [of(group) for group in groups]
    unsure = unsure or (bool(open_) and not (votes["up"] and not votes["down"]))
    for n, up, _ in reversed(open_):
        if up and votes["up"] > votes["down"]:
            out[n - 1 : n + 1] = [out[n - 1] + out[n]]
    return out, unsure or _no_border(out, heights, ends)


def _no_border(rows: list[list[_Band]], heights: list[float], ends: list[float]) -> bool:
    """Whether two rows stand no further apart than the lines of a cell, and nothing else says where one of them ends. When each
    row begins with its amounts, and no line that goes on had room on the line above, it is certain all the same."""

    close, begun = False, True
    before: dict[int, tuple[list[float], float]] = {}
    for row in rows:
        now: dict[int, tuple[list[float], float]] = {}
        for c, runs in _whole(row).cells.items():
            words = [word for run in runs for word in run]
            now[c] = sorted({round(word.y, 1) for word in words}, reverse=True), max(word.size for word in words)
        within = [_steps(ys, size) for ys, size in [*now.values(), *before.values()]]
        most = max((step for steps in within for step in steps), default=0.0)
        for c in now.keys() & before.keys():
            (above, size), (below, _) = before[c], now[c]
            lined = any(below[0] + 0.35 * size < y < above[-1] + 0.2 * size for y in heights)
            close = close or (not lined and above[-1] - below[0] < 1.08 * most)
        top = max(ys[0] for ys, _ in now.values())
        begun = begun and any(top - now[c][0][0] < 0.3 * now[c][1] for c in {0, *_amounts(_whole(row).cells)} & now.keys())
        before = now
    return close and (not begun or any(_fits(a, b, ends) for row in rows for a, b in pairwise(row)))


def _steps(ys: list[float], size: float) -> list[float]:
    """The rooms between the lines of a cell. Parts of one line, a little raised or lowered, are no lines."""
    return [a - b for a, b in pairwise(ys) if a - b > 0.3 * size]


def _whole(row: list[_Band]) -> _Band:
    cells: dict[int, list[list[Word]]] = {}
    for band in row:
        for column, runs in band.cells.items():
            cells.setdefault(column, []).extend(runs)
    return _Band(cells, row[0].top, row[-1].bottom, row[-1].y, row[-1].size, row[0].first)


def _prose(lines: list[_Line], middles: list[float], level: list) -> bool:
    """Whether sentences flow through the columns: most of their lines are filled up to the edge."""
    x0, x1 = min(line.words[0].x0 for line in lines), max(line.words[-1].x1 for line in lines)
    inside = [y for y, a, b in level if lines[-1].low < y < lines[0].low and min(b, x1) - max(a, x0) > 0.6 * (x1 - x0)]
    if len(inside) > 1:
        return False
    columns: list[list[list[Word]]] = [[] for _ in range(len(middles) + 1)]
    for line in lines:
        for column, words in _by_column(line, middles)[0]:
            columns[column].append(words)
    columns = [some for some in columns if some]
    if len(columns) == 2 and sum(bool(_MARK.match(_text([c]))) for c in columns[0]) >= 0.7 * len(columns[0]):
        return True  # the numbers of a list, and what stands beside them
    flowing = 0
    for some in columns:
        start, end = min(c[0].x0 for c in some), max(c[-1].x1 for c in some)
        size = some[0][0].size
        if len(some) < 3:  # two lines of an article beside two lines of another one
            flowing += max(len(_text([c])) for c in some) >= 3 * _SHORT and end - start >= 15 * size
            continue
        full = [c for c in some if c[-1].x1 - start >= 0.75 * (end - start) and len(_text([c])) >= _SHORT and len(c) > 1]
        flowing += len(full) >= 0.6 * len(some) and end - start >= 10 * size
    return flowing >= 2


def find(chars: list, shapes: list, before: Table | None = None) -> list[Table]:
    """The tables of a page from top to bottom. `before`: the last one of the page before, which can go on here. Whatever goes
    wrong here, the words are still read: line by line from left to right, and the page is named."""
    try:
        return _find(chars, shapes, before)
    except Exception:  # no table may keep a file from being read
        return [_as_lines(chars)] if any(char.get_text().strip() for char in chars) else []


def _as_lines(chars: list) -> Table:
    """Lines from left to right without any columns."""
    lines: list[list[Word]] = []
    for word in sorted(words_of(chars), key=lambda w: (-w.y, w.x0)):
        if lines and lines[-1][0].y - word.y <= 0.3 * max(word.size, 1):
            lines[-1].append(word)
        else:
            lines.append([word])
    return _flat([sorted(line, key=lambda w: w.x0) for line in lines])


def _flat(lines: list[list[Word]]) -> Table:
    edge = [(min(w.x0 for line in lines for w in line), max(w.x1 for line in lines for w in line))]
    return Table([Row([[Run(line)]]) for line in lines], edge, unsure=True)


def _find(chars: list, shapes: list, before: Table | None) -> list[Table]:
    level, upright = rulings(shapes)
    level = _joined(level)
    out: list[Table] = []
    lines = _lines(words_of(chars))
    if before is not None and len(before.columns) < 2:
        before = None
    regions = _in_frames(lines, level, upright)
    held = {id(line) for region in regions for line in region}
    regions += _regions([line for line in lines if id(line) not in held], level, upright)
    regions.sort(key=lambda region: -region[0].y)
    alone = lines[:1]
    if before and alone and not any(alone[0] in region for region in regions[:1]) and _begins(alone[0]):
        regions = [alone, *regions]  # only one row is left for this page
    taken: set[int] = set()
    for region in regions:
        try:
            table = _table(region, level, upright, None if out else before)
        except Exception:  # see above
            table = _flat([line.words for line in region])
        if table:
            table.unsure = table.unsure or _left_over(table, region, lines)
            out.append(table)
        elif any(map(_rowlike, region)) or sum(len(_numbers(line)) > 1 and len(line.chunks) > 1 for line in region) > 2:
            table = _flat([line.words for line in region])  # it has the figures of a table, and no columns were found
            out.append(table)
        if table:
            taken |= {id(line) for line in region}
    out += _rest(lines, taken, before)
    out.sort(key=lambda table: -table.box[3])
    for table in out:
        table.unsure = table.unsure or _beside(table, lines, taken)
    for one, two in pairwise(out):  # a table that fell into two
        if (len(two.columns) > 2 or _under(one, two)) and any(_AMOUNT.match(_cell(cell)) for cell in two.rows[0].cells):
            size = two.rows[0].cells and max(run.height for cell in two.rows[0].cells for run in cell)
            two.unsure = two.unsure or 0 < one.box[1] - two.box[3] < 4 * (size or 0)
    return out


def _under(one: Table, two: Table) -> bool:
    """Whether the pieces of a table all stand under columns of the one above it."""

    def places(table: Table) -> list[tuple[float, float]]:
        return [(run.x0, run.x1) for row in table.rows for cell in row.cells for run in cell]

    above = places(one)
    return all(any(min(abs(a - c), abs(b - d), abs(a + b - c - d) / 2) < 0.7 for c, d in above) for a, b in places(two))


def _rowlike(line: _Line) -> bool:
    """A line with the look of a row: three pieces or more, one of them an amount."""
    rooms = [b[0].x0 - a[-1].x1 for a, b in pairwise(line.chunks)]
    signs = "".join(word.text for word in line.words)
    if len(line.chunks) > 1 and len(re.findall(r"\d[.,]\d\d(?!\d)", signs)) > 1 and line.words[0].text[:1].isdigit():
        return True
    figures = sum(chunk[0].text[:1].isdigit() or bool(_AMOUNT.match(_text([chunk]))) for chunk in line.chunks)
    close = figures > 1 and len(signs) > 8 and sum(map(str.isdigit, signs)) >= 0.3 * len(signs)  # no words of a justified line
    return (close or sum(room >= _COLUMN_GAP * line.size for room in rooms) > 1) and _begins(line)


def _rest(lines: list[_Line], taken: set[int], before: Table | None) -> list[Table]:
    """Lines that look like rows and came into no table, and at the top of a page the rest of a cell of the page before."""
    out: list[list[_Line]] = []
    last = None
    for n, line in enumerate(lines):
        top = n == 0 or (n < 4 and not any(id(one) in taken for one in lines[:n]) and len(lines[0].chunks) > 2)
        over = top and before is not None and _hangs(line, before)
        if id(line) in taken or not (over or _rowlike(line)):
            last = None
            continue
        if last is None:
            out.append([])
        out[-1].append(line)
        last = line
    return [_flat([line.words for line in some]) for some in out]


def _hangs(line: _Line, before: Table) -> bool:
    """Whether a line stands where a column of the table before begins, but not the first one."""
    if not any(sum(ch.isalpha() for ch in word.text) > 2 for word in line.words):
        return False  # the number of the page
    starts = {round(row.cells[c][0].x0) for row in before.rows for c in range(1, len(before.columns)) if row.cells[c]}
    margin = min(run.x0 for row in before.rows for cell in row.cells for run in cell)
    return line.words[0].x0 > margin + line.size and any(abs(line.words[0].x0 - x) <= 1 for x in starts)


def _beside(table: Table, lines: list[_Line], taken: set[int]) -> bool:
    """Whether a line with several pieces stands right at a table and was not taken: a head, or a row."""
    _, low, _, high = table.box
    places = [(run.x0, run.x1) for row in table.rows for cell in row.cells for run in cell]
    bare = not table.goes_on and any(_AMOUNT.match(_cell(cell)) for cell in table.rows[0].cells)
    for line in lines:
        if id(line) in taken or len(line.chunks) < 2:
            continue
        mine = [(c[0].x0, max(w.x1 for w in c)) for c in line.chunks]
        under = all(any(min(abs(a - c), abs(b - d), abs(a + b - c - d) / 2) < 0.7 for c, d in places) for a, b in mine)
        rooms = sum(b - a >= _COLUMN_GAP * line.size for (_, a), (b, _) in pairwise(mine))
        if bare and 0 < line.y - high < 2.5 * line.size and (rooms or len(mine) > 2):
            return True  # the head
        if (rooms > 1 or (under and _begins(line))) and min(abs(line.y - high), abs(low - line.high)) < 2.5 * line.size:
            return True
    return False


def _cell(cell: list[Run]) -> str:
    return _text([run.words for run in cell])


def _begins(line: _Line) -> bool:
    return len(line.chunks) > 1 and any(_AMOUNT.match(_text([c])) for c in line.chunks)


def _torn(table: Table) -> bool:
    """Whether a row looks like the rest of another one, as it has neither a beginning nor an amount, or whether a column has no
    head where the head beside it has several words."""
    said = [[_cell(cell) for cell in row.cells] for row in table.rows]
    below = said if any(map(_AMOUNT.match, said[0])) else said[1:]
    begun = sum(bool(row[0]) for row in said)
    sums = [
        2 * sum(bool(_AMOUNT.match(row[c])) for row in below) > sum(bool(row[c]) for row in below) for c in range(len(said[0]))
    ]
    if 2 * begun > len(said) and any(
        not row[0] and not any(_AMOUNT.match(cell) and there for cell, there in zip(row, sums, strict=True)) for row in said[1:]
    ):
        return True
    amounts = [any(map(_AMOUNT.match, row)) for row in said]
    if len(said) > 2 and len(said[0]) > 2 and not any(amounts[:2]) and 2 * sum(amounts) >= len(said) - 2:
        step = min(r.y0 for c in table.rows[0].cells for r in c) - max(r.y0 for c in table.rows[1].cells for r in c)
        size = max(r.words[0].size for c in table.rows[0].cells for r in c)
        if step < 1.75 * size:
            return True  # one head of two lines, or two heads
    last = said[-1]
    if last[0][:1].isdigit() and len(said) > 2 and sum(row[0][:1].isdigit() for row in said) >= len(said) - 1:
        others = [row for row in said[:-1] if row[0][:1].isdigit()]
        if any(not last[c] and not sums[c] and all(row[c] for row in others) for c in range(len(last))):
            return True  # the page ends inside of this row
    if len(said) < 2:
        return False
    behind = [sum(bool(_BEHIND_WORDS.search(cell)) for cell in column) for column in zip(*said[1:], strict=True)]
    if len(said[0]) > 2 and any(
        len(head.split()) > 1 and n and 2 * n >= len(said) - 1 for head, n in zip(said[0], behind, strict=True)
    ):
        return True  # a text and the amount of the next column
    glued = [[bool(_GLUED.match(cell)) for cell in column] for column in zip(*said[1:], strict=True)]
    if len(said[0]) > 2 and any(sum(some) > 1 or (sum(some) == 1 and len(some) < 3) for some in glued):
        return True  # an amount and the text of the next column
    if not said[0][0] and len(said) > 1 and not any(map(_AMOUNT.match, said[0])) and any(map(_AMOUNT.match, said[1])):
        return sum(map(bool, said[0])) < len(said[0]) - 1
    heads = said[: next((n for n, row in enumerate(said) if any(map(_AMOUNT.match, row))), 0)]
    if not heads:
        return False
    over = [" ".join(row[c] for row in heads if row[c]) for c in range(len(said[0]))]
    lone = [n for n, head in enumerate(over) if not head and any(row[n] for row in said)]
    bare = [n for n, head in enumerate(over) if head and not any(row[n] for row in said[len(heads) :])]
    if bare and len(said) > len(heads):
        for n in {*range(len(over))} - {*bare, *lone}:
            ends = [(min(r.x0 for r in row.cells[n]), max(r.x1 for r in row.cells[n])) for row in table.rows if row.cells[n]]
            if all(b <= ends[0][0] or a >= ends[0][1] for a, b in ends[1:]) and any(abs(n - m) == 1 for m in bare):
                return True  # no amount stands under the head, and the head beside it has none
    if bare and lone:
        return True
    for n in bare:
        for one, two in ((n - 1, n), (n, n + 1)):
            a, b = (table.rows[0].cells[m] if 0 <= m < len(over) else [] for m in (one, two))
            if a and b and 0 <= min(r.x0 for r in b) - max(r.x1 for r in a) < 0.42 * a[0].words[0].size:
                return True  # one head that was cut at a space
    return any(len(over[n + side].split()) > 1 for n in lone for side in (-1, 1) if 0 <= n + side < len(over))


def _left_over(table: Table, region: list[_Line], lines: list[_Line]) -> bool:
    """Whether a line right above or below the table stands in one of its columns behind the first and was not taken."""
    x0, _, x1, _ = table.box
    mine = {id(line) for line in region}
    for n, line in enumerate(lines):
        near = [other for other in lines[max(0, n - 1) : n + 2] if id(other) in mine]
        if id(line) in mine or not near:
            continue
        a, b = line.words[0].x0, line.words[-1].x1
        close = min(abs(line.y - other.y) for other in near) <= 2 * line.size
        second = table.columns[1][0] if len(table.columns) > 1 else x1
        starts = {round(cell[0].x0) for row in table.rows for cell in row.cells[1:] if cell}
        if close and a > second - 1 and ((b <= x1 + line.size and b - a < 0.6 * (x1 - x0)) or round(a) in starts):
            return True
        last = [cell[-1] for cell in table.rows[-1].cells[:1] if cell]
        if id(lines[n - 1]) in mine and last and len(line.chunks) == 1 and line.words[0].text[:1].islower() and abs(a - x0) < 1:
            text = _text([last[0].words])
            even = line.size == last[0].words[0].size
            if b < second and close and even and text[-1:] not in ".:;!?" and not _AMOUNT.match(text):
                return True  # the rest of the first cell of the last row
        step, first = line.y - table.box[3] + 0.72 * line.size, table.columns[0][1]
        low = _cell(table.rows[0].cells[0])[:1].islower()
        if low and n + 1 < len(lines) and id(lines[n + 1]) in mine and step < 1.75 * line.size and abs(a - x0) < 1 and b < first:
            return True  # the first line of the first head
    return False


def _table(lines: list[_Line], level: list, upright: list, before: Table | None) -> Table | None:
    figures = _begins(lines[0])
    drawn = _borders(lines, level, upright)
    rivers = [(x, x) for x in drawn] if drawn is not None else _columns(lines, upright)
    goes_on = before is not None and figures and _same(lines, before, len(rivers))
    if not rivers and not goes_on:
        return None
    middles = [(a + b) / 2 for a, b in rivers]
    unsure = before is not None and figures and not goes_on and len(rivers) + 1 != len(before.columns)
    if goes_on and before:  # also a column in which this page has nothing
        middles = [a for a, _ in before.columns[1:]]
    if drawn is None and _prose(lines, middles, level):
        return None
    bands, across = _bands(lines, middles, drawn is not None)
    unsure = unsure or across
    unsure = unsure or any(_twice(line, middles) for line in lines)
    if not goes_on and drawn is None:
        bands, middles, open_ = _fused(bands, middles)
        unsure = unsure or open_
    if not middles:
        return None
    x0, x1 = min(line.words[0].x0 for line in lines), max(line.words[-1].x1 for line in lines)
    parts, open_ = _rows(bands, level, x0, x1, len(middles) + 1)
    unsure = unsure or open_
    rows = []
    for row in parts:
        whole = _whole(row)
        rows.append(Row([[Run(words) for words in whole.cells.get(c, [])] for c in range(len(middles) + 1)]))
    if sum(sum(bool(cell) for cell in row.cells) > 1 for row in rows) < 2 and not goes_on:
        return None
    ends = [x0, *middles, x1]
    table = Table(rows, list(pairwise(ends)), unsure, goes_on)
    if before is not None and not goes_on and not figures:
        unsure = unsure or _other_head(rows[0], before.rows[0])
    table.unsure = unsure or _torn(table) or not _in_order(table, before if goes_on else None)
    return table


def _other_head(head: Row, before: Row) -> bool:
    """Whether a head that is printed again is not quite the one of the page before: it took in the rest of a row, or two columns
    became one."""
    now, was = (["".join(_cell(cell).split()) for cell in row.cells] for row in (head, before))
    if len(now) != len(was):
        return "".join(now) == "".join(was)
    same = sum(a == b for a, b in zip(now, was, strict=True))
    longer = all(a.startswith(b) or b.startswith(a) for a, b in zip(now, was, strict=True))
    return same < len(now) and (longer or same >= 0.5 * len(now))


def _twice(line: _Line, middles: list[float]) -> bool:
    """Whether two pieces with room between them came into one column. Only signs beside an amount or a line may."""
    for (one, a), (two, b) in pairwise(_by_column(line, middles)[0]):
        room = b[0].x0 - max(w.x1 for w in a) >= 0.75 * line.size
        if one == two and room and not (_BEFORE.match(a[-1].text) or _BEHIND.match(b[0].text) or _MARK.match(_text([a]))):
            return True
    return False


def _in_order(table: Table, before: Table | None) -> bool:
    """Whether the columns look like columns: amounts under one another at one edge, one amount in a cell, a head for each."""
    for c in range(len(table.columns)):
        cells = [(row.cells[c], _cell(row.cells[c])) for row in table.rows if row.cells[c]]
        said = [text for _, text in cells]
        if any(_TOGETHER.search(text) for text in said):
            return False
        if any(sum(_side(word) for word in text) > 1 for text in ([w for run in cell for w in run.words] for cell, _ in cells)):
            return False
        amounts = [run for cell, text in cells for run in cell if _AMOUNT.match(_text([run.words]))]
        if any(len(_numbers(_Line(run.words, 0, 1))) > 1 for run in amounts):
            return False
        mixed = [text for text in said if not _AMOUNT.match(text) and re.search(r"\d[.,]\d\d(?!\d)", text)]
        if mixed and 2 * len(amounts) >= len(said):
            return False
        if before:
            amounts += [run for row in before.rows for run in row.cells[c] if _AMOUNT.match(_text([run.words]))]
        if len(amounts) > 1:
            size = statistics.median(run.words[0].size for run in amounts)
            places = ([r.x0 for r in amounts], [r.x1 for r in amounts], [(r.x0 + r.x1) / 2 for r in amounts])
            if min(max(some) - min(some) for some in places) > 0.3 * size:
                return False
    return True


def _same(lines: list[_Line], before: Table, count: int) -> bool:
    """Whether the lines fit between the columns of the table before."""
    borders = [a for a, _ in before.columns[1:]]
    pieces = [(c[0].x0, max(w.x1 for w in c)) for line in lines for c in line.chunks]
    crossing = sum(any(a + 1 < x < b - 1 for x in borders) for a, b in pieces)
    left, right = before.box[0], before.box[2]
    inside = min(a for a, _ in pieces) >= left - 6 and max(b for _, b in pieces) <= right + 6
    return len(borders) >= count and inside and crossing <= 0.05 * len(pieces)


def _fused(bands: list[_Band], middles: list[float]) -> tuple[list[_Band], list[float], bool]:
    """A head that stands beside its amounts and not over them is no column of its own. The last: whether it could also be the
    head of another column."""
    c = 0
    unsure = False
    while c < len(middles):
        left = [n for n, b in enumerate(bands) if c in b.cells]
        right = [n for n, b in enumerate(bands) if c + 1 in b.cells]
        head = min([*left, *right], default=0) == 0 and len(left) == len(right) == 1
        apart = left and right and not set(left) & set(right) and (max(left) < min(right) or max(right) < min(left))
        if apart and min(len(left), len(right)) <= 2 and (max(len(left), len(right)) > 1 or head):
            other = c + 2 if left[0] < right[0] else c - 1  # the next one on the other side of the amounts
            entries = {n for n, b in enumerate(bands) if other in b.cells}
            unsure = unsure or (bool(entries) and max(entries) <= max(min(left, right, key=len)))
            for band in bands:
                cells: dict[int, list[list[Word]]] = {}
                for k, v in sorted(band.cells.items()):
                    cells.setdefault(k - (k > c), []).extend(v)
                band.cells = cells
            middles = middles[:c] + middles[c + 1 :]
        else:
            c += 1
    # The other head has amounts of its own after all.
    lone = any(max((n for n, b in enumerate(bands) if c in b.cells), default=0) == 0 for c in range(len(middles) + 1))
    return bands, middles, unsure and lone
