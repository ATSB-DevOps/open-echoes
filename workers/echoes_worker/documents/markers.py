"""Formatting markers: how bold words, links and line breaks survive translation.

A paragraph is a row of pieces. Text in the paragraph's main format goes to the model bare. Text in any other format is
wrapped as ⟦1⟧...⟦/1⟧ and things that are not text (a picture, a line break, a page number) become ⟦2/⟧.
"""

from __future__ import annotations

import re
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any

from ..numbers import _MONEY

MARK = re.compile(r"⟦(/?)(\d+)(/?)⟧")


@dataclass
class Piece:
    text: str | None  # None: not text, must be kept as it is
    key: str = ""  # same key = same format
    parts: list[Any] = field(default_factory=list)
    shown: str = ""  # what a kept piece looks like in plain text, for example a line break
    joinable: bool = True
    raised: bool = False  # small and higher than the rest, such as the mark of a footnote


@dataclass
class Token:
    piece: Piece | None  # None: the main format
    text: str | None  # None: a kept piece


def marks_off(before: str, raised: str) -> bool:
    """Whether a raised figure would be taken for a digit of what stands before it: RM12,000 and the footnote 1."""
    return raised.strip()[:1].isdigit() and (before[-1:].isalnum() or before[-1:] in tuple("%)]\"'”’.,"))


def merge(pieces: list[Piece]) -> list[Piece]:
    out: list[Piece] = []
    for piece in pieces:
        last = out[-1] if out else None
        if (
            last
            and last.text is not None
            and piece.text is not None
            and last.joinable
            and piece.joinable
            # A lone space between two formats takes the format before it.
            and (last.key == piece.key or not piece.text.strip())
        ):
            last.text += piece.text
            last.parts += piece.parts
            continue
        out.append(piece)
    return out


_WORDS = re.compile(r"⟦/?\d+⟧")
_SIGNS = set("☐☑☒✓✔✗✘")  # of a choice; a full or an empty circle is mostly a bullet
_ALONE = r"(?<![^\W_])", r"(?![^\W_])"
# What stands beside a figure can make another one of it: RM500 is not in RM500.50, -RM500, $RM500, RM500% or (RM500).
_WHOLE_FIGURE = (  # a currency right before it is compared with the whole expression
    rf"(?:(?<![^\W_])(?<!\d[.,:/-])(?<![$€£¥+±−])(?<!(?<!\w)[-–])|(?<![^\W_])(?<![$€£¥]){_MONEY})",
    r"(?![^\W_])(?![.,:/-]\d)(?! ?[%‰])(?![-+](?!\w))",
)


def signs_of(text: str) -> Counter[str]:
    return Counter(c for c in text if c in _SIGNS)


def _finds(shown: str, text: str, joined: bool = False) -> list[tuple[int, int]]:
    """Where a text stands by itself: a page number 1 is not the 1 of 10. `joined`: the source has it right beside other letters,
    so it can stand like that here."""
    if not shown:
        return []
    if joined or not any(map(str.isalnum, shown)):
        return [m.span() for m in re.finditer(re.escape(shown), text)]
    figure = any(map(str.isdigit, shown))
    before, behind = _WHOLE_FIGURE if figure else _ALONE
    found = [m.span(1) for m in re.finditer(f"{before}({re.escape(shown)}){behind}", text, re.I if figure else 0)]
    return [(a, b) for a, b in found if not (figure and text[a - 1 : a] == "(" and text[b : b + 1] == ")")]


def _allot(text: str, some: list[tuple[str, bool]], source: str, at: list[int]) -> list[tuple[int, int] | None]:
    """A place in the text for each of these, the longer ones first, none of them twice. The order may be another one than in the
    source (`at`: where they begin there). Of several places for the same one it takes that with the same number."""
    out: list[tuple[int, int] | None] = [None] * len(some)
    taken: list[tuple[int, int]] = []
    for n in sorted(range(len(some)), key=lambda n: (-len(some[n][0]), at[n])):
        here, there = _finds(some[n][0], text, some[n][1]), _finds(some[n][0], source, some[n][1])
        free = [h for h in here if all(h[1] <= a or h[0] >= b for a, b in taken)]
        same = next((i for i, (start, _) in enumerate(there) if start >= at[n]), 0)
        place = here[same] if len(here) == len(there) > 0 and here[same] in free else next(iter(free), None)
        if place is not None:
            out[n] = place
            taken.append(place)
    return out


