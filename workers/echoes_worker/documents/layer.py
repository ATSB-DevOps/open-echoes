"""A scanned page that a copier has read before: its reading against that of the model (contract sections 24 and 25).

The copier's reading stands beside a word of the model only where the words around it say that it belongs there. Everything else
that it has is a line of its own. Nothing is placed because it looks alike: a sum of money beside the wrong name is worse than one
that somebody has to look up. So a number stands beside another number only where a name or another word in the same line of the
copier says so, or in the same row of the page, once the other cells of its column have shown that the rows are right."""

from __future__ import annotations

from collections import Counter, defaultdict
from itertools import groupby, pairwise

from ..matching import SequenceMatcher
from ..readings import MOST_CHARS, share, tidy
from ..speech.words import join, signed, together, tokens, unspaced

ONLY_LAYER = "text_layer_only"
_ALIKE = 0.5
_FEW = 6  # so many more words at the edge of a paragraph belong to it; more are a passage that the other reader left out
_MOVED = 3  # as many words in a row, elsewhere on the page, are the same words in another order of reading
_ENOUGH = 3  # as many words around a place that both read alike say which place it is
_CERTAIN = 5  # and so many leave no doubt, even if a word of the place stands elsewhere too
_CONTEXT = 8  # words looked at on each side
_CELLS = 3_000_000  # most comparisons for the best order; a longer page is compared in a quicker way
_TRIES = 20_000  # the same to find a table that was read column by column
_BETTER = 1.3  # how many times more words must be the same in another order of reading
_MOST_BOXES = 3000  # a page with more pieces of text is no table that can be put into rows
_UNITS = frozenset(
    ["rm", "sen", "ringgit", "myr", "usd", "sgd", "eur", "gbp", "kg", "km", "no", "x", "元", "令", "吉", "仙"]
)  # beside every number, so they say nothing


def _number(word: str) -> bool:
    """An amount, a date or the like. "Lampiran3" is a word."""
    return any(map(str.isnumeric, word)) and sum(map(str.isalpha, word.removeprefix("rm"))) <= 2


def _name(word: str) -> bool:
    """Whether a word can say which row a number belongs to."""
    return any(map(str.isalpha, word)) and not _number(word) and word not in _UNITS and (len(word) > 1 or unspaced(word))


class _Words:
    """The words of one reading, and which of them the other one does not have."""

    def __init__(self, texts: list[str], told) -> None:
        self.shown = [tokens(text) for text in texts]
        self.read = told
        read = [[told(word) for word in signed(words)] for words in self.shown]
        self.places = [(n, i) for n, words in enumerate(read) for i, word in enumerate(words) if word]
        self.told = [read[n][i] for n, i in self.places]
        self.row = list(range(len(texts)))  # lines with one number here stand side by side on the page
        self.alone = set(range(len(self.places)))
        self.size = Counter(n for n, _ in self.places)
        self.where: dict[str, list[int]] = defaultdict(list)
        for at, word in enumerate(self.told):
            self.where[word].append(at)

    def line(self, at: int) -> int:
        return self.places[at][0]

    def said(self, first: int, last: int) -> list[str]:
        """The words first..last of one line, as they are written."""
        number, start = self.places[first]
        return self.shown[number][start : self.places[last][1] + 1]

    def all(self, places: list[int]) -> str | None:
        """These words together, in which an amount is the same however it is written. None when a sign needs the words around."""
        text = self.read(" ".join(word for row in self.rows(places) for word in self.said(row[0], row[-1])))
        signs = sorted(c for at in places for c in self.told[at] if not c.isalnum() and c != ".")  # .50 and .5 are the same
        return text if signs == sorted(c for c in text if not c.isalnum() and c not in " .") else None

    def begins(self, places: list[int]) -> str:
        """What the words begin with, a number or its currency; "" when they are not in a row in one line. RM 500 is 500 RM, but
        in RM 500 RM 600 it is not."""
        if self.line(places[0]) != self.line(places[-1]) or places[-1] - places[0] != len(places) - 1:
            return ""
        first = next((c for at in places for c in self.told[at] if c.isalnum()), "")
        return "number" if first.isnumeric() else "word"

    def rows(self, places: list[int]) -> list[list[int]]:
        """Places grouped by the line they are in."""
        return [list(some) for _, some in groupby(places, key=self.line)]

    def times(self, words: list[str]) -> int:
        """How often these words stand in a row."""
        size = len(words)
        return sum(self.told[at : at + size] == words for at in self.where.get(words[0], [])) if words else 0


