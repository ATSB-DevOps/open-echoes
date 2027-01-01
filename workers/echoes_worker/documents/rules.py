"""What must never be translated."""

from __future__ import annotations

import re
import unicodedata

from ..speech.words import unspaced

_ADDRESS = re.compile(r"^(https?://|www\.|ftp://|mailto:|[\w.+-]+@[\w-]+\.)\S*$", re.I)
_PATH = re.compile(r"^([A-Za-z]:\\|\\\\|~?/)\S+$")
_IDENTIFIER = re.compile(r"^(\w*[a-z][A-Z]\w*(\(\))?|\w+(_\w+)+|[\w-]+(\.[\w-]+)+|[$#@%{<\[]\S*[}>\]%]?)$")
_CURRENCY = {"RM", "MYR", "USD", "SGD", "EUR", "GBP", "CNY", "RMB", "INR", "JPY", "IDR", "THB"}


def translatable(text: str) -> bool:
    """False for numbers, dates in digits, reference codes, addresses, formulas and empty text."""
    text = text.strip()
    if not text or text.startswith("="):
        return False
    if any(unspaced(c) and c.isalpha() for c in text):
        return True
    return any(_word(token) for token in text.split())


def _word(token: str) -> bool:
    bare = token.strip(".,;:!?()[]\"'“”‘’")
    if sum(unicodedata.category(c)[0] in "LM" for c in bare) < 2 or bare in _CURRENCY:
        return False
    if _ADDRESS.match(bare) or _PATH.match(bare) or _IDENTIFIER.match(bare):
        return False
    return not any(c.isdigit() for c in bare)