_SIDES = {  # what an answer comes down to; "not" in front of it turns it round
    "yes": "ya yes willing bersedia setuju bersetuju agree agrees agreed lulus pass passed approve approved diluluskan benar"
    " betul true correct ada hadir present valid sah lengkap complete diterima terima accept accepted guilty bersalah 是 同意 ஆம்",
    "no": "disagree disagrees disagreed decline declines declined refuse refuses refused unwilling menolak tolak ditolak"
    " reject rejected gagal fail failed salah wrong incorrect palsu"
    " false untrue absent invalid incomplete 否 不 不是 不同意 இல்லை",
    "man": "lelaki male man 男", "woman": "perempuan wanita female woman 女",
}  # fmt: skip
_SIDE = {word: name for name, words in _SIDES.items() for word in words.split()}
_NOT = {
    "tidak", "tak", "bukan", "belum", "tiada", "enggan", "tanpa", "no", "not", "non", "none", "never", "without", "cannot",
    "neither", "nor", "mustn", "shouldn", "wouldn", "couldn", "hadn", "don", "dont",
    "doesn", "didn", "isn", "wasn", "aren", "weren", "won", "haven", "hasn",
}  # fmt: skip
# Where another statement begins.
_JOINS = {"and", "but", "or", "nor", "also", "dan", "tetapi", "tapi", "atau", "serta", "malah", "juga"}
_OPPOSITE = {"yes": "no", "no": "yes", "man": "woman", "woman": "man"}
# "No, I disagree": a yes or no by itself, and what it is said about.
_FIRST = re.compile(
    r"^\W*(yes|ya|no|tidak|tak|bukan)"
    r"(?:\s*[,.;:!(\[\N{EN DASH}\N{EM DASH}-]+\s*|\s+(?=(?:i|we|he|she|they|saya|kami|kita|dia|mereka|beliau)\b))(?=\w)"
)

_LAST = re.compile(r"\s*[,(\[\N{EN DASH}\N{EM DASH}-]\s*(yes|ya|no|tidak|tak|bukan)\W*$")  # I disagree (no)


def _side(answer: str) -> str | None:
    """"I do not agree" and "tidak setuju" are a no, "did not fail" and "tidak gagal" a yes. Without a word that is known, only
    whether the answer has a "not"."""
    words = answer.split()
    if words and words[0].endswith(","):
        first, rest = _side(words[0][:-1]), _side(" ".join(words[1:]))
        return first if rest in (first, None) else "mixed" if rest == "mixed" else "both"  # "no, I agree" says two things
    clauses: list[list[str]] = [[]]
    for word in words:  # each statement by itself: "I do not agree and will not sign" is no yes
        if word in _JOINS:
            clauses.append([])
        clauses[-1].append(word)
    sides = {side for clause in clauses if (side := _statement(clause))}
    return "mixed" if len(sides) > 1 else next(iter(sides), None)


def _statement(words: list[str]) -> str | None:
    """What one statement comes down to. "mixed": it has more than one "not", and nobody works out what they say together."""
    turned = sum(w in _NOT and not "".join(words[n + 1 : n + 2])[:1].isdigit() for n, w in enumerate(words))  # not "no 5"
    known = next((_SIDE[w] for w in words if w in _SIDE), None)
    if turned > 1:
        return "mixed"
    return (_OPPOSITE[known] if turned else known) if known else "no" if turned else None


def _reversed(said: list[str], meant: list[str]) -> bool:
    """Whether an answer became its opposite, or the "not" went from one answer to another."""
    now, was = [*map(_side, said)], [*map(_side, meant)]
    if any(a != b and (a == "both" or b == "both") for a, b in zip(now, was, strict=True)):
        return True
    if any(a and _OPPOSITE.get(a, a) == b != a for a, b in zip(now, was, strict=True)):
        return True
    pairs = [(i, j) for i in range(len(now)) for j in range(len(now)) if was[i] and was[i] == now[j]]
    return any(now[i] is None and was[j] is None for i, j in pairs)


def _answers(text: str) -> tuple[list[str], list[str]]:
    """The signs of a choice in a text, and the words before, between and behind them."""
    parts = re.split(f"([{''.join(sorted(_SIGNS))}])", text)
    said = [part.casefold() for part in parts[::2]]
    said = [f"{last[1]}, {part[: last.start()]}" if (last := _LAST.search(part)) and last.start() else part for part in said]
    said = [_FIRST.sub(r"\1, ", part) for part in said]
    return parts[1::2], [" ".join(re.findall(r"^\w+,(?= )|[^\W_]+(?:[.,/-]?[^\W_]+)*|[-+−%$€£¥]", part)) for part in said]