def _pairs(a: list[str], b: list[str]) -> list[tuple[int, int]]:
    """Places of the same words, as many as possible in one order. Of several ways the one is taken in which numbers stand
    opposite numbers, so that 5,000 and 5,500 against 5,400 and 5,000 are two misread sums and not one that is missing."""
    start, enda, endb = 0, len(a), len(b)
    while start < min(enda, endb) and a[start] == b[start]:
        start += 1
    while min(enda, endb) > start and a[enda - 1] == b[endb - 1]:
        enda, endb = enda - 1, endb - 1
    out = [(n, n) for n in range(start)]
    behind = [(enda + n, endb + n) for n in range(len(a) - enda)]
    left, right = a[start:enda], b[start:endb]
    if len(left) * len(right) > _CELLS:
        blocks = SequenceMatcher(None, left, right, autojunk=False).get_matching_blocks()
        return out + [(start + m.a + k, start + m.b + k) for m in blocks for k in range(m.size)] + behind
    numbers = [any(map(str.isnumeric, word)) for word in right]
    row = [0] * (len(right) + 1)
    ways: list[bytearray] = []
    for word in left:
        number = any(map(str.isnumeric, word))
        now, way, best = [0], bytearray(len(right) + 1), 0
        for j, other in enumerate(right):
            worth = row[j] + (100 if word == other else 20 if number and numbers[j] else 1)
            over = row[j + 1]
            if worth >= over and worth >= best:
                best, way[j + 1] = worth, 0
            elif over >= best:
                best, way[j + 1] = over, 1
            else:
                way[j + 1] = 2
            now.append(best)
        row = now
        ways.append(way)
    i, j, found = len(left), len(right), []
    while i and j:
        step = ways[i - 1][j]
        if step == 0 and left[i - 1] == right[j - 1]:
            found.append((start + i - 1, start + j - 1))
        i, j = i - (step != 2), j - (step != 1)
    return out + found[::-1] + behind


def _steps(a: list[str], b: list[str]) -> list[tuple[bool, int, int, int, int]]:
    """Both lists cut into stretches: the same words in a row, or words that have nothing to do with each other."""
    out: list[tuple[bool, int, int, int, int]] = []
    x = y = 0
    for p, q in [*_pairs(a, b), (len(a), len(b))]:
        if p > x or q > y:
            out.append((False, x, p, y, q))
        if p < len(a) and q < len(b):
            if out and out[-1][0] and out[-1][2] == p and out[-1][4] == q:
                out[-1] = (True, out[-1][1], p + 1, out[-1][3], q + 1)
            else:
                out.append((True, p, p + 1, q, q + 1))
        x, y = p + 1, q + 1
    return out


def _agree(a: _Words, b: _Words) -> tuple[dict[int, int], dict[int, int]]:
    """The same words in both, from a to b and from b to a. Two readers may take columns, stamps and tables in another order."""
    there: dict[int, int] = {}
    back: dict[int, int] = {}

    def settle(left: list[int], right: list[int]) -> None:
        a.alone.difference_update(left)
        b.alone.difference_update(right)
        for n in range(max(len(left), len(right))):  # "di sini" and "disini" are not as many words
            p, q = left[min(n, len(left) - 1)], right[min(n, len(right) - 1)]
            there.setdefault(p, q)
            back.setdefault(q, p)

    for turn in range(6):
        left, right = sorted(a.alone), sorted(b.alone)
        found = False
        for same, a1, a2, b1, b2 in _steps([a.told[i] for i in left], [b.told[i] for i in right]):
            ours, theirs = left[a1:a2], right[b1:b2]
            if not ours or not theirs:
                continue
            if not same:
                one = together([a.told[i] for i in ours], True) == together([b.told[i] for i in theirs], True)
                x = min(a1, b1, 1)  # with the words before and behind, where the currency can be
                # 500- MYR is -500 MYR
                around = [(left[a1 - m : a2 + n], right[b1 - m : b2 + n]) for m in {0, x} for n in (0, 1)]
                one = one or any(None is not a.all(p) == b.all(q) for p, q in around if a.begins(p) == b.begins(q) != "")
                parts = [(ours, theirs)] if one else []
            elif turn == 0:
                parts = [(ours, theirs)]
            else:
                both = groupby(zip(ours, theirs, strict=True), key=lambda p: (a.line(p[0]), p[0] - p[1], b.line(p[1])))
                parts = [tuple(map(list, zip(*some, strict=True))) for _, some in both]
            for mine, his in parts:
                in_a_row = mine[-1] - mine[0] == len(mine) - 1 and his[-1] - his[0] == len(his) - 1
                if turn == 0 or (in_a_row and (len(mine) >= _MOVED or _whole(b, his) or _whole(a, mine))):
                    settle(mine, his)
                    found = True
        if not found:
            break
    return there, back


def _whole(side: _Words, places: list[int]) -> bool:
    """Whether these are all the words of one paragraph, such as a heading."""
    number = side.line(places[0])
    return side.line(places[-1]) == number and side.size[number] == len(places)


def _in_a_row(side: _Words, places: list[int]) -> list[tuple[int, int]]:
    """First and last place of each run within one paragraph."""
    out: list[tuple[int, int]] = []
    for at in places:
        if out and at == out[-1][1] + 1 and side.line(at) == side.line(out[-1][1]):
            out[-1] = (out[-1][0], at)
        else:
            out.append((at, at))
    return out


def _tells(word: str) -> bool:
    """Whether a word says something about its place. "RM" and "di" stand everywhere."""
    return len(word) >= 4 or any(c.isnumeric() for c in word)


