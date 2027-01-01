"""The account of a file: whether every text in it was read. A second way through the file, which knows nothing of the first one,
lists all texts, also those in places that no reader knows. What the first way did not bring is counted for a warning."""

from __future__ import annotations

import re
from collections.abc import Iterable, Iterator

from lxml import etree

from ..errors import JobError
from .guard import Package
from .ooxml import Unit, local

_WORD = re.compile(r"[^\W_]+|[☐-☒✓-✘]")
_LETTER = re.compile(r"[^\W\d_]")
_CHART = re.compile(r"(?:^|/)charts/(?!style|colors)[^/]+\.xml$")
_NUMBERS = {"numCache", "numLit", "numDim"}  # of a chart
_SPACE = {"tab", "br", "cr", "noBreakHyphen", "ptab"}
# Texts of the format itself: field codes, places and sizes of drawings, and the cells that a chart was made from.
_NO_TEXT = {
    "instrText", "delInstrText", "fldData", "posOffset", "align", "pctWidth", "pctHeight", "pctPosHOffset", "pctPosVOffset", "f",
    "formatCode", "binData", "binItem", "extLst", "Fallback", "rPh", "col", "colOff", "row", "rowOff",
    "tableStyleId", "attrName",
}  # fmt: skip
_NOT_SHOWN = re.compile(
    r"(?:^|/)(?:docProps|customXml|theme|glossary|embeddings|pivotCache|externalLinks|ctrlProps|persons|_rels|charts)/"
    r"|/(?:styles|stylesWithEffects|settings|webSettings|fontTable|numbering|people|comments(?:Extended|Ids|Extensible)"
    r"|presProps|viewProps|tableStyles|commentAuthors|authors)\.xml$"
    r"|/diagrams/(?:drawing|layout|colors|quickStyle)\d*\.xml$|\[Content_Types\]"
)  # parts that hold nothing people see, and charts, whose numbers are written in another way (drawings.py)
# Programs name a picture after its file, or call it a picture, when nobody wrote a description.
_FILE_NAME = re.compile(r"(?:[^\s/]+[/\\])*[^/\\]{1,120}\.(?:png|jpe?g|gif|bmp|tiff?|webp|emf|wmf|svg|heic)|Picture|Name", re.I)
_MOST_MISSES = 300  # each costs a way through the whole text


def words(text: str) -> str:
    return " ".join(_WORD.findall(text))


def passages(root: etree._Element, skip: frozenset[str] = frozenset()) -> Iterator[list[str]]:
    """The texts of a part, those of one paragraph together."""
    out: dict[etree._Element, list[str]] = {}
    walk = etree.iterwalk(root, events=("start",), tag="{*}*")
    for _, node in walk:
        name = local(node)
        if name in _NO_TEXT or name in skip:
            walk.skip_subtree()
        elif name in _SPACE or (node.text and node.text.strip()):
            holder = next((a for a in node.iterancestors() if local(a) in ("p", "si", "is", "comment", "oMath")), node)
            out.setdefault(holder, []).append(" " if name in _SPACE else node.text or "")
    return iter(out.values())


def shown_parts(names: Iterable[str]) -> list[str]:
    return [name for name in names if name.endswith(".xml") and not _NOT_SHOWN.search(name)]


def told_of_pictures(root: etree._Element) -> int:
    """How many drawings of a part come with a description."""
    return sum(
        local(node) in ("docPr", "cNvPr")
        and bool(told := (node.get("descr") or "").strip())
        and not _FILE_NAME.fullmatch(told)
        for node in root.iter(etree.Element)
        if not any(local(a) == "Fallback" for a in node.iterancestors())
    )


class Read:
    """What was read of a file. Each word answers for one of the source."""

    def __init__(self, units: Iterable[Unit]) -> None:
        rows = []
        for unit in units:
            rows.append(words(unit.plain))
            rows.append(words(" ".join(str(word["alt"]) for word in unit.words or [] if word.get("alt"))))
        self._text = "\n" + "".join(f" {row} \n" for row in rows if row)
        self._used = bytearray(len(self._text))
        self._at = 0  # both ways go through a file in nearly the same order

    def _find(self, told: str, whole: bool) -> bool:
        sought = f" {told} " if whole else told
        for start, stop in ((self._at, len(self._text)), (0, min(self._at + len(sought), len(self._text)))):
            at = start
            while (at := self._text.find(sought, at, stop)) >= 0:
                end = at + len(sought)
                a, b = (at + 1, end - 1) if whole else (at, end)
                if self._used.find(1, a, b) < 0:
                    self._used[a:b] = b"\x01" * (b - a)
                    self._at = b
                    return True
                at += 1
        return False

    def of_charts(self, package: Package) -> int:
        """How many texts of charts were not read. Their numbers are written in another way, and one text can name many points."""
        count = 0
        for name in filter(_CHART.search, package.parts):
            try:
                root = package.xml(name)
            except JobError:
                continue  # drawings.py has named it
            for node in root.iter("{*}*"):
                told = words(node.text or "")
                if told and f" {told} " not in self._text:
                    around = {local(a) for a in (node, *node.iterancestors())}
                    count += not around & (_NO_TEXT if _LETTER.search(told) else _NO_TEXT | _NUMBERS)
        return count

    def without(self, found: Iterable[list[str]]) -> int:
        """How many passages were not read, or not in full."""
        count = 0
        for parts in found:
            told = words("".join(parts))
            if not told:
                continue
            if count >= _MOST_MISSES:
                count += 1
            elif not self._find(told, True):
                count += not all(self._find(part, False) for part in map(words, parts) if part)
        return count
