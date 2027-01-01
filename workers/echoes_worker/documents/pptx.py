"""PowerPoint files: slides, tables, groups and speaker notes."""

from __future__ import annotations

from collections.abc import Iterator
from copy import deepcopy

from lxml import etree

from ..errors import JobError
from .account import Read, passages, told_of_pictures
from .changes import HIDDEN, passage, versions
from .docx import TAGS, formula
from .drawings import as_units, count_embedded, crossed, drawn
from .guard import Package
from .markers import Marked, Piece
from .ooxml import MAX_UNITS, Unit, format_key, local, write_back
from .pictures import Picture, unclaimed, used

A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
_NUMBER = "sldNum"  # PowerPoint counts the slides itself
MAX_SLIDES = 1000


def _slides(package: Package) -> list[str]:
    main = next((t for kind, t in package.rels("").values() if kind == "officeDocument"), "ppt/presentation.xml")
    links = package.rels(main)
    ids = [node.get(R + "id") for node in package.xml(main).iter(P + "sldId")]
    slides = [links[i][1] for i in ids if i in links]
    if len(slides) > MAX_SLIDES:
        raise JobError("file_too_large", f"Presentations with more than {MAX_SLIDES} slides are not supported.")
    return slides


def _placeholder(shape: etree._Element) -> str | None:
    node = shape.find(f"{P}nvSpPr/{P}nvPr/{P}ph")
    return None if node is None else node.get("type", "obj")


def _shapes(root: etree._Element) -> Iterator[etree._Element]:
    for node in root.iter(P + "sp", P + "graphicFrame"):
        if not any(local(a) == "Fallback" for a in node.iterancestors()):
            yield node


def _paragraphs(root: etree._Element, prefix: str, *, notes: bool = False) -> Iterator[tuple[str, etree._Element]]:
    count = 0
    for number, shape in enumerate(_shapes(root), 1):
        kind = _placeholder(shape)
        if kind == _NUMBER and _only_a_number(shape):
            continue
        if local(shape) == "graphicFrame":
            for r, row in enumerate(shape.iter(A + "tr"), 1):
                for c, cell in enumerate(row.findall(A + "tc"), 1):
                    for p, node in enumerate(cell.iter(A + "p"), 1):
                        yield f"{prefix}/shape{number}/r{r}/c{c}/p{p}", node
            continue
        body = shape.find(P + "txBody")
        for p, node in enumerate(body.findall(A + "p") if body is not None else [], 1):
            spoken = notes and kind == "body"
            count += spoken
            yield (f"{prefix}/p{count}" if spoken else f"{prefix}/shape{number}/p{p}"), node


def _only_a_number(shape: etree._Element) -> bool:
    return not any(c.isalpha() for t in shape.iter(A + "t") for c in t.text or "")


def _stories(package: Package) -> Iterator[tuple[str, etree._Element, list[tuple[str, etree._Element]]]]:
    for number, name in enumerate(_slides(package), 1):
        root = package.xml(name)
        yield name, root, list(_paragraphs(root, f"slide{number}"))
        for kind, target in package.rels(name).values():
            if kind == "notesSlide" and target in package.parts:
                notes = package.xml(target)
                yield target, notes, list(_paragraphs(notes, f"slide{number}/notes", notes=True))


def _around_slides(package: Package) -> tuple[list[Unit], int, int]:
    """What slides show from their layout and master, each once, how many drawings there come with a description, and how many
    slides have lost their layout. Sample text of placeholders shows on no slide."""
    seen: set[str] = set()
    out: list[Unit] = []
    unknown: list[str] = []
    described = 0

    def look(part: str, kind: str) -> None:
        nonlocal described
        if not any(name == kind and target in package.parts for name, target in package.rels(part).values()):
            unknown.append(part)  # each slide has a layout, and each layout a master
        for name, target in package.rels(part).values():
            if name != kind or target in seen or target not in package.parts:
                continue
            seen.add(target)
            root = package.xml(target)
            described += told_of_pictures(root)
            number = 0
            for shape in _shapes(root):
                for node in shape.iter(A + "p") if _placeholder(shape) is None else ():
                    if text := _marked(node, before=True).plain:
                        number += 1
                        now = _marked(node).plain
                        place = f"layout{len(seen)}/p{number}"
                        out.extend(versions(place, now, "", text) if now != text else [Unit(place, text, "")])
            for n, (_, what, texts) in enumerate(drawn(package, target, root), 1):
                out.extend(as_units(f"layout{len(seen)}/{what}{n}", texts))
            if kind == "slideLayout" and root.get("showMasterSp") not in ("0", "false"):
                look(target, "slideMaster")

    for slide in _slides(package):
        if package.xml(slide).get("showMasterSp") not in ("0", "false"):
            look(slide, "slideLayout")
    return out, described, len(unknown)


def _comments(package: Package, slide: str) -> list[str]:
    """What people wrote beside a slide."""
    out = []
    for kind, target in package.rels(slide).values():
        if kind != "comments" or target not in package.parts:
            continue
        for node in package.xml(target).iter(etree.Element):
            if local(node) == "text" and (node.text or "").strip():
                out.append((node.text or "").strip())
            elif local(node) == "txBody":
                out += ["".join(t.text or "" for t in p.iter(A + "t")).strip() for p in node.iter(A + "p")]
    return [text for text in out if text]