class _Lines:
    """The paragraphs of the model, each with what the copier has in place of some of its words."""

    def __init__(self, model: _Words, copier: _Words) -> None:
        self.model, self.copier = model, copier
        self.there, self.back = _agree(model, copier)
        self.free = set(model.alone)  # words of the model for which nothing of the copier is known
        self.instead: dict[tuple[int, int], list[str]] = {}  # first and last place in the model -> the copier's words
        self.own: list[tuple[int, int]] = []  # what the copier alone has, or what has no safe place
        self.last, self.end = len(model.places), len(copier.places)
        self.doubt: set[int] = set()  # words of the model that both have, but perhaps not at the same place
        placed: set[int] = set()
        self.placed = placed
        self.loose = Counter(copier.told[q] for q in copier.alone)
        self.missing = Counter(model.told[p] for p in model.alone)
        runs: list[list[int]] = []
        for at in sorted(copier.alone):
            if runs and at == runs[-1][-1] + 1:
                runs[-1].append(at)
            else:
                runs.append([at])
        for run in runs:
            if not placed.issuperset(run):
                self._put(run)
        self.unsure = self._twins() | self._column() | self.doubt

    # Where a run belongs.

    def _around(self, before: int, after: int, slips: int = 2) -> tuple[list[str], list[str]]:
        """The words that both have in the same order, up to this place of the copier and from the other one on."""
        out: tuple[list[str], list[str]] = ([], [])
        for words, start, step in ((out[0], before, -1), (out[1], after, 1)):
            q: int | None = start
            while q is not None and q in self.back and len(words) < _CONTEXT:
                words.append(self.copier.told[q])
                q = self._next(q, step, slips)
        return out[0][::-1], out[1]

    def _next(self, q: int, step: int, slips: int) -> int | None:
        """The next word that both have, also behind one or two words that they read differently."""
        p = self.back[q]
        for skip in range(slips + 1):
            here, there = q + step * (skip + 1), p + step * (skip + 1)
            if self.back.get(here) == there:
                return here
            if here not in self.copier.alone or there not in self.model.alone:
                return None
        return None

    def _once(self, words: list[str]) -> bool:
        return self.model.times(words) == 1 and self.copier.times(words) == 1

    def _between(self, run: list[int]) -> tuple[int, int] | None:
        """The places of the model (last not included, so there can be none) that lie between the same two neighbours."""
        first, last = run[0], run[-1]
        before = self.back.get(first - 1) if first else -1
        after = self.back.get(last + 1) if last + 1 < self.end else self.last
        if before is None or after is None or before >= after or (first == 0 and last + 1 == self.end):
            return None
        if any(p not in self.free for p in range(before + 1, after)):
            return None
        front, behind = self._around(first - 1, last + 1)
        rows = self._around(first - 1, last + 1, 0)
        if first and last + 1 < self.end:
            one = all(self._in_line(run)) and self.model.line(before) == self.model.line(after)
            sure = one or len(front) + len(behind) >= _ENOUGH or any(map(self._once, rows))
        else:  # the page begins or ends here
            words = front or behind
            inside = any(self._in_line(run)) and len(words) > 1 and any(map(self._once, rows))
            sure = len(self.copier.rows(run)) == 1 and (len(words) >= _ENOUGH or inside)
        return (before + 1, after) if sure else None

    def _beside(self, run: list[int]) -> tuple[int, int] | None:
        """The same for words in one line of the copier, of which only the words before or behind them are the same."""
        line = self.copier.line(run[0])
        same = lambda q: 0 <= q < self.end and self.copier.line(q) == line and q in self.back  # noqa: E731
        front, behind = [], []
        q = run[0] - 1
        while same(q) and (not front or self.back[q] == self.back[q + 1] - 1):
            front.insert(0, self.copier.told[q])
            q -= 1
        q = run[-1] + 1
        while same(q) and (not behind or self.back[q] == self.back[q - 1] + 1):
            behind.append(self.copier.told[q])
            q += 1
        if bool(front) == bool(behind) or not self._once(front or behind):
            return None
        if front:
            low = high = self.back[run[0] - 1] + 1
            while high in self.free and self.model.line(high) == self.model.line(low - 1):
                high += 1
        else:
            low = high = self.back[run[-1] + 1]
            while low - 1 in self.free and self.model.line(low - 1) == self.model.line(high):
                low -= 1
        return (low, high) if len(run) <= high - low + _FEW else None

    def _agrees(self, q: int, p: int, step: int) -> bool | None:
        """Whether the nearest name in this row of the copier, from q on, is the nearest one from p on in the model's line too.
        None when there is none, or when it stands at several places and nothing says which of them this is."""
        row, line = self.copier.row, self.copier.line
        if not 0 <= q - step < self.end:
            return None
        here = row[line(q - step)]
        while 0 <= q < self.end and row[line(q)] == here and not _name(self.copier.told[q]):
            q += step
        if not 0 <= q < self.end or row[line(q)] != here or q not in self.back:
            return None
        number = self.model.line(min(max(p - step, 0), self.last - 1))
        while 0 <= p < self.last and self.model.line(p) == number and not _name(self.model.told[p]):
            p += step
        if not 0 <= p < self.last or self.model.line(p) != number:
            return None
        if self.back[q] != p:
            return False
        if self._once([self.copier.told[q]]):
            return True
        front, behind = self._around(q, q)
        return True if len(front) + len(behind) - 1 >= _ENOUGH else None

    def _sides(self, before: int, after: int, low: int, high: int) -> tuple[bool | None, bool | None]:
        return self._agrees(before, low - 1, -1), self._agrees(after, high, 1)

    def _vouched(self, run: list[int], low: int, high: int) -> bool:
        """Whether a name in the same row says that these words of the copier belong to this place of the model."""
        sides = self._sides(run[0] - 1, run[-1] + 1, low, high)
        rows = {self.copier.row[self.copier.line(q)] for q in run if _number(self.copier.told[q])}
        # A name holds the numbers of its own row. Those of two rows need one on each side.
        return False not in sides and ((sides == (True, True) and len(rows) <= 2) or (True in sides and len(rows) <= 1))

    def _elsewhere(self, run: list[int], low: int, high: int) -> bool:
        """Whether one side has these words at another place, so that the order of reading may not be the same here."""
        if self._certain(run[0] - 1, run[-1] + 1):
            return False
        mine = Counter(self.model.told[low:high])
        his = Counter(self.copier.told[q] for q in run)
        return any(_tells(w) and self.loose[w] > his[w] for w in mine) or any(
            _tells(w) and self.missing[w] > mine[w] for w in his
        )

    def _wider(self, run: list[int], low: int, high: int) -> tuple[list[int], int, int]:
        """The same words of both with those around them, where the copier left out a cell like this one: of
        "RM 1,500.00 RM 8,500.00" it has "RM 1,500.20", and its RM can be either of the two. Then its words
        stand for all of them."""
        if low == high:
            return run, low, high
        told, line = self.model.told, self.model.line(low)
        start, end, begin, stop = low, high, run[0], run[-1] + 1
        free = [p for p in self.model.alone if self.model.line(p) == line and not low <= p < high]
        for first, last in _in_a_row(self.model, sorted(free)):
            before = self.there.get(first - 1) if first else -1
            after = self.there.get(last + 1) if last + 1 < self.last else self.end
            if before is None or after != before + 1:
                continue
            gone = told[first : last + 1]
            if last < low:
                size = low - last - 1
                same = 0 < size < len(gone) and told[last + 1 : low] == gone[:size]
                if same and [self.there[p] for p in range(last + 1, low)] == list(range(run[0] - size, run[0])):
                    start, begin = min(start, first), min(begin, run[0] - size)
            else:
                size = first - high
                same = 0 < size < len(gone) and told[high:first] == gone[-size:]
                if same and [self.there[p] for p in range(high, first)] == list(range(run[-1] + 1, run[-1] + 1 + size)):
                    end, stop = max(end, last + 1), max(stop, run[-1] + 1 + size)
        return list(range(begin, stop)), start, end

    def _certain(self, before: int, after: int) -> bool:
        """Whether many words on both sides of a place are the same in the same order."""
        front, behind = self._around(before, after)
        return bool(front and behind) and len(front) + len(behind) >= _CERTAIN

    def _put(self, run: list[int]) -> None:
        where = self._between(run)
        if where and not self._elsewhere(run, *where):
            self._set(run, *where)
            return
        for piece in self.copier.rows(run):
            where = self._beside(piece)
            if where and not self._elsewhere(piece, *where):
                self._set(piece, *where)
            else:
                self.own.append((piece[0], piece[-1]))

    # What stands there then.

    def _in_line(self, piece: list[int]) -> tuple[bool, bool]:
        """Whether the line of the copier has other words before and behind these."""
        line, first, last = self.copier.line(piece[0]), piece[0] - 1, piece[-1] + 1
        return first >= 0 and self.copier.line(first) == line, last < self.end and self.copier.line(last) == line

    def _similar(self, places: list[int], piece: list[int]) -> bool:
        if len(places) == len(piece) and self._numbers(places, piece[0], piece[-1]):
            return True
        mine, his = "".join(self.model.told[p] for p in places), "".join(self.copier.told[q] for q in piece)
        return SequenceMatcher(None, mine, his, autojunk=False).ratio() >= _ALIKE

    def _numbers(self, places: list[int], first: int, last: int) -> bool:
        mine, his = "".join(self.model.told[p] for p in places), "".join(self.copier.told[first : last + 1])
        return any(map(str.isnumeric, mine)) and any(map(str.isnumeric, his))

    def _set(self, run: list[int], low: int, high: int) -> None:
        """Set the copier's words beside those of the model between low and high."""
        wide, first, last = self._wider(run, low, high)
        if (first, last) != (low, high) and self._empty(first, last):
            self._instead(list(range(first, last)), wide)
            return
        pieces = self.copier.rows(run)
        if low == high:
            for piece in pieces:
                self._more(piece, low)
            return
        parts = self.model.rows(list(range(low, high)))
        if len(parts) > 1 and len(pieces) == 1 and len(run) == high - low:
            pieces = [[run[p - low] for p in part] for part in parts]  # one line of the copier, two paragraphs, word by word
        if len(parts) == 1:
            loose = [p for p in pieces if any(self._in_line(p))]
            fits = len(run) == high - low or (abs(len(run) - (high - low)) == 1 and self._similar(parts[0], run))
            if (len(pieces) == 1 and loose) or (fits and (len(loose) == len(pieces) or self._similar(parts[0], run))):
                self._instead(parts[0], run)
                return
            pairs = [(parts[0], loose[0])] if len(loose) == 1 else []
        elif len(parts) == len(pieces):
            pairs = [(a, b) for a, b in zip(parts, pieces, strict=True) if any(self._in_line(b)) or self._similar(a, b)]
        else:
            pairs = [(parts[0], pieces[0])] if self._in_line(pieces[0])[0] else []
            pairs += [(parts[-1], pieces[-1])] if self._in_line(pieces[-1])[1] and len(pieces) > 1 else []
        for part, piece in pairs:
            self._instead(part, piece)
        placed = {q for _, piece in pairs for q in piece}
        self.own += [(p[0], p[-1]) for p in pieces if p[0] not in placed]

    def _empty(self, low: int, high: int) -> bool:
        return not any(a < high and b >= low for a, b in self.instead)

    def _apart(self, run: list[int]) -> None:
        self.own += [(p[0], p[-1]) for p in self.copier.rows(run)]

    def _instead(self, places: list[int], run: list[int]) -> None:
        """These words of the copier stand in place of those of the model. A number does not take the place of anything because
        the order fits: a row that the copier left out would move all others."""
        if any(_number(self.copier.told[q]) for q in run) and not self._vouched(run, places[0], places[-1] + 1):
            self._apart(run)
            return
        said = [w for p in self.copier.rows(run) for w in self.copier.said(p[0], p[-1])]
        self.free.difference_update(places)
        self.placed.update(run)
        self.instead[(places[0], places[-1])] = said
        if any(len(text) > MOST_CHARS for _, text in share(len(places), said)):  # shortened there
            self._apart(run)

    def _shifted(self, piece: list[int], at: int) -> bool:
        """A number more, where the model has one more close by and only numbers lie between: "3,000 8,000" against "8,000 8,003".
        Which of them is which nobody can say. So the whole stretch is in dispute, and the copier's words stand for all of it, or
        in a line of their own when no name holds the stretch."""
        told, line = self.model.told, self.model.line(at if at < self.last else at - 1)
        inside = lambda p: 0 <= p < self.last and self.model.line(p) == line and not _name(told[p])  # noqa: E731
        low = high = at
        while inside(low - 1):
            low -= 1
        while inside(high):
            high += 1
        free = [p for p in range(low, high) if p in self.free and _number(told[p])]
        if not free:
            return False
        low, high = min(*free, at), max(max(free) + 1, at)
        first = self.there.get(low - 1, -1) + 1 if low else 0
        last = self.there.get(high) if high < self.last else self.end
        run = list(range(first, last)) if last is not None and first <= piece[0] and piece[-1] < last else piece
        if len(run) > len(piece) and self._empty(low, high) and self._vouched(run, low, high):
            self._instead(list(range(low, high)), run)
        else:
            self._apart(run)
            self.placed.update(run)
            self.doubt.update(p for p in range(low, high) if _number(told[p]))
        return True

    def _more(self, piece: list[int], at: int) -> None:
        """The model has nothing here. The next word stands for the place, or the last one at the end of its paragraph."""
        if any(_number(self.copier.told[q]) for q in piece) and (self._shifted(piece, at) or not self._vouched(piece, at, at)):
            if piece[0] not in self.placed:
                self._apart(piece)
            return
        before, behind = self._in_line(piece)
        here = self.model
        end = at >= self.last or (at > 0 and here.line(at - 1) != here.line(at))
        if behind and not (before and end):
            near = at
        elif before:
            near = at if at < self.last and not end else at - 1
        else:
            self.own.append((piece[0], piece[-1]))
            return
        row, line = self.copier.row, self.copier.line
        if _number(here.told[near]) and near in self.there and row[line(self.there[near])] != row[line(piece[0])]:
            # The copier has a number here too, but the one that is the same stands in another row: it can be of the next name.
            self._apart(piece)
            self.doubt.add(near)
            return
        said = self.copier.said(piece[0], piece[-1])
        known = self.instead.get((near, near))
        if known is None:
            number, word = self.copier.places[self.there[near]]
            known = [self.copier.shown[number][word]]
        both = [*known, *said] if near < at else [*known[:-1], *said, known[-1]]
        self.instead[(near, near)] = both
        if len(join(both)) > MOST_CHARS:
            self.own.append((piece[0], piece[-1]))

    # What is said about the words of the model.

    def _nothing(self, low: int, high: int) -> bool:
        """Whether the copier surely has nothing in place of these words. A line of its own could be what it has."""
        if not self.own:
            return True
        before = self.there.get(low - 1) if low else -1
        after = self.there.get(high + 1) if high + 1 < self.last else self.end
        words = self.model.told[low : high + 1]
        if before is None or after != before + 1:
            return False
        amounts = any(map(_number, words)) and any(_number(self.copier.told[q]) for a, b in self.own for q in range(a, b + 1))
        if amounts:
            sides = self._sides(before, after, low, high + 1)
            if True not in sides or False in sides:
                return False
        if any(_tells(w) and self.loose[w] for w in words):
            return False
        if self._certain(before, after):
            return True
        places = list(range(low, high + 1))
        return not any(self._similar(places, list(range(a, b + 1))) or self._numbers(places, a, b) for a, b in self.own)

    def _twins(self) -> set[int]:
        """The same number twice on the page, of which the copier has one: nobody can say which of them it did not read."""
        out: set[int] = set()
        if not self.own:
            return out
        open_ = [p for a, b in _in_a_row(self.model, sorted(self.free)) if not self._nothing(a, b) for p in range(a, b + 1)]
        for word in {self.model.told[p] for p in open_}:
            if not any(map(str.isnumeric, word)):
                continue
            for p in self.model.where[word]:
                if p in self.there and True not in self._sides(self.there[p] - 1, self.there[p] + 1, p, p + 1):
                    out.add(p)
        return out

    def _column(self) -> set[int]:
        """Numbers that both have, in a column of the copier of which another number has no safe place. Nothing says that they are
        in the same rows: one that was misread can be what stands in the next row."""
        out: set[int] = set()
        for a, b in self.own:
            if not any(_number(self.copier.told[q]) for q in range(a, b + 1)):
                continue
            for start, step in ((a - 1, -1), (b + 1, 1)):
                q = start
                while 0 <= q < self.end and not _name(self.copier.told[q]):
                    p = self.back.get(q)
                    if p is not None and _number(self.copier.told[q]) and True not in self._sides(q - 1, q + 1, p, p + 1):
                        out.add(p)
                    q += step
        return out

    def words(self, number: int) -> list[dict] | None:
        """The words of a paragraph of the model with their marks, or None when both read it alike."""
        mine = [at for at, (n, _) in enumerate(self.model.places) if n == number]
        words: list[dict] = [{"t": word, "s": None, "e": None} for word in self.model.shown[number]]
        if not mine:
            return None
        runs = [(a, b, said) for (a, b), said in self.instead.items() if mine[0] <= a <= mine[-1]]
        for low, high in _in_a_row(self.model, [p for p in mine if p in self.free]):
            if self._nothing(low, high):
                runs.append((low, high, []))
            else:
                for p in range(low, high + 1):
                    words[self.model.places[p][1]]["d"] = True
        for p in self.unsure.intersection(mine):
            words[self.model.places[p][1]]["d"] = True
        for low, high, said in runs:
            first, last = self.model.places[low][1], self.model.places[high][1]
            at = first
            for size, text in share(last - first + 1, said):
                for n in range(at, at + size):
                    words[n]["d"] = True
                    words[n].update({"alt": tidy(text), "alt_from": "text_layer"} if n == at else {"alt_span": True})
                at += size
        return words if any(w.get("d") for w in words) else None


