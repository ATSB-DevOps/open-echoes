"""Comparing two rows of words in a time that nobody can make endless."""

from __future__ import annotations

from collections.abc import Hashable, Sequence
from difflib import Match
from difflib import SequenceMatcher as _Matcher
from itertools import accumulate

_MOST = 60_000_000  # steps, some seconds. Pages and recordings stay far below; a few words repeated thousands of times do not


class SequenceMatcher(_Matcher):
    """The one of Python, without its shortcut for frequent words. The same few words in thousands of places cost it time that
    grows with the third power of their number. After so many steps the rest counts as different, which marks too much but
    loses nothing."""

    def __init__(self, isjunk: None, a: Sequence[Hashable], b: Sequence[Hashable], autojunk: bool = False) -> None:
        super().__init__(isjunk, a, b, autojunk)
        self._left = _MOST
        self._cost = [0, *accumulate(1 + len(self.b2j.get(one, ())) for one in a)]

    def find_longest_match(self, alo: int = 0, ahi: int | None = None, blo: int = 0, bhi: int | None = None) -> Match:
        self._left -= self._cost[len(self.a) if ahi is None else ahi] - self._cost[alo]
        if self._left < 0:
            return Match(alo, blo, 0)
        return super().find_longest_match(alo, ahi, blo, bhi)