def _marked(node: etree._Element, before: bool = False) -> Marked:
    """`before`: with the words that are struck out."""
    pieces = []
    for child in node:
        name = local(child)
        if name in ("pPr", "endParaRPr"):
            continue
        text = child.find(A + "t")
        if name == "r" and text is not None and not before and crossed(child):
            pieces.append(Piece(None, parts=[child]))
        elif name == "r" and text is not None:
            props = child.find(A + "rPr")
            link = props is not None and props.find(A + "hlinkClick") is not None
            key = format_key(props, set())
            pieces.append(Piece(text.text or "", key=f"{key}{len(pieces) if link else ''}", parts=[child]))
        elif name == "br":
            pieces.append(Piece(None, parts=[child], shown="\n"))
        elif text is None:
            chosen = next((c for c in child if local(c) == "Choice"), child)  # an equation
            pieces.append(Piece(None, parts=[child], shown=formula(chosen)))
        else:
            pieces.append(Piece(None, parts=[child], shown=text.text or ""))
    return Marked(pieces)


def _hidden_shape(node: etree._Element) -> bool:
    """Whether the paragraph sits in a shape, or a group of shapes, that was switched off."""
    for above in node.iterancestors():
        names = [n for c in above if local(c).startswith("nv") for n in c if local(n) == "cNvPr"]
        if any(n.get("hidden") in ("1", "true") for n in names):
            return True
    return False


def _write(node: etree._Element, translated: str, language: str) -> None:
    marked = _marked(node)

    def new_run(piece: Piece, text: str) -> etree._Element:
        run = deepcopy(piece.parts[0])
        run.find(A + "t").text = text
        props = run.find(A + "rPr")
        if props is None:
            props = etree.Element(A + "rPr")
            run.insert(0, props)
        props.set("lang", TAGS.get(language, language))
        for name in ("altLang", "err", "dirty"):
            props.attrib.pop(name, None)
        return run

    def set_text(piece: Piece, text: str) -> None:  # every text piece here is a plain run
        raise AssertionError

    if language in ("ar", "ur"):
        props = node.find(A + "pPr")
        if props is None:
            props = etree.Element(A + "pPr")
            node.insert(0, props)
        props.set("rtl", "1")
        props.set("algn", "r")
    at = 1 if len(node) and local(node[0]) == "pPr" else 0
    write_back(node, marked, translated, at=at, new_run=new_run, set_text=set_text)


def read(package: Package) -> list[Unit]:
    out: list[Unit] = []
    slides = {name: number for number, name in enumerate(_slides(package), 1)}
    slide, package.slides = 0, len(slides)
    hidden = {name: f"slide{number}" for name, number in slides.items() if package.xml(name).get("show") in ("0", "false")}
    unseen = {*hidden, *(t for name in hidden for kind, t in package.rels(name).values() if kind == "notesSlide")}
    struck = covert = described = 0
    for name, root, found in _stories(package):
        described += told_of_pictures(root)
        for locator, node in found:
            marked, first = _marked(node), len(out)
            if any(map(crossed, node)):
                struck += 1
                out += passage(locator, marked.plain, marked.text, marked, _marked(node, before=True).plain)
            elif marked.plain:
                out += passage(locator, marked.plain, marked.text, marked)
            if name in unseen or _hidden_shape(node):
                for unit in out[first:]:
                    unit.flags.append(HIDDEN)
                    covert += name not in unseen
        place = f"slide{slides.get(name, slide)}" + ("" if name in slides else "/notes")
        slide = slides.get(name, slide)
        for number, (_, kind, texts) in enumerate(drawn(package, name, root), 1):
            out += as_units(f"{place}/{kind}{number}", texts)
        for number, text in enumerate(_comments(package, name) if name in slides else (), 1):
            out.append(Unit(f"{place}/comment{number}", text, ""))
        package.unread += count_embedded(root)
        for number, (_, part) in enumerate(used(package, name, root), 1):
            package.pictures.append(Picture(part, f"{place}/picture{number}", len(out), slide))
        if len(out) > MAX_UNITS:
            raise JobError("file_too_large", "This presentation has too much text to process.")
    if hidden:
        package.notices.add("hidden_content", places=list(hidden.values()))
    if covert:
        package.notices.add("hidden_content", count=covert)
    if struck:
        package.notices.add("struck_out", count=struck)
    around, more, adrift = _around_slides(package)
    out += around
    described += more
    # Also slides that the list of slides does not name, for example because the file is damaged.
    read_of, left = Read(out), adrift
    for name in package.parts:
        if name.endswith(".xml") and name.startswith(("ppt/slides/", "ppt/notesSlides/", "ppt/comments/", "ppt/diagrams/data")):
            root = package.xml(name)
            for shape in [s for s in root.iter(P + "sp") if _placeholder(s) == _NUMBER and _only_a_number(s)]:
                shape.getparent().remove(shape)
            left += read_of.without(passages(root))
    left += read_of.of_charts(package)
    if left:
        package.notices.add("text_not_read", count=left)
    if described:
        package.notices.add("descriptions_not_read", count=described)
    unclaimed(package, len(out))
    return out


def write(package: Package, translations: dict[str, str], language: str) -> None:
    for name, root, found in _stories(package):
        touched = False
        for locator, node in found:
            if locator in translations:
                _write(node, translations[locator], language)
                touched = True
        if touched:
            package.put(name, root)