def _boxes(layer: list[dict]) -> dict[int, tuple[float, float, float, float]]:
    """Where the lines of the copier stand on the page: left, top, right and bottom, for those of which it is known."""
    out = {}
    for n, segment in enumerate(layer):
        numbers = segment["locator"].partition("@")[2].split(",")
        if len(numbers) == 4:
            x1, y1, x2, y2 = map(float, numbers)
            if x1 < x2 and y1 < y2:
                out[n] = x1, y1, x2, y2
    return out


def _by_place(boxes: dict[int, tuple[float, float, float, float]], count: int) -> tuple[list[int], list[list[int]]] | None:
    """The lines of the copier row by row, as they stand on the page, and the rows with several. Each line goes with the nearest
    one to its left, so that a page that is a little askew does not matter. A line without a place stays behind the one before it
    in the file. None when nothing stands side by side."""
    if len(boxes) > _MOST_BOXES:
        return None
    rows: list[list[int]] = []
    for n in sorted(boxes, key=lambda n: (boxes[n][0], boxes[n][1], n)):
        x1, y1, _, y2 = boxes[n]
        best, most = None, (0.0, 0.0)
        for row in rows:
            _, top, right, bottom = boxes[row[-1]]
            over = min(bottom, y2) - max(top, y1)
            if right <= x1 + 1 and over > 0.5 * max(bottom - top, y2 - y1) and (over, right) > most:
                best, most = row, (over, right)
        if best is None:
            rows.append([n])
        else:
            best.append(n)
    if all(len(row) == 1 for row in rows):
        return None
    rows.sort(key=lambda row: (sum(boxes[n][1] for n in row) / len(row), boxes[row[0]][0]))
    follow: dict[int, list[int]] = {}
    last = -1
    for n in range(count):
        if n in boxes:
            last = n
        else:
            follow.setdefault(last, []).append(n)
    order = follow.get(-1, [])
    for row in rows:
        order = [*order, *row, *(m for n in row for m in follow.get(n, []))]
    return order, [row for row in rows if len(row) > 1]