def _bound(text: str, source: str, differ: Callable[[str, str], bool]) -> bool:
    """Whether each sign of a choice can stand at the same answer as in the source: the signs are the same in the same order, as
    are the places of words around them, no answer is the opposite of what it was, and none is the one of another sign. Whether
    a translated answer means the same nobody works out: ticks_to_compare says so."""
    (signs, said), (wanted, meant) = _answers(text), _answers(source)
    if signs != wanted or (signs and [bool(p) for p in said] != [bool(p) for p in meant]):
        return False

    def like(a: str, b: str) -> bool:
        return a == b or (any(map(str.isdigit, a)) and any(map(str.isdigit, b)) and not differ(b, a))

    if not signs:
        return True
    for n, one in enumerate(said):
        if one and not like(one, meant[n]) and any(like(one, other) for other in meant if other):
            return False
    return not _reversed(said, meant)


def ticks_to_compare(finished: str, source: str) -> bool:
    """Whether a line has signs of a choice and answers in other words than the source. With one sign only, not where both say a
    known yes or no and nothing else."""
    (signs, said), (_, meant) = _answers(finished), _answers(source)
    if len(signs) != 1:
        return bool(signs) and said != meant
    return any(a != b and (_side(a) not in _OPPOSITE or _side(a) != _side(b)) for a, b in zip(said, meant, strict=False))


_BESIDE = re.compile(r"[-+\N{MINUS SIGN}\N{EN DASH}\N{EM DASH}\N{PLUS-MINUS SIGN}~≈<>≤≥≠]")


def _signs_beside(text: str, place: tuple[int, int]) -> Counter[str]:
    """Signs right before and behind a figure, but not the "to" between two."""
    ahead, behind = text[: place[0]].rstrip(), text[place[1] :].lstrip()
    out: Counter[str] = Counter()
    if _BESIDE.match(ahead[-1:]) and not re.search(r"\d\W{0,3}$", ahead[:-1]):
        out["-" if ahead[-1] in "-−–—" else ahead[-1]] += 1
    if _BESIDE.match(behind[:1]) and not re.match(r"\W{0,3}(?:[A-Z]{2,3} ?)?\d", behind[1:]):
        out["-" if behind[0] in "-−–—" else behind[0]] += 1
    coin = re.search(rf"(?:{_MONEY})[ -]?$", ahead.casefold()), re.match(rf"-?(?:{_MONEY})(?![^\W_])", behind.casefold())
    out["$"] = sum(map(bool, coin))
    out["0"] = bool(re.search(r"\d[ '’]?$", text[: place[0]])) + bool(re.match(r"[ '’]?\d", text[place[1] :]))
    return out


def fits(finished: str, stays: list[str], source: str, language: str | None = None, ordered: bool = True) -> bool:
    """The one check of a line before it is written into a file of any format: `finished` as it will stand there, with all that a
    translation cannot change (`stays`), against its source. Each of these is there, whole, as often as in the source and in its
    order; the numbers, dates and signs that they are a part of are the same ones, and none is there more often; and the signs
    of a choice stand as they did. `ordered`: nothing but the text says which is which."""
    from ..figures import numbers_differ, same_around

    def differ(a: str, b: str) -> bool:
        return numbers_differ(a, b, language)

    if not _bound(finished, source, differ):
        return False
    glued = {shown: len(_finds(shown, source)) < stays.count(shown) for shown in stays}
    some = [(shown, glued[shown]) for shown in stays if any(map(str.isalnum, shown))]
    if not some:
        return True
    before = _allot(source, some, source, [0] * len(some))
    after = _allot(finished, some, source, [0] * len(some))
    if None in after:
        return False
    if ordered and None not in before:
        rows = ([some[n][0] for n in sorted(range(len(some)), key=lambda n: at[n])] for at in (before, after))  # type: ignore[arg-type, return-value]
        if next(rows) != next(rows):
            return False
    figures = [n for n, (shown, _) in enumerate(some) if any(map(str.isdigit, shown))]
    alone = [some[n][0] for n in figures if not some[n][1]]
    if any(len(_finds(shown, finished)) > len(_finds(shown, source)) for shown in alone):
        return False
    if not figures or None in before:
        return True
    was, now = ([at[n] for n in figures] for at in (before, after))
    added = sum((_signs_beside(finished, p) for p in now), Counter()) - sum((_signs_beside(source, p) for p in was), Counter())  # type: ignore[arg-type]
    return not added and same_around(source, was, finished, now, language)  # type: ignore[arg-type]


