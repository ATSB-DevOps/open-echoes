"""Text in charts, diagrams (SmartArt) and drawn boxes. Office keeps it in parts of its own, away from the paragraphs."""

from __future__ import annotations

import contextlib
from collections.abc import Iterator

from lxml import etree

from ..errors import JobError
from ..plain import printable
from .changes import now_and_before, struck, versions
from .guard import Package
from .ooxml import Unit, local

A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
_POINTS = 100  # of a chart in one segment


def crossed(run: etree._Element | None) -> bool:
    """Whether a run of drawn text is struck out."""
    props = run.find(A + "rPr") if run is not None else None
    return props is not None and props.get("strike", "noStrike") != "noStrike"


def lines(root: etree._Element) -> list[str]:
    """Paragraphs of drawn text, without the second copy for old programs."""
    out = []
    for node in root.iter(A + "p"):
        if any(local(a) == "Fallback" for a in node.iterancestors()):
            continue
        text = "".join(
            "\n" if local(t) == "br" else struck(t.text or "") if crossed(t.getparent()) else t.text or ""
            for t in node.iter(A + "t", A + "br")
        ).strip()
        if text:
            out.append(text)
    return out


def _points(node: etree._Element | None) -> dict[int, str]:
    """What a chart remembers of the cells it was made from, by position."""
    if node is None:
        return {}
    out = {}
    for cache in node.iter(etree.Element):
        if local(cache) not in ("strCache", "numCache", "strLit", "numLit", "lvl"):
            continue
        form = next((c.text or "" for c in cache if local(c) == "formatCode"), "")
        for point in (c for c in cache if local(c) == "pt"):
            value = "".join(v.text or "" for v in point if local(v) == "v").strip()
            place = point.get("idx") or ""
            if value and place.isdigit():
                # A category can have several levels, such as a year above its months. The outer one is listed later.
                value = _date(value, form)
                out[int(place)] = f"{value} {out[int(place)]}" if int(place) in out else value
    return out


def _date(value: str, form: str) -> str:
    from openpyxl.styles.numbers import is_date_format
    from openpyxl.utils.datetime import from_excel

    if form and is_date_format(form):
        with contextlib.suppress(ValueError, TypeError, OverflowError):
            when = from_excel(float(value))
            return when.isoformat(" ").removesuffix(" 00:00:00")  # type: ignore[union-attr,arg-type]
    return value


def _chart(root: etree._Element) -> list[str]:
    out = lines(root)
    series = [n for n in root.iter(etree.Element) if local(n) == "ser"]
    within = [c for s in series for c in s.iter(etree.Element)]
    inside = {id(c) for c in within}
    for node in root.iter(etree.Element):
        if local(node) == "strCache" and id(node) not in inside:  # a title taken from a cell
            out += _points(node.getparent()).values()
        elif local(node) in ("strDim", "numDim"):  # the newer kinds of charts
            out += [p.text.strip() for p in node.iter(etree.Element) if local(p) == "pt" and (p.text or "").strip()]
    for one in series:
        parts = {local(c): c for c in one}
        name = " ".join(_points(parts.get("tx")).values())
        if not name and "tx" in parts:
            name = " ".join(v.text.strip() for v in parts["tx"] if local(v) == "v" and v.text)
        names = _points(parts.get("cat") if "cat" in parts else parts.get("xVal"))
        values = _points(parts.get("val") if "val" in parts else parts.get("yVal"))
        places = sorted({*names, *values})
        if not places and name:
            out.append(name)
        for first in range(0, len(places), _POINTS):
            told = "; ".join(f"{names.get(i, '')} {values.get(i, '')}".strip() for i in places[first : first + _POINTS])
            out.append(f"{name}: {told}" if name else told)
    return out


def _diagram(root: etree._Element) -> list[str]:
    return [text for node in root.iter(etree.Element) if local(node) == "pt" for text in lines(node)]


def drawn(package: Package, part: str, root: etree._Element) -> Iterator[tuple[etree._Element, str, list[str]]]:
    """Each chart and diagram that a part shows, in order: its element, its kind and its texts."""
    links = package.rels(part)
    for node in root.iter(etree.Element):
        kind, wanted = {"chart": ("chart", "id"), "relIds": ("diagram", "dm")}.get(local(node), ("", ""))
        if not kind or any(local(a) == "Fallback" for a in node.iterancestors()):
            continue
        link = next((v for k, v in node.attrib.items() if "}" in k and etree.QName(k).localname == wanted), None)
        if link not in links or links[link][1] not in package.parts:
            package.notices.add("text_not_read", count=1)  # it is shown, but its part is not in the file
            continue
        name = links[link][1]
        try:
            source = package.xml(name)
            texts = _chart(source) if kind == "chart" else _diagram(source)
            for what, target in package.rels(name).values():
                if what == "chartUserShapes":  # boxes drawn on top of the chart
                    texts += lines(package.xml(target))
        except JobError as exc:
            if exc.code != "file_damaged":
                raise
            continue  # stays in the list of what was not read
        # Without remembered values a chart in a workbook still shows cells, and those are read. Elsewhere its data is hidden.
        refers = package.kind == "xlsx" and any(local(n) == "f" for n in source.iter(etree.Element))
        if texts or refers or kind == "diagram":
            package.read_drawings.add(name)
        yield node, kind, [t for t in (printable(t).strip() for t in texts) if t]


def as_units(place: str, texts: list[str]) -> list[Unit]:
    """Not marked for translation: this text is read, but a translated file keeps it as it is."""
    out: list[Unit] = []
    for n, text in enumerate(texts, 1):
        now, before = now_and_before(text)
        out += versions(f"{place}/p{n}", now, "", before) if now != before else [Unit(f"{place}/p{n}", text, "")]
    return out


def count_embedded(root: etree._Element) -> int:
    """Files of other programs inside a slide or sheet."""
    return sum(
        local(node) in ("oleObj", "oleObject") and not any(local(a) == "Fallback" for a in node.iterancestors())
        for node in root.iter(etree.Element)
    )