def _right_rows(
    rows: list[list[int]], boxes: dict[int, tuple[float, float, float, float]], lines: list[list[str]], model: list[list[str]]
) -> list[list[int]]:
    """These rows of the page without the cells whose place proves nothing. On a page that is far askew a cell stands beside the
    name of the next row. The other cells of its column show it: their numbers are not those that the model has beside it, or
    they are those of the row above or below as well."""
    beside: dict[str, list[set[str]]] = {}  # the numbers around each name, at every place where the model has it
    everything = {word for words in model for word in words if _number(word)}
    for words in model:
        names = [-1, *(n for n, word in enumerate(words) if _name(word)), len(words)]
        for before, at, behind in zip(names, names[1:], names[2:], strict=False):
            beside.setdefault(words[at], []).append(set(filter(_number, words[before + 1 : behind])))
    named = sorted((n for n in boxes if any(map(_name, lines[n]))), key=lambda n: boxes[n][1])
    height = {n: at for at, n in enumerate(named)}
    fits: dict[int, tuple[bool, bool, bool, bool]] = {}  # with its own row, against it, and with the next names above and below
    for row in rows:
        for at, n in enumerate(row):
            numbers = {word for word in lines[n] if _number(word)}
            left, right = [m for m in row[:at] if m in height], [m for m in row[at + 1 :] if m in height]
            if not numbers or n in height or not (left or right):
                continue
            by = left[-1] if left else right[0]
            step = -1 if left else 0

            def fit(m: int, step: int = step, numbers: set[str] = numbers) -> bool:
                name = [word for word in lines[m] if _name(word)][step]
                return any(numbers <= known for known in beside.get(name, []))

            own = height[by]
            above = next((m for m in reversed(named[max(0, own - 8) : own]) if boxes[m][3] <= boxes[by][1] + 1), None)
            below = next((m for m in named[own + 1 : own + 9] if boxes[m][1] + 1 >= boxes[by][3]), None)
            here = fit(by)
            fits[n] = (
                here, not here and bool(numbers & everything), above is not None and fit(above), below is not None and fit(below)
            )  # fmt: skip

    def proved(n: int) -> bool:
        if n not in fits:
            return n in height
        x1, _, x2, _ = boxes[n]
        column = [
            fit
            for m, fit in fits.items()
            if min(x2, boxes[m][2]) - max(x1, boxes[m][0]) > 0.5 * min(x2 - x1, boxes[m][2] - boxes[m][0])
        ]
        here, against, above, below = (sum(some) for some in zip(*column, strict=True))
        return here >= max(1, 4 * against) and here > max(above, below)

    return [some for row in rows if len(some := [n for n in row if proved(n)]) > 1]


