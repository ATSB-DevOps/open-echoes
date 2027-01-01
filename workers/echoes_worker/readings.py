"""Two readings of the same words, side by side: where they differ, and what the other one says there (contract section 25)."""

from __future__ import annotations

import re
import unicodedata
from collections.abc import Callable
from dataclasses import dataclass
from itertools import pairwise

from .matching import SequenceMatcher
from .speech.words import join, signed, together, tokens, units, unspaced

MOST_CHARS = 200
_HYPHEN = re.compile("(?<=[^\\W\\d_])[-\N{HYPHEN}\N{NON-BREAKING HYPHEN}](?=[^\\W\\d_])")


@dataclass(frozen=True)
class Difference:
    """Words first..last (last not included) of the main reading, in place of which the other one says `alts`."""

    @property
    def alt(self) -> str:
        return join([text for _, text in self.alts])

    def marks(self) -> list[dict]:
        """The fields of the words first..last: alt on the first word of a run, alt_span on the others."""
        return [{"alt": text} if n == 0 else {"alt_span": True} for size, text in self.alts for n in range(size)]

    kind: str  # "replace", "delete" (the other has nothing here) or "insert" (the other has more)
    first: int
    last: int
    alts: tuple[tuple[int, str], ...]  # words covered and what stands there instead; more than one only when it is very long
    only_here: int  # how many words of the main reading really differ. An insertion borrows its neighbour, which does not.
    other_first: int  # the words of the other reading that really differ
    other_last: int
    said: tuple[str, ...]  # what stands in the other reading, as it is
    cut: bool = False  # alt had to be shortened


