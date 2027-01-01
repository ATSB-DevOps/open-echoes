"""Text that every file format accepts."""

from __future__ import annotations

import unicodedata


def printable(text: str) -> str:
    """Without control characters, broken code points and the code points that Unicode says are not characters."""
    if text.isascii() and text.isprintable():
        return text
    return "".join(c for c in text if c in "\n\t" or _allowed(c))


def _allowed(char: str) -> bool:
    code = ord(char)
    if code & 0xFFFE == 0xFFFE or 0xFDD0 <= code <= 0xFDEF:
        return False
    return unicodedata.category(char) not in ("Cc", "Cs")