def _all_digits(word: str) -> str:
    """As it stood on paper: 3,250.00 was compared as 3250, 3,250.70 as 3250.7, and 0,250 is no group of thousands."""
    word = word.replace(",", "")
    if not word[-1:].isdecimal():
        return word
    return word + ("0" if word[-2:-1] == "." else "" if "." in word else ".00")


def _slip(a: list[str], b: list[str]) -> bool:
    """Whether two cells are the same but for one character in a word."""
    if len(a) != len(b):
        return False
    pairs = [(_all_digits(x), _all_digits(y)) for x, y in zip(a, b, strict=True)]
    return all(len(x) == len(y) and sum(c != d for c, d in zip(x, y, strict=True)) <= 1 for x, y in pairs)


def _by_fit(rows: list[list[str]], lines: list[list[str]], page: list[list[int]]) -> tuple[list[int], list[list[int]]] | None:
    """The lines of a copier that wrote each cell of a table for itself, column by column or row by row, put into the rows of the
    model, and which of them are one row. Only where the table leaves no doubt: every row has its cell in every column, the first
    column is the same word for word, and in the others each cell is the same as in its row, or one character of a word away.
    page: the rows as they stand on the page, which can confirm it."""
    order: list[int] = []
    table: list[list[int]] = []
    at = work = 0
    while at < len(lines):
        found, most = None, 1
        for first in range(len(rows)):
            count = 0
            while (
                first + count < len(rows)
                and at + count < len(lines)
                and lines[at + count]
                and rows[first + count][: len(lines[at + count])] == lines[at + count]
            ):
                count += 1
            work += count + 1
            if work > _TRIES:
                return None
            columns = _columns(rows[first : first + count], lines[at:]) if count else 0
            if columns and any(map(_name, lines[at])):
                cells = [[at + c * count + r for c in range(columns)] for r in range(count)]
                if _whole_table(rows, lines, first, cells) or all(sorted(row) in page for row in cells):
                    found = cells
                    break
            most = max(most, count)
        # A part of these names would fit as well, but then nobody can say which cells are missing.
        order += [n for row in found for n in row] if found else range(at, at + most)
        table += found or []
        at += sum(map(len, found)) if found else most
    return (order, table) if table else None