def finished(text: str, source: str) -> str | None:
    """A translation without markers as it will stand in the file. A sign of a choice at the beginning or the end stays there by
    itself; for others that a translation leaves out nobody knows the place."""
    wanted = signs_of(source)
    if signs_of(text) or not wanted:
        return text
    ends = source.strip()
    if wanted.total() > 1 or not {ends[:1], ends[-1:]} & _SIGNS:
        return None
    return f"{ends[0]} {text}" if ends[0] in _SIGNS else f"{text} {ends[-1]}"


def repeats(text: str, stays: list[str], source: str, language: str | None = None) -> bool:
    """Whether a translation without markers can go into the file, so that it says there what it says here."""
    line = finished(text, source)
    return line is not None and fits(line, stays, source, language)


def filled(text: str, kept: dict[str, str]) -> str:
    """A text with markers as it will stand in the file. `kept`: what is shown in place of a marker, by its number, and at the
    ends."""
    text = strip(re.sub(r"⟦(\d+)/⟧", lambda m: kept.get(m[1], " "), text))
    return " ".join(filter(None, (kept.get("head", "").strip(), text.strip(), kept.get("tail", "").strip())))


def parts_around(translated: str, fixed: list[str]) -> list[str] | None:
    """The text before, between and behind things that stay, in their order. None when one is not there."""
    out, rest = [], translated
    for shown in fixed:
        found = _finds(shown.strip(), rest)
        if not found:
            return None
        out.append(rest[: found[0][0]])
        rest = rest[found[0][1] :]
    return [*out, rest]


def _clean(text: str) -> str:
    return text.replace("⟦", "[").replace("⟧", "]")


