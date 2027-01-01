"""Words, how they are compared, and how text is put back together."""

from __future__ import annotations

import unicodedata
from collections.abc import Iterable
from dataclasses import dataclass, field

from ..numbers import belongs, kept, signed, without_rest

NO_SPACE = (
    (0x2E80, 0x2FDF), (0x3000, 0x30FF), (0x3400, 0x4DBF), (0x4E00, 0x9FFF), (0xF900, 0xFAFF), (0xFF00, 0xFFEF),
    (0x20000, 0x3FFFF), (0x0E00, 0x0E7F), (0x0E80, 0x0EFF), (0x1000, 0x109F), (0x1780, 0x17FF),
)  # fmt: skip

_LANGUAGE_ALIASES = {
    "cmn": "zh",
    "yue": "yue",
    "zsm": "ms",
    "tam": "ta",
    "eng": "en",
    "msa": "ms",
    "may": "ms",
    "iw": "he",
}


_BACK_MS = 2000
PAUSE_MS = 1200  # silence that ends a segment
_FAR_BACK_MS = 30_000


@dataclass(eq=False)
class Reading:
    """What another model heard in place of a run of words."""

    said: list[str]
    words: list[Word]  # the same with its times


@dataclass(eq=False)
class Alone:
    """Words that only the second model heard and that belong to no word of the first."""

    words: list[Word]
    like: Word | None = None  # a word of the person who said it, where that is known
    ahead: bool = False  # they were said before the word they are kept with, not after it


@dataclass
class Word:
    text: str
    start_ms: int
    end_ms: int
    speaker: str | None = None
    language: str | None = None
    utterance: int | None = None  # set when only utterance times are known
    utterance_start: int = 0
    utterance_end: int = 0
    differs: bool = False
    call: str | None = None
    second_call: str | None = None
    unsafe_speaker: bool = False
    guessed: bool = False  # the model gave an impossible time, so this one is only an estimate
    reading: Reading | None = None  # what the second model heard; the same object on all words of a run
    second_request: bool = False  # came only when this stretch was sent again
    alone: list[Alone] = field(default_factory=list)  # what only the second model heard, between this word and the next

    @property
    def middle(self) -> float:
        return (self.start_ms + self.end_ms) / 2


def unspaced(char: str) -> bool:
    code = ord(char)
    return any(low <= code <= high for low, high in NO_SPACE)


def join(words: list[str]) -> str:
    out = ""
    for word in words:
        word = word.strip()
        if not word:
            continue
        glue = "" if not out or (unspaced(out[-1]) and unspaced(word[0])) else " "
        out += glue + word
    return out


# Signs of a choice count like words: a ticked box is not an empty one. How a tick is drawn does not.
CHOICES = {c: some[0] for some in ("☑✓✔", "☒✗✘", "☐□", "○◯", "●◉") for c in some}


def normal(text: str) -> str:
    """Case, width and punctuation removed, so that only the words themselves are compared. In a number every sign counts that can
    change an amount, a date or a time: 80.00 is not 8000, 8.000 is not 8,000, -5% and (5) are not 5. How a number is written does
    not where that is certain (numbers.py): 8,000 is 8000, and so is 8,000.00."""
    folded = signed([text])[0]
    out = ""
    for i, c in enumerate(folded):
        if sign := kept(c):
            out += sign
        elif c in CHOICES:
            out += CHOICES[c]
        elif belongs(c) or c in "%‰" or unicodedata.category(c)[0] in "LMN" or unicodedata.category(c) == "Sc":
            out += c
        elif c == " " and out[-1:].isnumeric() and folded[i + 1 : i + 2].isnumeric():
            out += c  # 2 1/2
    return out


def compared(words: Iterable[str], amounts: bool = True) -> list[str]:
    """Each word as it is compared, with the signs that only its neighbours show to belong to a number. The first word of an
    amount stands for all of it (numbers.py). Without "amounts" each word is only itself: a row can be cut within an amount."""
    return [normal(word) for word in signed(words, amounts)]