def _whole_table(rows: list[list[str]], lines: list[list[str]], first: int, cells: list[list[int]]) -> bool:
    """Whether nothing of a table is left over, of which these rows could be a part by chance, and enough amounts are the same."""
    nameless = lambda words: any(map(_number, words)) and not any(map(_name, words))  # noqa: E731
    behind, count = cells[-1][-1] + 1, len(cells)
    if (behind < len(lines) and nameless(lines[behind])) or (first + count < len(rows) and nameless(rows[first + count])):
        return False
    same = total = 0
    for row, places in zip(rows[first : first + count], cells, strict=True):
        read = [word for n in places for word in lines[n]]
        total += sum(map(_number, row))
        same += sum(_number(a) and a == b for a, b in zip(row, read, strict=True))
    return count == 1 or 3 * same >= total


def _columns(rows: list[list[str]], lines: list[list[str]]) -> int:
    """How many columns of these rows the lines have one after the other, or 0 when they are not the whole table."""
    used = [0] * len(rows)
    column = 0
    while any(n < len(row) for n, row in zip(used, rows, strict=True)):
        cells = lines[column * len(rows) : (column + 1) * len(rows)]
        if len(cells) < len(rows) or not all(cells):
            return 0
        for r, cell in enumerate(cells):
            if not _slip(rows[r][used[r] : used[r] + len(cell)], cell):
                return 0
            used[r] += len(cell)
        column += 1
    return column if column > 1 else 0