class Marked:
    """One paragraph ready for translation."""

    def __init__(self, pieces: list[Piece]):
        pieces = merge(pieces)
        said = ""
        for piece in pieces:
            if piece.raised and marks_off(said, piece.text or ""):
                piece.text = "^" + (piece.text or "").lstrip()
            said += piece.shown if piece.text is None else piece.text
        self.pieces = pieces
        self.plain = "".join(p.shown if p.text is None else p.text for p in pieces).strip()
        # Things at either end stay at that end and need no marker.
        real = [i for i, p in enumerate(pieces) if p.text and p.text.strip()]
        first, last = (real[0], real[-1]) if real else (len(pieces), len(pieces) - 1)
        self.head, self.core, self.tail = pieces[:first], pieces[first : last + 1], pieces[last + 1 :]
        weight: Counter[str] = Counter()
        for piece in self.core:
            if piece.text is not None and piece.joinable:
                weight[piece.key] += len(piece.text)
        self.main_key = weight.most_common(1)[0][0] if weight else None
        texts = [p for p in self.core if p.text is not None]
        self.main = next((p for p in texts if p.joinable and p.key == self.main_key), texts[0] if texts else None)
        self.numbered: dict[int, Piece] = {}
        text = ""
        for piece in self.core:
            if piece is self.main or (piece.text is not None and piece.joinable and piece.key == self.main_key):
                text += _clean(piece.text or "")
                continue
            number = len(self.numbered) + 1
            self.numbered[number] = piece
            text += f"⟦{number}/⟧" if piece.text is None else f"⟦{number}⟧{_clean(piece.text)}⟦/{number}⟧"
        self.lead = text[: len(text) - len(text.lstrip())]
        self.trail = text[len(text.rstrip()) :]
        self.text = text.strip()

    def stays(self) -> list[str]:
        """What a translation cannot change, such as the answer in a field of a form, as it is shown."""
        return [p.shown.strip() for p in self.pieces if p.text is None and any(c.isalnum() or c in _SIGNS for c in p.shown)]

    def kept(self) -> dict[str, str]:
        """What is shown in place of each marker of something that is no text, and at the ends, where such things have none."""
        ends = {name: "".join(p.shown for p in row if p.text is None) for name, row in (("head", self.head), ("tail", self.tail))}
        inside = {str(n): p.shown for n, p in self.numbered.items() if p.text is None}
        return {n: shown for n, shown in (ends | inside).items() if shown.strip()}

    def _at_the_ends(self, translated: str) -> None:
        """What stands before and behind the words has no marker. A translation that was made from the plain text repeats it.
        There it goes in place of what is repeated, so that it does not stand in the file twice."""
        core = "".join(p.shown if p.text is None else p.text for p in self.core)
        said = strip(translated)
        joined = self._joined()

        def repeated(row: list[Piece], n: int) -> bool:
            shown = row[n].shown.strip() if row[n].text is None else ""
            same = sum(p.text is None and p.shown.strip() == shown for p in row[n:])
            close = id(row[n]) in joined
            return bool(shown) and len(_finds(shown, said, close)) >= len(_finds(shown, core, close)) + same

        outer = next((n for n in range(len(self.head)) if repeated(self.head, n)), None)
        if outer is not None:
            moved, self.head, self.lead = self.head[outer:], self.head[:outer], ""
            self.core = moved + self.core
            self._number(moved)
        self.tail.reverse()
        outer = next((n for n in range(len(self.tail)) if repeated(self.tail, n)), None)
        self.tail.reverse()
        if outer is not None:
            end = len(self.tail) - outer
            moved, self.tail, self.trail = self.tail[:end], self.tail[end:], ""
            self.core = self.core + moved
            self._number(moved)

    def _joined(self) -> set[int]:
        """The kept pieces that stand right beside a letter or digit."""
        out, whole = set(), [p.shown if p.text is None else p.text for p in self.pieces]
        for n, piece in enumerate(self.pieces):
            if piece.text is None and whole[n]:
                before, behind = "".join(whole[:n])[-1:], "".join(whole[n + 1 :])[:1]
                if (before.isalnum() and whole[n][0].isalnum()) or (whole[n][-1].isalnum() and behind.isalnum()):
                    out.add(id(piece))
        return out

    def _number(self, pieces: list[Piece]) -> None:
        for piece in pieces:
            if piece.text is None:
                number = len(self.numbered) + 1
                self.numbered[number] = piece
                self.text += f"⟦{number}/⟧"

    def tokens(self, translated: str) -> list[Token]:
        """Split a translation back into pieces. `head` and `tail` hold only afterwards what stays at the ends. Without usable
        markers all text takes the main format. What is not text, such as a page number, goes where the translation shows it."""
        self._at_the_ends(translated)
        body = translated.strip()
        lost: list[Token] = []
        if not intact(self.text, body):
            kept = [n for n, p in self.numbered.items() if p.text is None]
            if Counter(m[0] for m in MARK.finditer(body) if m[3]) == Counter(f"⟦{n}/⟧" for n in kept):
                body = _WORDS.sub("", body)
            else:
                body, missing = self._placed(strip(body), kept)
                lost = [Token(self.numbered[n], None) for n in missing]
        out: list[Token] = [Token(None, self.lead)]
        at = 0
        inside: int | None = None
        for mark in MARK.finditer(body):
            out.append(Token(self.numbered[inside] if inside is not None else None, body[at : mark.start()]))
            at = mark.end()
            number = int(mark[2])
            if mark[3]:
                out.append(Token(self.numbered[number], None))
            else:
                inside = None if mark[1] else number
        out.append(Token(None, body[at:]))
        out.append(Token(None, self.trail))
        for token in out:  # raised letters need no sign for it in the file
            if token.piece is not None and token.piece.raised and token.text:
                token.text = token.text.removeprefix("^")
        return [t for t in out if t.text is None or t.text or t.piece is not None] + lost

    def _placed(self, body: str, kept: list[int]) -> tuple[str, list[int]]:
        """Put the markers of kept pieces in place of their text, where a translation repeats it: "Page 1 of 5"."""
        source, at = "", {}
        numbers = {id(p): n for n, p in self.numbered.items()}
        for piece in self.core:
            if id(piece) in numbers:
                at[numbers[id(piece)]] = len(source)
            source += piece.shown if piece.text is None else piece.text
        joined = self._joined()
        some = []
        for number in kept:
            shown = self.numbered[number].shown
            some.append((shown if shown.isspace() else shown.strip(), id(self.numbered[number]) in joined))
        found = _allot(body, some, source, [at[number] for number in kept])
        places = [(place, number) for place, number in zip(found, kept, strict=True) if place is not None]
        for (start, end), number in sorted(places, reverse=True):
            body = f"{body[:start]}⟦{number}/⟧{body[end:]}"
        return body, [number for place, number in zip(found, kept, strict=True) if place is None]


def has_markers(text: str) -> bool:
    return MARK.search(text) is not None


def strip(text: str) -> str:
    return MARK.sub("", text)


def intact(source: str, translated: str) -> bool:
    """Every marker of the source is there exactly once, properly opened and closed, and none is invented."""
    wanted = Counter(m[0] for m in MARK.finditer(source))
    got = list(MARK.finditer(translated))
    if Counter(m[0] for m in got) != wanted:
        return False
    inside: str | None = None
    for mark in got:
        if mark[3]:
            if inside is not None:
                return False
        elif mark[1]:
            if inside != mark[2]:
                return False
            inside = None
        else:
            if inside is not None:
                return False
            inside = mark[2]
    return inside is None