def tidy(text: str) -> str:
    """Fit for the field alt: one line, no control characters, at most 200 characters."""
    text = " ".join("".join(" " if unicodedata.category(c) in ("Cc", "Zl", "Zp") else c for c in text).split())
    if len(text) <= MOST_CHARS:
        return text
    cut = text[: MOST_CHARS - 2]
    return (cut.rsplit(" ", 1)[0] if " " in cut[MOST_CHARS // 2 :] else cut) + " …"


def share(words: int, said: list[str]) -> list[tuple[int, str]]:
    """What stands in place of so many words, as (words covered, alt). It is one run, unless alt would be cut off for its length:
    then it is shared out over the words in order, so that nothing of it is missing."""
    pieces = [(words, " ".join(join(said).split()))]
    count, most = 1, min(words, len(said))
    while count < most and any(len(text) > MOST_CHARS for _, text in pieces):
        # The fewest that will do. For a very long text that is not looked for one by one.
        count = min(most, max(count + 1 + count // 20, len(pieces[0][1]) // MOST_CHARS if count == 1 else 0))
        steps = [(words * n // count, len(said) * n // count) for n in range(count + 1)]
        pieces = [(w2 - w1, " ".join(join(said[s1:s2]).split())) for (w1, s1), (w2, s2) in pairwise(steps)]
    return pieces


def changed(main: str, other: str, source: str, *, disputed: bool) -> tuple[list[dict], list[str]]:
    """The words of a text, with those of another version of it in place. Everything counts, commas too.

    Returned apart, in full: what the other version says where it is too long to stand beside a word."""
    words = tokens(main)
    out: list[dict] = [{"t": word, "s": None, "e": None} for word in words]
    old = tokens(other)
    if not words:
        return [], [join(old)] if old else []
    apart = []
    for run in differences(words, old, lambda word: [word]):
        fields = run.marks()
        if run.cut:
            apart.append(join(old[run.other_first : run.other_last]))
        for word, more in zip(out[run.first : run.last], fields, strict=True):
            word.update(({"d": True} if disputed else {}) | more | ({"alt_from": source} if "alt" in more else {}))
    return out, apart


def pieces(text: str) -> list[str]:
    """A long text as several that each fit into alt."""
    out: list[str] = []
    for word in tokens(text):
        if out and len(out[-1]) + len(word) + 1 <= MOST_CHARS:
            out[-1] = join([out[-1], word])
        else:
            out += [word[n : n + MOST_CHARS] for n in range(0, len(word), MOST_CHARS)]
    return out


def _flat(words: list[str], same: Callable[[str], list[str]]) -> tuple[list[str], list[int], list[int]]:
    """The units of all words, the word each belongs to, and where the units of each word start."""
    flat: list[str] = []
    owner: list[int] = []
    starts = [0]
    for index, word in enumerate(words):
        own = same(word)
        flat += own
        owner += [index] * len(own)
        starts.append(len(flat))
    return flat, owner, starts


def _opened(words: list[str]) -> list[str]:
    """The units of signed words with a space for each hyphen between letters: kedua-dua is kedua dua."""
    return [unit for word in words for unit in units(_HYPHEN.sub(" ", word))]


def differences(
    main: list[str],
    other: list[str],
    same: Callable[[str], list[str]] = units,
    before: Callable[[int, int, int], int] | None = None,
) -> list[Difference]:
    """Runs of words that the two readings do not share, in order. `same` gives the pieces of a word that are compared: as it
    is, case and punctuation do not count.

    Where the other reading has more, there is no word to mark. The next one stands for the place, or the last one at the end.
    `before` can give the first of these words to the word in front instead: it gets the place of the next word, and
    the first and last (not included) of the other reading, and says how many."""
    words = same is units
    ours, theirs = (signed(main, amounts=True), signed(other, amounts=True)) if words else (main, other)
    left, owner, starts = _flat(ours, same)
    right, heard, heard_starts = _flat(theirs, same)
    if not left:
        return []
    edges, heard_edges = set(starts), set(heard_starts)

    def whole(a: int, b: int) -> bool:
        """Whether no word is cut here. In Chinese a cut in a word of the other reading does no harm."""
        inside = b not in heard_edges and not (unspaced(right[b - 1][-1]) or unspaced(right[b][0]))
        return a in edges and not inside

    cuts = [(0, 0)]
    for block in SequenceMatcher(None, left, right, autojunk=False).get_matching_blocks():
        cuts += [p for k in range(block.size + 1) if (p := (block.a + k, block.b + k)) != cuts[-1] and whole(*p)]
    if cuts[-1] != (len(left), len(right)):
        cuts.append((len(left), len(right)))
    pieces = [_Run(a1, a2, b1, b2) for (a1, b1), (a2, b2) in pairwise(cuts)]
    runs: list[_Run] = []
    waiting: _Run | None = None  # more words of the other reading, that the next word stands for
    for at, piece in enumerate(pieces):
        piece.narrow(left, right)
        if waiting:
            piece, waiting = waiting.with_next(piece), None
        elif piece.a1 == piece.a2:
            cut = piece.b2 if piece.a1 == len(left) else piece.b1
            if before and 0 < piece.a1 < len(left):
                word, last = heard[piece.b1], heard[piece.b2 - 1] + 1
                count = before(owner[piece.a1], word, last)
                cut = piece.b2 if word + count >= last else max(piece.b1, heard_starts[word + count])
            waiting = _Run(piece.a1, piece.a1, cut, piece.b2, piece.a1, piece.a1, cut, piece.b2) if cut < piece.b2 else None
            if cut == piece.b1:
                continue
            piece = _Run(piece.a1, piece.a1, piece.b1, cut, piece.a1, piece.a1, piece.b1, cut)
            front = runs.pop() if runs and runs[-1].a2 == piece.a1 else pieces[at - 1]
            piece = front.with_next(piece)
        if together(left[piece.c1 : piece.c2]) == together(right[piece.d1 : piece.d2]):
            continue
        if words and piece.c1 < piece.c2 and piece.d1 < piece.d2:
            mine = ours[owner[piece.c1] : owner[piece.c2 - 1] + 1]
            if _opened(mine) == _opened(theirs[heard[piece.d1] : heard[piece.d2 - 1] + 1]):
                continue
        runs.append(piece)
    out = []
    for run in runs:
        first, last = owner[run.a1], owner[run.a2 - 1] + 1
        said: list[str] = []
        at = run.b1
        while at < run.b2:
            index = heard[at]
            stop = min(run.b2, heard_starts[index + 1])
            complete = at == heard_starts[index] and stop == heard_starts[index + 1]
            said += [other[index]] if complete else right[at:stop]
            at = stop
        count = len(set(owner[run.c1 : run.c2]))
        there = (heard[run.d1], heard[run.d2 - 1] + 1) if run.d2 > run.d1 else (0, 0)
        kind = "insert" if run.c1 == run.c2 else "delete" if run.d1 == run.d2 else "replace"
        shared = share(last - first, said)
        alts, cut = tuple((size, tidy(text)) for size, text in shared), any(len(text) > MOST_CHARS for _, text in shared)
        out.append(Difference(kind, first, last, alts, count, *there, tuple(said), cut))
    return out


@dataclass
class _Run:
    """Units a1..a2 of the main reading and b1..b2 of the other, in whole words. Of these c1..c2 and d1..d2 differ."""

    a1: int
    a2: int
    b1: int
    b2: int
    c1: int = 0
    c2: int = 0
    d1: int = 0
    d2: int = 0

    def narrow(self, left: list[str], right: list[str]) -> None:
        self.c1, self.c2, self.d1, self.d2 = self.a1, self.a2, self.b1, self.b2
        while self.c1 < self.c2 and self.d1 < self.d2 and left[self.c1] == right[self.d1]:
            self.c1, self.d1 = self.c1 + 1, self.d1 + 1
        while self.c1 < self.c2 and self.d1 < self.d2 and left[self.c2 - 1] == right[self.d2 - 1]:
            self.c2, self.d2 = self.c2 - 1, self.d2 - 1

    def with_next(self, run: _Run) -> _Run:
        some = [r for r in (self, run) if r.c1 < r.c2 or r.d1 < r.d2]
        return _Run(self.a1, run.a2, self.b1, run.b2, some[0].c1, some[-1].c2, some[0].d1, some[-1].d2)