def _in_order(seen: list[dict], layer: list[dict], told) -> tuple[list[dict], list[int]]:
    """The lines of the copier in the order of reading in which most of its words are those of the model, and the row of each."""
    model, copier = _Words([s["text"] for s in seen], told), _Words([s["text"] for s in layer], told)
    lines: list[list[str]] = [[] for _ in layer]
    rows: list[list[str]] = [[] for _ in seen]
    for side, out in ((copier, lines), (model, rows)):
        for (n, _), word in zip(side.places, side.told, strict=True):
            out[n].append(word)

    def alike(order: list[int]) -> int:
        words = [w for n in order for w in lines[n]]
        return len(_pairs(model.told, words))

    boxes = _boxes(layer)
    best: list[int] = list(range(len(layer)))
    by_place = _by_place(boxes, len(layer))
    by_fit = _by_fit(rows, lines, [sorted(row) for row in by_place[1]] if by_place else [])
    proved = _right_rows(by_place[1], boxes, lines, rows) if by_place else []
    table: list[list[int]] = []
    others = [found for found in (by_place and (by_place[0], proved), by_fit) if found]
    most = alike(best) if others else 0
    for order, some in others:
        count = most if order == best else alike(order)
        if count >= most:  # as good as the order in the file, and there is a reason for it
            best, most, table = order, count, some
    if len(rows) > 1:
        # The model may have read the parts of the page in another order. A number says nothing about its part, nor does a line
        # without a name: such a line stays behind the one before it.
        pairs = lambda words: Counter([*words, *pairwise(words)])  # noqa: E731
        parts, moved, last = [pairs(words) for words in rows], [], 0
        for line in lines:
            if any(map(_name, line)):
                same = [sum((pairs(line) & part).values()) for part in parts]
                last = last if same[last] == max(same) else same.index(max(same))
            moved.append(last)
        order = sorted(range(len(layer)), key=lambda n: moved[n])
        if order != best and alike(order) > _BETTER * alike(best):
            best, table = order, []
    row = list(range(len(layer)))
    where = {n: at for at, n in enumerate(best)}
    for some in [*table, *proved]:
        places = [where[n] for n in some]
        if places == list(range(places[0], places[0] + len(places))) and all(row[at] == at for at in places):
            for at in places:
                row[at] = places[0]
    return [layer[n] for n in best], row


def compare(seen: list[dict], layer: list[dict], told) -> list[dict]:
    """The model's reading, one line for each paragraph. Where the copier read something else, its words are kept beside those of
    the model. What the copier alone has, or what has no safe place, is a line of its own and says so. Where both agree nothing
    is said."""
    layer, rows = _in_order(seen, layer, told)
    model = _Words([s["text"] for s in seen], told)
    copier = _Words([s["text"] for s in layer], told)
    copier.row = rows
    lines = _Lines(model, copier)
    follows: list[list[dict]] = [[] for _ in range(len(seen) + 1)]  # behind which paragraph of the model; 0: before all
    for first, last in sorted(set(lines.own)):
        above = max((q for q in lines.back if q < first), default=None)
        behind = model.line(lines.back[above]) + 1 if above is not None else 0
        segment = layer[copier.line(first)]
        words = copier.said(first, last)
        marked = [{"t": word, "s": None, "e": None, "d": True} for word in words]
        flags = [*segment["flags"], "disagreement", ONLY_LAYER]
        follows[behind].append({**segment, "text": join(words), "flags": flags, "words": marked})
    whole = list(follows[0])
    for number, segment in enumerate(seen):
        words = lines.words(number)
        if words:
            segment = {**segment, "flags": [*segment["flags"], "disagreement"], "words": words}
        whole += [segment, *follows[number + 1]]
    return whole