def by_word(words: Iterable[str]) -> list[str]:
    return compared(words, amounts=False)


def units(text: str) -> list[str]:
    """Pieces to compare. Chinese and Thai go character by character because models split their words differently."""
    out: list[str] = []
    for token in text.split():
        run = ""
        for char in normal(token):
            if unspaced(char):
                if run:
                    out.append(run)
                    run = ""
                out.append(char)
            else:
                run += char
        if run:
            out.append(run)
    return out


def together(pieces: list[str], letters: bool = False) -> str:
    """Pieces as one text, to see whether two readings only set the spaces another way: RM 8,000 is RM8,000. Two numbers stay
    apart, because 12 3 is not 123, and so do two words, unless `letters` says that "di sini" is "disini"."""
    out = ""
    for piece in pieces:
        piece = without_rest(piece)
        if not piece:  # a word such as "ringgit", which the amount in front of it holds already
            continue
        numbers = out[-1:].isnumeric() and piece[:1].isnumeric()
        words = not letters and out[-1:].isalpha() and piece[:1].isalpha()
        out += " " + piece if numbers or words else piece
    return out


def language_code(tag: str | None) -> str | None:
    if not tag:
        return None
    base = tag.replace("_", "-").split("-")[0].lower()
    return _LANGUAGE_ALIASES.get(base, base) or None


def _cut(token: str, at: int) -> bool:
    """Whether a character is a word of its own here. A number stays whole with its signs, also in wide characters."""

    def loose(n: int) -> bool:
        if not 0 <= n < len(token) or not unspaced(token[n]) or token[n].isdecimal():
            return False
        plain = unicodedata.normalize("NFKC", token[n])
        return not (plain.isascii() and plain.isalpha())

    if not loose(at) or unicodedata.category(token[at])[0] not in "PS":
        return loose(at)
    return at + 1 == len(token) or loose(at + 1) or loose(at - 1)


def tokens(text: str) -> list[str]:
    """Split an utterance into display words."""
    out: list[str] = []
    for token in text.split():
        run = ""
        for at, char in enumerate(token):
            if _cut(token, at):
                if run:
                    out.append(run)
                    run = ""
                if at and unicodedata.category(char)[0] in "PM":
                    out[-1] += char
                else:
                    out.append(char)
            else:
                run += char
        if run:
            out.append(run)
    return out


def from_answer(answer: dict, offset_ms: int, length_ms: int, first_utterance: int = 0) -> list[Word]:
    """Turn a transcribe answer into words with times in the whole recording."""
    call = answer.get("model_call_id")
    by_segment = answer.get("timing") == "segment"
    out: list[Word] = []
    latest = 0
    last: dict[str | None, int] = {}
    for number, entry in enumerate(answer.get("words") or []):
        text = str(entry.get("text") or "").strip()
        if not text:
            continue
        # Times are model output: keep them inside the chunk.
        start = min(max(int(entry.get("start_ms") or 0), 0), length_ms)
        end = min(max(int(entry.get("end_ms") or 0), start), length_ms)
        speaker = entry.get("speaker") or None
        # Two people can talk at once, but one person cannot go back in time. Such a time is wrong: say so, do not hide it.
        guessed = start < last.get(speaker, 0) - _BACK_MS or start < latest - _FAR_BACK_MS
        if guessed:
            start = last.get(speaker, latest)
            end = max(end, start)
        last[speaker] = max(last.get(speaker, 0), start)
        latest = max(latest, start)
        language = language_code(entry.get("language"))
        if not by_segment:
            out.append(Word(text, start + offset_ms, end + offset_ms, speaker, language, call=call, guessed=guessed))
            continue
        parts = tokens(text)
        total = sum(len(p) for p in parts) or 1
        at = 0
        for part in parts:
            a = start + (end - start) * at // total
            at += len(part)
            b = start + (end - start) * at // total
            word = Word(part, a + offset_ms, b + offset_ms, speaker, language, call=call)
            word.utterance = first_utterance + number
            word.utterance_start, word.utterance_end = start + offset_ms, end + offset_ms
            out.append(word)
    return out
