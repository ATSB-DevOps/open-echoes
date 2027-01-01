"""Shared parts of the Office readers: numbered paragraphs and writing a translation back into one."""

from __future__ import annotations

import re
from collections.abc import Callable
from copy import deepcopy
from dataclasses import dataclass, field

from lxml import etree

from .markers import Marked, Piece

MAX_UNITS = 50_000


@dataclass
class Unit:
    """A translatable paragraph or cell: where it is, its text, and its text with formatting markers."""

    locator: str
    plain: str
    marked: str  # empty for what is only read, never written back
    words: list[dict] | None = None  # set where another version of the text goes with it
    flags: list[str] = field(default_factory=list)
    stays: list[str] = field(default_factory=list)  # what a translation has to repeat, for it cannot be changed
    kept: dict[str, str] = field(default_factory=dict)  # what is shown in place of the markers of these, by number
    never: list[str] = field(default_factory=list)  # expressions of formulas that a translation may not come to fit


def local(node: etree._Element) -> str:
    return node.tag.rsplit("}", 1)[-1] if isinstance(node.tag, str) else ""


def natural(name: str) -> list[object]:
    return [int(t) if t.isdigit() else t for t in re.split(r"(\d+)", name)]


def format_key(props: etree._Element | None, ignore: set[str]) -> str:
    """The same for two runs that look the same. Language and spell-check marks do not count."""
    if props is None:
        return ""
    copy = deepcopy(props)
    for node in list(copy):
        if local(node) in ignore:
            copy.remove(node)
    for name in ("lang", "altLang", "dirty", "err", "noProof", "smtClean"):
        copy.attrib.pop(name, None)
    return etree.tostring(copy, method="c14n").decode() if len(copy) or copy.attrib else ""


def write_back(
    parent: etree._Element,
    marked: Marked,
    translated: str,
    *,
    at: int,
    new_run: Callable[[Piece, str], etree._Element],
    set_text: Callable[[Piece, str], None],
    front: list[etree._Element] | None = None,
    back: list[etree._Element] | None = None,
) -> None:
    """Rebuild the content of a paragraph from a translation. `at` is where the content starts among the children."""
    fresh: list[etree._Element] = list(front or [])
    tokens = marked.tokens(translated)
    for piece in marked.head:
        fresh += piece.parts
    whole = marked.main if marked.main is not None and not marked.main.joinable else None  # nothing but a link, for example
    for token in tokens:
        if token.text is None:
            assert token.piece is not None
            fresh += token.piece.parts
        elif token.piece is None and whole is not None and token.text.strip():
            set_text(whole, token.text)
            fresh += whole.parts
            whole = None
        elif token.piece is None:
            if token.text:
                assert marked.main is not None
                fresh.append(new_run(marked.main, token.text))
        elif token.piece.joinable:
            fresh.append(new_run(token.piece, token.text))
        else:
            set_text(token.piece, token.text)
            fresh += token.piece.parts
    for piece in marked.tail:
        fresh += piece.parts
    fresh += back or []
    for piece in marked.pieces:
        for part in piece.parts:
            if part.getparent() is parent:
                parent.remove(part)
    for node in (*(front or []), *(back or [])):
        if node.getparent() is parent:
            parent.remove(node)
    for offset, node in enumerate(fresh):
        parent.insert(at + offset, node)
