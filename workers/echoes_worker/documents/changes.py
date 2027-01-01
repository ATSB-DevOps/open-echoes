"""Text that a file shows as taken out, or does not show at all. It is never read as if it still stood there, and never dropped:
what was struck out goes beside the words as what stood there before, hidden text is a passage of its own that says so."""

from __future__ import annotations

import re

from ..readings import changed, pieces
from .markers import Marked
from .ooxml import Unit

GONE = "[…]"  # stands where a passage was taken out that has no word beside it
HIDDEN = "hidden_in_file"
COMPARE = "compare_with_original"  # the file does not say beyond doubt how this reads
# Around struck-out words, where text is passed on as text: two signs of ancient Greek song that no text of ours uses. They have
# to be printable, since trafilatura drops what is not. Files cannot bring them along: see clean.
_OPEN, _CLOSE = "\N{GREEK VOCAL NOTATION SYMBOL-1}", "\N{GREEK VOCAL NOTATION SYMBOL-2}"
_STRUCK = re.compile(f"{_OPEN}[^{_CLOSE}]*(?:{_CLOSE}|$)")


_LEAST_CONTRAST = 1.6  # light grey on white has about that


def hard_to_see(ink: tuple[int, ...], behind: tuple[int, ...]) -> bool:
    """Whether letters hardly differ from what is behind them (WCAG contrast of two colours of red, green and blue up to 255)."""

    def light(colour: tuple[int, ...]) -> float:
        parts = [p / 255 / 12.92 if p <= 10 else ((p / 255 + 0.055) / 1.055) ** 2.4 for p in colour]
        return 0.2126 * parts[0] + 0.7152 * parts[1] + 0.0722 * parts[2] + 0.05

    a, b = light(ink), light(behind)
    return max(a, b) / min(a, b) < _LEAST_CONTRAST


def clean(text: str) -> str:
    return text.replace(_OPEN, "").replace(_CLOSE, "")


def struck(text: str) -> str:
    return f"{_OPEN}{clean(text)}{_CLOSE}" if text else ""


def now_and_before(text: str) -> tuple[str, str]:
    """A text without its struck-out words, and with them."""
    if _OPEN not in text:
        return text, text
    now = re.sub(r"(?<=\S)[ \t]{2,}(?=\S)", " ", _STRUCK.sub("", text))
    return now.strip(), clean(text).strip()


def versions(locator: str, plain: str, marked: str, earlier: str) -> list[Unit]:
    """A paragraph as it is now, and with it what stood there before."""
    words, apart = changed(plain, earlier, "tracked_change", disputed=True)
    out = [Unit(locator, plain, marked, words, ["disagreement"] if any(w.get("d") for w in words) else [])] if plain else []
    for number, text in enumerate(apart, 1):
        gone = [{"t": GONE, "s": None, "e": None, "d": True, "alt": p, "alt_from": "tracked_change"} for p in pieces(text)]
        place = f"{locator}/deleted{number}" if plain else locator
        out.append(Unit(place, " ".join([GONE] * len(gone)), "", gone, ["disagreement"]))
    return out


def passage(locator: str, plain: str, marked: str, whole: Marked | None, earlier: str | None = None) -> list[Unit]:
    """A paragraph of any format that a translation can go back into. `whole`: the same with its pieces, of which a translation
    cannot change some, such as an answer in a field. Every reader comes through here, so that no format can forget it."""
    if not plain and not earlier:
        return []
    out = versions(locator, plain, marked, earlier) if earlier not in (None, plain) else [Unit(locator, plain, marked)]
    if plain and marked and whole:
        out[0].stays, out[0].kept = whole.stays(), whole.kept()
    return out


def unseen(locator: str, texts: list[str]) -> list[Unit]:
    """Words of a paragraph that nobody sees who opens the file."""
    texts = [" ".join(text.split()) for text in texts]
    return [Unit(f"{locator}/hidden{n}", text, "", flags=[HIDDEN]) for n, text in enumerate(filter(None, texts), 1)]
