"""Whether a text holds another one, word for word."""

from __future__ import annotations

from ..numbers import signed, without_rest
from .words import together, units


class Held:
    """What texts hold, word for word. Each place answers for one text only: what stands there twice was read twice. A part of the
    texts (`some`, by their numbers) shares its places with the whole."""

    def __init__(self, texts: list[str], whole: Held | None = None, some: list[int] | None = None) -> None:
        self._whole, self._some = whole, some or []
        self._places: list[tuple[int, int]] = []  # of each text
        parts: list[str] = []
        size, starts, ends = 0, set(), set()
        self.first, self.last = set(), set()  # where a whole text begins and ends
        for text in texts:
            begins = None
            for piece in _exactly(text):
                piece = without_rest(piece)
                if not piece:
                    continue
                if parts and parts[-1][-1].isnumeric() and piece[0].isnumeric():
                    parts.append(" ")
                    size += 1
                begins = size if begins is None else begins
                starts.add(size)
                parts.append(piece)
                size += len(piece)
                ends.add(size)
            self._places.append((size if begins is None else begins, size))
            if begins is not None:
                self.first.add(begins)
                self.last.add(size)
        self.text = "".join(parts)
        self.starts, self.ends = starts, ends
        self._used = bytearray(len(self.text))
        self._next: dict[tuple[str, bool], int] = {}  # where to go on looking for the same words

    def part(self, texts: list[str], some: list[int]) -> Held:
        return Held([texts[n] for n in some], self, some)

    def _share(self, back: bool = False) -> None:
        for (a, b), n in zip(self._places, self._some, strict=False):
            c, d = self._whole._places[n]
            if back:
                self._whole._used[c:d] = self._used[a:b]
            else:
                self._used[a:b] = self._whole._used[c:d]

    def take(self, text: str, least: int = 1) -> bool:
        """Whether these words stand somewhere, none of them cut: RM50 is not in RM500. Fewer words than `least` have to be a
        whole text of their own."""
        pieces = _exactly(text)
        told = together(pieces, letters=True)
        if not told:
            return False
        self._share()
        alone = len(pieces) < least
        starts, ends, key = (self.first, self.last, (told, True)) if alone else (self.starts, self.ends, (told, False))
        at = self._next.get(key, 0)
        while (at := self.text.find(told, at)) >= 0:
            end = at + len(told)
            if at in starts and end in ends and self._used.find(1, at, end) < 0:
                self._used[at:end] = b"\x01" * len(told)
                self._share(back=True)
                self._next[key] = end
                return True
            at += 1
        self._next[key] = len(self.text)
        return False

    def ends_with(self, text: str) -> bool:
        told = together(_exactly(text), letters=True)
        return bool(told) and self.text.endswith(told) and len(self.text) - len(told) in self.starts


def _exactly(text: str) -> list[str]:
    return [unit for word in signed(text.split(), amounts=True) for unit in units(word)]
