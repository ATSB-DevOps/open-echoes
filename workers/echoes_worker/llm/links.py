"""The links that a statement draft lacks: to words of nobody known that stand in a block all the same.

The API marks a block that names such a segment. A model that uses the words and does not say so would get past that mark. So the
words are compared here. A link too many costs the officer one question. A link too few can put words into the witness's mouth."""

from __future__ import annotations

from collections import Counter

from ..speech.words import units

_NEAR_MS = 30_000
_SHORT = 3  # words: "Tidak", "Ya tuan". So short an answer proves nothing by itself, so its place counts.
_OFTEN = 3  # segments: a word that so many have is no sign of any of them
_SAME = 0.8  # of the words, both ways: this segment is the question of the block
_RUN = 4  # words in a row that no named person said are no chance


def _run(some: list[str], other: list[str]) -> int:
    """How many words in a row the two have in common."""
    best, before = 0, [0] * (len(other) + 1)
    for a in some:
        now = [0] * (len(other) + 1)
        for n, b in enumerate(other, 1):
            if a == b:
                now[n] = before[n - 1] + 1
        best, before = max(best, *now), now
    return best


def _asks(segment: dict) -> bool:
    return segment["text"].rstrip(" \"'”’").endswith(("?", "\N{FULLWIDTH QUESTION MARK}"))


def _share(words: list[str], known: Counter) -> float:
    """How much of these words is explained by those known ones."""
    return sum((Counter(words) & known).values()) / len(words) if words else 1.0


class Links:
    """segments: all that the model was given, in order. unnamed: ids of those of which nobody knows the speaker."""

    def __init__(self, segments: list[dict], unnamed: set[str]) -> None:
        self.segments = segments
        self.at = {s["id"]: n for n, s in enumerate(segments)}
        self.open = [n for n, s in enumerate(segments) if s["id"] in unnamed]
        self.words = [units(s["text"]) if self.open else [] for s in segments]
        self.marked = any(map(_asks, segments))
        nobody = set(self.open)
        self.often = Counter(w for n, some in enumerate(self.words) if n not in nobody for w in set(some))

    def missing(self, block: dict) -> list[str]:
        """Ids of the segments without a speaker that this block does not name although its words can be from there."""
        cited = sorted(self.at[i] for i in set(block["segment_ids"]) if i in self.at)
        left = [n for n in self.open if n not in cited]
        if not cited or not left:
            return []
        block_ = _Block(self, block, cited)
        if not block_.questions and (asked := self._asked_at(block_.asked, cited[-1])) is not None:
            block_ = _Block(self, block, sorted({*cited, asked}))
        return [self.segments[n]["id"] for n in left if block_.uses(n)]

    def _asked_at(self, asked: list[str], after: int) -> int | None:
        """Where the question of a block was asked, when the block names only what was said before it. Then it names no answer
        to its question, however well the words of an earlier answer fit."""
        if not asked:
            return None
        wanted, nobody = Counter(asked), set(self.open)
        same = lambda n: min(_share(asked, Counter(self.words[n])), _share(self.words[n], wanted)) >= _SAME  # noqa: E731
        first = next((n for n in range(len(self.segments)) if n not in nobody and self.words[n] and same(n)), -1)
        return first if first > after else None


class _Block:
    """A block of the draft, and which of its words the named people said whom it cites."""

    def __init__(self, whole: Links, block: dict, cited: list[int]) -> None:
        self.whole, self.cited = whole, cited
        self.said, self.asked = units(block.get("answer") or block.get("text") or ""), units(block.get("question") or "")
        self.named = [n for n in cited if n not in whole.open]
        # A question explains the words of the question, not of the answer: "Awak terima atau tidak?" does not say "Tidak."
        self.questions = [n for n in self.named if self._question(n)]
        self.answers = [n for n in self.named if n not in self.questions]
        known = Counter(w for n in self.answers for w in whole.words[n])
        self.new = Counter(self.said) - known  # what the block says and no cited person said
        self.new_asked = Counter(self.asked) - Counter(w for n in self.named for w in whole.words[n])
        # Words of nobody known that the block does name explain it too: it is marked for them already.
        named = Counter(w for n in cited if n not in self.questions for w in whole.words[n])
        self.unexplained = _share(self.said, named) < 0.5

    def _question(self, n: int) -> bool:
        words = Counter(self.whole.words[n])
        share = _share(self.asked, words) if self.asked else 0
        said = _share(self.said, words)
        # "Adakah dia bayar", "Dia bayar": an answer in the words of its question, so the question has all of its words too.
        both = share == said and self.asked != self.said and _share(self.whole.words[n], Counter(self.asked)) >= _SAME
        return _asks(self.whole.segments[n]) or (share >= 0.5 and (share > said or both))

    def _beside(self, n: int) -> tuple[bool, bool]:
        """Whether a cited segment stands before and behind this one, with nobody known in between."""
        nobody = set(self.whole.open)
        low, high = [c for c in self.cited if c < n], [c for c in self.cited if c > n]
        before = bool(low) and all(m in nobody for m in range(low[-1] + 1, n))
        return before, bool(high) and all(m in nobody for m in range(n + 1, high[0]))

    def _unanswered(self, n: int) -> bool:
        """Whether the last named segment before this one is the question, and the block names no answer to it. What the witness
        said earlier, to another question, explains nothing here, even if it is the same word."""
        last = max((m for m in self.named if m < n), default=-1)
        if last not in self.questions or any(a > n for a in self.answers):
            return False
        # Of several in a row the first may be the answer, and each with a word of it. The others only when none has one.
        has = lambda m: bool(set(self.whole.words[m]) & set(self.said))  # noqa: E731
        return n == last + 1 or has(n) or not any(map(has, range(last + 1, n)))

    def uses(self, n: int) -> bool:
        whole, mine = self.whole, self.whole.words[n]
        if not mine:
            return False
        run = max(_run(mine, self.said), _run(mine, self.asked))
        if run >= _RUN and run > max((_run(mine, whole.words[m]) for m in self.named), default=0):
            return True
        before, behind = self._beside(n)
        if before and self._unanswered(n):
            return True
        shared = set(mine) & set(self.new)
        if not (before or behind):  # somebody else spoke in between, so "saya" alone tells nothing
            near = (
                self.cited[0] < n < self.cited[-1]
                or _apart(whole.segments[n], [whole.segments[c] for c in self.cited]) <= _NEAR_MS
            )
            rare = {w for w in shared if whole.often[w] < _OFTEN}
            return near and (len(rare) > 1 if len(mine) > _SHORT else bool(shared) and set(mine) <= set(self.said))
        if len(mine) <= _SHORT:
            if shared:
                return True
            # Without question marks nobody can tell whether the words before it were a question.
            if before and not whole.marked and set(mine) <= set(self.said) and not any(a > n for a in self.answers):
                return True
        elif len(shared) > 1 or mine[0] in shared or any(w[0].isdigit() for w in shared):
            return True
        if len(mine) >= _SHORT and _share(mine, self.new_asked) >= 0.6:
            return True
        # Said in other words, or in another language: then only the place can tell. An answer comes after its question.
        return self.unexplained and (not self.questions or self.questions[0] < n)


def _apart(one: dict, others: list[dict]) -> float:
    """Time between a segment and the nearest of the others, in ms."""
    if one.get("start_ms") is None:
        return float("inf")
    start, end = one["start_ms"], one.get("end_ms") or one["start_ms"]
    gaps = [
        max(start - (o.get("end_ms") or o["start_ms"]), o["start_ms"] - end, 0) for o in others if o.get("start_ms") is not None
    ]
    return min(gaps, default=float("inf"))
