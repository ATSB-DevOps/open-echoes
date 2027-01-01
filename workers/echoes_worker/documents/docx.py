"""Word files: read paragraphs with their place, and write translations back without touching the layout."""

from __future__ import annotations

import re
from collections.abc import Iterator
from copy import deepcopy
from itertools import groupby

from lxml import etree

from ..errors import JobError
from .account import Read, passages, shown_parts, told_of_pictures
from .changes import HIDDEN, passage, unseen
from .drawings import as_units, drawn
from .guard import Package
from .markers import Marked, Piece, parts_around
from .ooxml import MAX_UNITS, Unit, format_key, local, natural, write_back
from .pictures import Picture, unclaimed, used

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"
Q = "{%s}" % W
_XML_SPACE = "{http://www.w3.org/XML/1998/namespace}space"
_FALLBACK = "{%s}Fallback" % MC
_IGNORED = {"lang", "noProof", "rPrChange", "webHidden"}
_FRONT = {"bookmarkStart", "commentRangeStart", "permStart", "moveFromRangeStart", "moveToRangeStart"}
_BACK = {"bookmarkEnd", "commentRangeEnd", "permEnd", "moveFromRangeEnd", "moveToRangeEnd"}
_SHOWN = {"tab": "\t", "br": "\n", "cr": "\n"}
_TICKS = {"FC": "✓", "FB": "✗", "FE": "☑", "FD": "☒", "A8": "☐", "6F": "☐", "78": "☒"}  # boxes and ticks on paper forms
_WRAPPERS = {"hyperlink", "ins", "smartTag", "sdt", "customXml", "dir", "bdo", "moveTo"}


# Finding paragraphs -------------------------------------------------------------------------------------------------


def _blocks(node: etree._Element, prefix: str) -> Iterator[tuple[str, etree._Element]]:
    paragraphs = tables = 0

    def walk(parent: etree._Element) -> Iterator[tuple[str, etree._Element]]:
        nonlocal paragraphs, tables
        for child in parent:
            name = local(child)
            if name == "p":
                paragraphs += 1
                here = f"{prefix}/p{paragraphs}"
                yield here, child
                for number, box in enumerate(_boxes(child), 1):
                    yield from _blocks(box, f"{here}/box{number}")
            elif name == "tbl":
                tables += 1
                yield from _table(child, f"{prefix}/t{tables}")
            elif name in ("sdt", "sdtContent", "customXml", "ins", "moveTo"):
                yield from walk(child)
            elif name == "AlternateContent":
                # The same content for new and for old programs. The second copy is handled when writing.
                chosen = _chosen(child)
                if chosen is not None:
                    yield from walk(chosen)

    yield from walk(node)


def _chosen(alternatives: etree._Element) -> etree._Element | None:
    """The version of the content that a current program shows."""
    choice = alternatives.find("{%s}Choice" % MC)
    return choice if choice is not None else alternatives.find(_FALLBACK)


def _table(table: etree._Element, prefix: str) -> Iterator[tuple[str, etree._Element]]:
    rows = [r for r in table.iter(Q + "tr") if _owner(r, "tbl") is table]
    for r, row in enumerate(rows, 1):
        cells = [c for c in row.iter(Q + "tc") if _owner(c, "tr") is row]
        for c, cell in enumerate(cells, 1):
            yield from _blocks(cell, f"{prefix}/r{r}/c{c}")


def _owner(node: etree._Element, name: str) -> etree._Element | None:
    return next(node.iterancestors(Q + name), None)


def _boxes(paragraph: etree._Element) -> list[etree._Element]:
    """Text boxes of this paragraph. The fallback copy for old programs is handled when writing."""
    out = []
    for box in paragraph.iter(Q + "txbxContent"):
        if _owner(box, "p") is paragraph and next(box.iterancestors(_FALLBACK), None) is None:
            out.append(box)
    return out


def _stories(package: Package) -> Iterator[tuple[str, str, etree._Element]]:
    """Part name, locator prefix and the element that holds the blocks."""

    def story(name: str) -> etree._Element:
        root = package.xml(name)
        _looks_from_styles(package, root)
        return root

    main = next((t for kind, t in package.rels("").values() if kind == "officeDocument"), "word/document.xml")
    body = story(main).find(Q + "body")
    if body is not None:
        yield main, "body", body
    for kind in ("header", "footer"):
        names = sorted((n for n in package.parts if re.fullmatch(rf"word/{kind}\d*\.xml", n)), key=natural)
        for number, name in enumerate(names, 1):
            yield name, f"{kind}{number}", story(name)
    for kind in ("footnotes", "endnotes"):
        name = f"word/{kind}.xml"
        if name in package.parts:
            yield name, kind, story(name)
    if "word/comments.xml" in package.parts:
        yield "word/comments.xml", "comment", story("word/comments.xml")


def _paragraphs(prefix: str, root: etree._Element) -> Iterator[tuple[str, etree._Element]]:
    if prefix == "comment":
        for number, note in enumerate(root.iter(Q + "comment"), 1):
            yield from _blocks(note, f"comment{number}")
        return
    if prefix not in ("footnotes", "endnotes"):
        yield from _blocks(root, prefix)
        return
    for number, note in enumerate(
        (n for n in root if n.get(Q + "type") in (None, "normal")),
        1,
    ):
        yield from _blocks(note, f"{prefix}/n{number}")


# One paragraph ------------------------------------------------------------------------------------------------------


def _split_run(run: etree._Element) -> list[etree._Element]:
    """Cut a run so that each part holds only text or exactly one other thing. Moves nodes, never copies them."""
    props = run.find(Q + "rPr")
    out: list[etree._Element] = []
    text: etree._Element | None = None

    def fresh() -> etree._Element:
        new = etree.Element(Q + "r", nsmap=run.nsmap)
        if props is not None:
            new.append(deepcopy(props))
        out.append(new)
        return new

    for child in list(run):
        name = local(child)
        if name in ("rPr", "lastRenderedPageBreak", "softHyphen") or not name:
            continue
        if name in ("t", "noBreakHyphen"):
            words = (child.text or "") if name == "t" else chr(0x2011)
            if text is None:
                text = etree.SubElement(fresh(), Q + "t")
                text.set(_XML_SPACE, "preserve")
            text.text = (text.text or "") + words
        else:
            text = None
            fresh().append(child)
    return out


def _on(props: etree._Element | None, *names: str) -> bool:
    """Whether one of these formats is switched on."""
    found = [props.find(Q + name) for name in names] if props is not None else []
    return any(node is not None and (node.get(Q + "val") or "1").lower() not in ("0", "false", "off", "none") for node in found)


def _look(run: etree._Element | None) -> str:
    """ "hidden" or "struck" for a run that is shown like that. Hidden wins: nobody sees that it is struck out."""
    props = run.find(Q + "rPr") if run is not None else None
    return "hidden" if _on(props, "vanish") else "struck" if _on(props, "strike", "dstrike") else ""


_BEFORE_LOOKS = ("rStyle", "rFonts", "b", "bCs", "i", "iCs", "caps", "smallCaps")  # Word wants the formats in this order


def _looks_from_styles(package: Package, root: etree._Element) -> None:
    """Say on each run itself what only its style says: struck out or hidden."""
    if "word/styles.xml" not in package.parts:
        return
    styles = {s.get(Q + "styleId") or "": s for s in package.xml("word/styles.xml").iter(Q + "style")}
    formats = ("vanish", "strike", "dstrike")
    known: dict[str, set[str]] = {}

    def look(name: str) -> set[str]:
        if name not in known:
            chain: list[etree._Element] = []
            at = name
            while at in styles and len(chain) < 20 and styles[at] not in chain:
                chain.append(styles[at])
                based = styles[at].find(Q + "basedOn")
                at = (based.get(Q + "val") or "") if based is not None else ""
            known[name] = set()
            for what in formats:
                said = [p for s in chain if (p := s.find(Q + "rPr")) is not None and p.find(Q + what) is not None]
                if said and _on(said[0], what):
                    known[name].add(what)
        return known[name]

    if not any(look(name) for name in list(styles)):
        return
    for run in root.iter(Q + "r"):
        props = run.find(Q + "rPr")
        own = props.find(Q + "rStyle") if props is not None else None
        above = next(run.iterancestors(Q + "p"), None)
        style = above.find(f"{Q}pPr/{Q}pStyle") if above is not None else None
        wanted = {what for node in (own, style) if node is not None for what in look(node.get(Q + "val") or "")}
        for what in wanted:
            if props is None:
                props = etree.Element(Q + "rPr")
                run.insert(0, props)
            if props.find(Q + what) is None:
                behind = next((n for n in props if local(n) not in _BEFORE_LOOKS), None)
                node = etree.Element(Q + what)
                props.append(node) if behind is None else behind.addprevious(node)


def _words(node: etree._Element, *, all_of_it: bool = False) -> list[etree._Element]:
    """Text nodes that belong to this node itself, not to a text box inside it, and that are neither struck out nor hidden."""
    skip = ("txbxContent", "Fallback") if all_of_it else ("txbxContent", "del", "moveFrom")
    found = [t for t in node.iter(Q + "t") if not any(local(a) in skip for a in _up_to(t, node))]
    return found if all_of_it else [t for t in found if not _look(t.getparent())]


def _odd_runs(node: etree._Element, look: str) -> list[str]:
    """The texts of a paragraph that are struck out, or hidden, those in a row as one."""
    texts = [(_look(t.getparent()) == look, t.text or "") for t in _words(node, all_of_it=True)]
    rows = groupby((one for one in texts if one[1]), key=lambda one: one[0])
    return [text for odd, row in rows if odd and (text := "".join(t for _, t in row)).strip()]


def _hidden_row(node: etree._Element) -> bool:
    return any(_on(row.find(Q + "trPr"), "hidden") for row in node.iterancestors(Q + "tr"))


def formula(node: etree._Element) -> str:
    """An equation on one line: a fraction as a/b, powers as a^b."""
    name = local(node)
    if name == "t":
        return node.text or ""
    if name.endswith("Pr"):
        return ""
    if name not in ("f", "sSup", "sSub", "sSubSup", "rad"):
        return "".join(formula(c) for c in node)
    inside = {local(c): formula(c) for c in node}
    if name == "f":
        return f"{_group(inside.get('num', ''))}/{_group(inside.get('den', ''))}"
    if name == "rad":
        return f"√({inside.get('e', '')})"
    low, high = inside.get("sub"), inside.get("sup")
    return inside.get("e", "") + (f"_{_group(low)}" if low else "") + (f"^{_group(high)}" if high else "")


def _group(text: str) -> str:
    return text if len(text) < 2 or text.isalnum() else f"({text})"


def _up_to(node: etree._Element, stop: etree._Element) -> Iterator[etree._Element]:
    for above in node.iterancestors():
        if above is stop:
            return
        yield above


class Paragraph:
    def __init__(self, node: etree._Element):
        self.node = node
        self.front: list[etree._Element] = []
        self.back: list[etree._Element] = []
        for run in node.findall(Q + "r"):
            for new in _split_run(run):
                run.addprevious(new)
            node.remove(run)
        self.marked = Marked(self._pieces())

    def _pieces(self) -> list[Piece]:
        out: list[Piece] = []
        children = [c for c in self.node if local(c) != "pPr"]
        i = 0
        while i < len(children):
            child = children[i]
            name = local(child)
            if name in _FRONT:
                self.front.append(child)
            elif name in _BACK:
                self.back.append(child)
            elif name in ("proofErr", ""):
                self.node.remove(child)
            elif name == "r":
                mark = child.find(Q + "fldChar")
                if mark is not None and mark.get(Q + "fldCharType") == "begin":
                    end = self._field_end(children, i)
                    if end is not None:
                        out.append(self._field(children[i : end + 1]))
                        i = end + 1
                        continue
                if mark is not None or child.find(Q + "instrText") is not None:
                    # Part of a field that runs over several paragraphs, such as a table of contents.
                    ends = mark is not None and mark.get(Q + "fldCharType") == "end"
                    (self.back if ends else self.front).append(child)
                else:
                    out.append(self._run(child))
            elif name in _WRAPPERS and any((t.text or "").strip() for t in _words(child)):
                text = "".join(t.text or "" for t in _words(child))
                out.append(Piece(text, key=f"wrap{len(out)}", parts=[child], joinable=False))
            else:
                shown = ""
                if name in ("oMath", "oMathPara"):
                    shown = formula(child)
                elif name == "AlternateContent":
                    chosen = _chosen(child)
                    shown = "".join(t.text or "" for t in _words(chosen)) if chosen is not None else ""
                elif name == "fldSimple" or name in _WRAPPERS:
                    shown = "".join(t.text or "" for t in _words(child))
                out.append(Piece(None, parts=[child], shown=shown))
            i += 1
        return out

    @staticmethod
    def _run(run: etree._Element) -> Piece:
        text = run.find(Q + "t")
        if text is not None and _look(run):
            return Piece(None, parts=[run])  # stays where it is, and is not translated
        if text is not None:
            props = run.find(Q + "rPr")
            place = props.find(Q + "vertAlign") if props is not None else None
            raised = place is not None and place.get(Q + "val") == "superscript"
            return Piece(text.text or "", key=format_key(props, _IGNORED), parts=[run], raised=raised)
        inner = next((c for c in run if local(c) != "rPr"), None)
        if inner is not None and local(inner) == "sym":
            code = (inner.get(Q + "char") or "").upper()[-2:]
            ticks = (inner.get(Q + "font") or "").lower().startswith("wingdings")
            return Piece(None, parts=[run], shown=_TICKS.get(code, "□") if ticks else "□")
        if inner is not None and local(inner) == "ruby":  # small letters above a word that say how it is spoken
            both = ["".join(t.text or "" for p in inner.iter(Q + kind) for t in p.iter(Q + "t")) for kind in ("rubyBase", "rt")]
            return Piece(None, parts=[run], shown=f"{both[0]} ({both[1]})")
        return Piece(None, parts=[run], shown=_SHOWN.get(local(inner), "") if inner is not None else "")

    @staticmethod
    def _field_end(children: list[etree._Element], start: int) -> int | None:
        depth = 0
        for i in range(start, len(children)):
            for mark in children[i].iter(Q + "fldChar"):
                kind = mark.get(Q + "fldCharType")
                depth += (kind == "begin") - (kind == "end")
                if depth == 0:
                    return i
        return None

    @staticmethod
    def _field(parts: list[etree._Element]) -> Piece:
        code = "".join(t.text or "" for p in parts for t in p.iter(Q + "instrText")).strip().upper()
        text = "".join(t.text or "" for p in parts for t in _words(p))
        if code.startswith(("FORMCHECKBOX", "FORMDROPDOWN")):
            return Piece(None, parts=parts, shown=_old_field(parts) or text)
        if code.startswith("HYPERLINK") and text.strip():
            return Piece(text, key=f"field{id(parts)}", parts=parts, joinable=False)
        return Piece(None, parts=parts, shown=text)

    def write(self, translated: str, language: str) -> None:
        def new_run(piece: Piece, text: str) -> etree._Element:
            source = piece.parts[0]
            nodes = _words(source)
            run = nodes[0].getparent() if nodes else source
            copy = etree.Element(Q + "r", nsmap=run.nsmap)
            props = run.find(Q + "rPr")
            if props is not None:
                copy.append(deepcopy(props))
            node = etree.SubElement(copy, Q + "t")
            node.text = text
            node.set(_XML_SPACE, "preserve")
            _language(copy, language)
            return copy

        def set_text(piece: Piece, text: str) -> None:
            groups, fixed = _around_fields(piece.parts)
            texts = parts_around(text, fixed) if fixed else [text]
            if texts is None:
                texts = [text] + [""] * len(fixed)
            for number, nodes in enumerate(groups):
                if not nodes and number + 1 < len(texts):
                    texts[number + 1] = texts[number] + texts[number + 1]
                for n, node in enumerate(nodes):
                    node.text = texts[number] if n == 0 else ""
                    node.set(_XML_SPACE, "preserve")
                    run = node.getparent()
                    if run is not None and local(run) == "r":
                        _language(run, language)

        if language in RIGHT_TO_LEFT:
            rtl_paragraph(self.node)
        at = 1 if len(self.node) and local(self.node[0]) == "pPr" else 0
        write_back(
            self.node,
            self.marked,
            translated,
            at=at,
            new_run=new_run,
            set_text=set_text,
            front=self.front,
            back=self.back,
        )


def _old_field(parts: list[etree._Element]) -> str:
    """What a tick box or a list of an older form shows. It stands in the settings of the field and nowhere in the text."""
    for one in (n for p in parts for n in p.iter(Q + "checkBox", Q + "ddList")):
        said = {local(c): c.get(Q + "val") for c in one if local(c) != "listEntry"}
        if local(one) == "checkBox":
            state = said["checked"] or "1" if "checked" in said else said["default"] or "1" if "default" in said else "0"
            return "☐" if state.lower() in ("0", "false", "off") else "☑"
        entries = [c.get(Q + "val") or "" for c in one.findall(Q + "listEntry")]
        at = said.get("result") or said.get("default") or "0"
        return entries[int(at)] if at.isdigit() and int(at) < len(entries) else ""
    return ""


def _around_fields(parts: list[etree._Element]) -> tuple[list[list[etree._Element]], list[str]]:
    """Text nodes before, between and behind the page numbers and dates inside a link or a tracked change, and what those show.
    Word works them out itself, so their text is not touched."""
    groups: list[list[etree._Element]] = [[]]
    fixed: list[str] = []
    codes: list[str] = []
    words = [t for p in parts for t in _words(p)]
    own = {id(t) for t in words}
    inside = False
    for node in (n for p in parts for n in p.iter(etree.Element)):
        name = local(node)
        if name == "fldChar":
            kind = node.get(Q + "fldCharType")
            if kind == "begin":
                codes.append("")
            elif kind == "end" and codes:
                codes.pop()
        elif name == "instrText" and codes:
            codes[-1] += node.text or ""
        elif id(node) in own:
            simple = next((a.get(Q + "instr") or "" for a in node.iterancestors(Q + "fldSimple")), "HYPERLINK")
            now = any(not c.strip().upper().startswith("HYPERLINK") for c in [*codes, simple])
            if now and not inside:
                fixed.append("")
                groups.append([])
            if now:
                fixed[-1] += node.text or ""
            else:
                groups[-1].append(node)
            inside = now
    return groups, fixed


def _language(run: etree._Element, language: str) -> None:
    props = run.find(Q + "rPr")
    if props is None:
        props = etree.Element(Q + "rPr")
        run.insert(0, props)
    tag = props.find(Q + "lang")
    if tag is None:
        tag = etree.Element(Q + "lang")
        after = [c for c in props if local(c) in ("eastAsianLayout", "specVanish", "oMath", "rPrChange")]
        if after:
            after[0].addprevious(tag)
        else:
            props.append(tag)
    tag.attrib.clear()
    kind = language_slot(language)
    tag.set(Q + kind, TAGS.get(language, language))
    if language in RIGHT_TO_LEFT:
        rtl_run(props)


RIGHT_TO_LEFT = ("ar", "ur")
_BEFORE_BIDI = (
    "pStyle", "keepNext", "keepLines", "pageBreakBefore", "framePr", "widowControl", "numPr", "suppressLineNumbers", "pBdr",
    "shd", "tabs", "suppressAutoHyphens", "kinsoku", "wordWrap", "overflowPunct", "topLinePunct", "autoSpaceDE", "autoSpaceDN",
)  # fmt: skip
_AFTER_RTL = ("cs", "em", "lang", "eastAsianLayout", "specVanish", "oMath", "rPrChange")


def rtl_paragraph(node: etree._Element) -> None:
    """Word mirrors the alignment of such a paragraph by itself: "right" would put the text on the left."""
    props = node.find(Q + "pPr")
    if props is None:
        props = etree.Element(Q + "pPr")
        node.insert(0, props)
    tag = props.find(Q + "bidi")
    if tag is None:
        tag = etree.Element(Q + "bidi")
        props.insert(sum(local(c) in _BEFORE_BIDI for c in props), tag)
    tag.set(Q + "val", "1")


def rtl_run(props: etree._Element) -> None:
    """Without the mark Word sets the full stop at the wrong end. With it, size and weight come from the names in Cs."""
    for name in ("b", "i", "sz"):
        plain = props.find(Q + name)
        if plain is not None and props.find(Q + name + "Cs") is None:
            twin = etree.Element(Q + name + "Cs")
            twin.attrib.update(plain.attrib)
            plain.addnext(twin)
    if props.find(Q + "rtl") is None:
        tag = etree.Element(Q + "rtl")
        props.insert(sum(local(c) not in _AFTER_RTL for c in props), tag)


def language_slot(language: str) -> str:
    if language in ("zh", "zh-Hant", "yue", "ja", "ko"):
        return "eastAsia"
    return "bidi" if language in ("ta", "ar", "ur", "hi", "th", "fa", "bn", "ne", "my") else "val"


TAGS = {
    "tl": "fil-PH", "ur": "ur-PK", "yue": "zh-HK", "bn": "bn-BD", "ne": "ne-NP", "my": "my-MM",
    "zh-Hant": "zh-TW",
    "fr": "fr-FR",
    "de": "de-DE",
    "es": "es-ES",
    "pt": "pt-PT",
    "it": "it-IT",
    "nl": "nl-NL",
    "ru": "ru-RU",
    "uk": "uk-UA",
    "pl": "pl-PL",
    "cs": "cs-CZ",
    "ro": "ro-RO",
    "hu": "hu-HU",
    "el": "el-GR",
    "tr": "tr-TR",
    "sv": "sv-SE",
    "da": "da-DK",
    "no": "nb-NO",
    "fi": "fi-FI",
    "fil": "fil-PH",

    "en": "en-GB", "ms": "ms-MY", "zh": "zh-CN", "ta": "ta-IN", "id": "id-ID", "hi": "hi-IN", "ar": "ar-SA", "th": "th-TH",
    "ja": "ja-JP", "ko": "ko-KR", "vi": "vi-VN",
}  # fmt: skip


# Tracked changes ----------------------------------------------------------------------------------------------------

_CHANGES = {"ins", "del", "moveFrom", "moveTo"}


def _own_changes(node: etree._Element) -> list[etree._Element]:
    """Insertions and deletions in a paragraph itself, not in a text box inside it. Marks on the paragraph sign hold no text."""
    return [
        change
        for change in node.iter(etree.Element)
        if local(change) in _CHANGES
        and not any(local(a) in ("txbxContent", "Fallback", "rPr", "trPr") for a in _up_to(change, node))
        and any((t.text or "").strip() for t in change.iter(Q + "t", Q + "delText"))
    ]


def _before(node: etree._Element) -> etree._Element:
    """The paragraph as it was before the tracked changes, and before anything was struck out."""
    copy = deepcopy(node)
    for props in copy.iter(Q + "rPr"):
        for mark in props.findall(Q + "strike") + props.findall(Q + "dstrike"):
            props.remove(mark)
    changes = [c for c in copy.iter(etree.Element) if local(c) in _CHANGES]
    for change in changes:
        parent = change.getparent()
        if parent is None:
            continue
        if local(change) in ("del", "moveFrom"):
            for text in change.iter(Q + "delText", Q + "delInstrText"):
                text.tag = Q + ("t" if local(text) == "delText" else "instrText")
            for child in list(change):
                change.addprevious(child)
        parent.remove(change)
    return copy


def _inserted(node: etree._Element) -> bool:
    """A paragraph that stands in an insertion as a whole."""
    return any(local(a) in ("ins", "moveTo") for a in node.iterancestors())


def _cell(node: etree._Element) -> str:
    """ "ins" or "del" for a paragraph in a cell of a table that was put in or taken out with the changes tracked. Word may say
    so on the cell or on its row, without a mark on the text."""
    for above in node.iterancestors(Q + "tc", Q + "tr"):
        props = above.find(Q + ("tcPr" if local(above) == "tc" else "trPr"))
        for mark in props if props is not None else ():
            if local(mark) in ("cellIns", "cellDel", "ins", "del"):
                return "del" if local(mark) in ("cellDel", "del") else "ins"
    return ""


def _with_changes(locator: str, node: etree._Element, now: Marked, whole: str) -> list[Unit]:
    """A paragraph with tracked changes: its text as it is now, and with it what stood there before.
    `whole` says that all of it was put in or taken out."""
    earlier = "" if whole == "ins" else Paragraph(_before(node)).marked.plain
    return passage(locator, "" if whole == "del" else now.plain, now.text, now, earlier)


# Operations ---------------------------------------------------------------------------------------------------------


def _unread(root: etree._Element, read_nodes: set[int]) -> int:
    """How many pieces of content sit where this reader does not look: documents put inside this one, equations inside a
    link or a tracked change, and paragraphs in structures that are not known here."""
    count = 0
    for node in root.iter(etree.Element):
        name = local(node)
        if name in ("altChunk", "OLEObject", "subDoc"):
            count += 1
        elif name == "oMath":
            holder = next((local(a) for a in node.iterancestors() if local(a) != "oMathPara"), "")
            count += holder in _WRAPPERS and not _shown_elsewhere(node)
        elif name == "p" and node.tag == Q + "p" and id(node) not in read_nodes and not _shown_elsewhere(node):
            count += any((t.text or "").strip() for t in _words(node))
    return count


def _shown_elsewhere(node: etree._Element) -> bool:
    """Deleted text, the copy for old programs, and the lines that separate footnotes."""
    for above in node.iterancestors():
        name = local(above)
        if name in ("Fallback", "del", "moveFrom") or (
            name in ("footnote", "endnote") and above.get(Q + "type") not in (None, "normal")
        ):
            return True
    return False


def read(package: Package) -> list[Unit]:
    out: list[Unit] = []
    skipped = tracked = crossed = hidden = lists = left = described = 0
    cells: set[etree._Element] = set()
    for name, prefix, root in _stories(package):
        found = list(_paragraphs(prefix, root))
        skipped += _unread(root, {id(node) for _, node in found})
        shown: dict[int, list[str | None]] = {}
        drawings: dict[int, list[tuple[str, list[str]]]] = {}
        known = {id(node) for _, node in found}

        def holder(node: etree._Element, known: set[int] = known) -> int:
            return next((id(a) for a in node.iterancestors(Q + "p") if id(a) in known), 0)

        for node, part in used(package, name, root):
            if not _shown_elsewhere(node):
                shown.setdefault(holder(node), []).append(part)
        for node, kind, texts in drawn(package, name, root):
            drawings.setdefault(holder(node), []).append((kind, texts))
        for node in root.iter("{urn:schemas-microsoft-com:vml}textpath"):  # words as a drawing, such as DRAFT across the page
            if (node.get("string") or "").strip() and not _shown_elsewhere(node):
                drawings.setdefault(holder(node), []).append(("drawing", [node.get("string") or ""]))
        numbered, worded = _automatic(package, [node for _, node in found])
        lists, left = lists + numbered, left + worded
        described += told_of_pictures(root)
        framed = prefix.startswith(("header", "footer"))
        for locator, node in [*found, (prefix, None)]:
            key = id(node) if node is not None else 0
            changes = _own_changes(node) if node is not None else []
            filled = node is not None and any((t.text or "").strip() for t in _words(node))
            cell = _cell(node) if node is not None and filled else ""
            inserted = node is not None and filled and (_inserted(node) or cell == "ins")
            tracked += len(changes) + (inserted and not cell)
            crossing = _odd_runs(node, "struck") if node is not None else []
            covert = _odd_runs(node, "hidden") if node is not None else []
            crossed, hidden = crossed + len(crossing), hidden + len(covert)
            holding = next(node.iterancestors(Q + "tc"), None) if cell and not changes and node is not None else None
            if holding is not None and holding not in cells:
                cells.add(holding)
                tracked += 1
            # Reading a paragraph rearranges its runs.
            before = deepcopy(node) if changes or inserted or cell or crossing else None
            marked = Paragraph(node).marked if node is not None else None
            if marked and before is not None:
                out += _with_changes(locator, before, marked, "ins" if inserted else cell)
            elif marked and marked.plain:
                out += passage(locator, marked.plain, "" if prefix == "comment" else marked.text, marked)
            if node is not None and marked and marked.plain and _hidden_row(node):
                out[-1].flags.append(HIDDEN)
                hidden += 1
            out += unseen(locator, covert)
            for n, (kind, texts) in enumerate(drawings.get(key, []), 1):
                out += as_units(f"{locator}/{kind}{n}", texts)
            for n, part in enumerate(shown.get(key, []), 1):
                package.pictures.append(Picture(part, f"{locator}/picture{n}", len(out), framed=framed))
        if len(out) > MAX_UNITS:
            raise JobError("file_too_large", "This document has too many paragraphs to process.")
    if tracked:
        package.notices.add("tracked_changes", count=tracked)
    if crossed:
        package.notices.add("struck_out", count=crossed)
    if hidden:
        package.notices.add("hidden_content", count=hidden)
    read_of = Read(out)
    for name in shown_parts(package.parts):
        left += read_of.without(passages(package.xml(name)))
    left += read_of.of_charts(package)
    if left:
        package.notices.add("text_not_read", count=left)
    if described:
        package.notices.add("descriptions_not_read", count=described)
    if lists:
        package.notices.add("list_numbers_not_read", count=lists)
    package.unread = skipped
    unclaimed(package, len(out))
    return out


def _automatic(package: Package, paragraphs: list[etree._Element]) -> tuple[int, int]:
    """How many paragraphs get a number from Word itself, and how many of them get words with it, such as "Exhibit A"."""
    if "word/numbering.xml" not in package.parts:
        return 0, 0
    root = package.xml("word/numbering.xml")
    forms = {n.get(Q + "abstractNumId"): n for n in root.findall(Q + "abstractNum")}
    lists = {}
    for one in root.findall(Q + "num"):
        link = one.find(Q + "abstractNumId")
        lists[one.get(Q + "numId")] = forms.get(link.get(Q + "val")) if link is not None else None
    styles: dict[str, etree._Element] = {}
    if "word/styles.xml" in package.parts:
        styles = {s.get(Q + "styleId") or "": s for s in package.xml("word/styles.xml").iter(Q + "style")}

    def of(props: etree._Element | None, name: str) -> str | None:
        node = props.find(f"{Q}numPr/{Q}{name}") if props is not None else None
        return node.get(Q + "val") if node is not None else None

    numbered = worded = 0
    for node in paragraphs:
        if not any((t.text or "").strip() for t in _words(node)):
            continue
        props = node.find(Q + "pPr")
        number, level = of(props, "numId"), of(props, "ilvl")
        style = props.find(Q + "pStyle") if props is not None else None
        at = style.get(Q + "val") if style is not None else None
        for _ in range(20):
            if number is not None or at not in styles:
                break
            number, level = of(styles[at].find(Q + "pPr"), "numId"), level or of(styles[at].find(Q + "pPr"), "ilvl")
            based = styles[at].find(Q + "basedOn")
            at = based.get(Q + "val") if based is not None else None
        form = lists.get(number)
        steps = form.findall(Q + "lvl") if form is not None else []
        one = next((x for x in steps if x.get(Q + "ilvl") == (level or "0")), None)
        if one is None:
            continue
        kind, text = one.find(Q + "numFmt"), one.find(Q + "lvlText")
        bullet = kind is not None and kind.get(Q + "val") in ("bullet", "none")
        told = re.sub(r"%\d", "", text.get(Q + "val") or "") if text is not None else ""
        worded += any(map(str.isalnum, told)) and not (bullet and len(told) == 1)
        numbered += not bullet
    return numbered, worded


def write(package: Package, translations: dict[str, str], language: str) -> None:
    for name, prefix, root in _stories(package):
        found = list(_paragraphs(prefix, root))
        by_text: dict[str, str] = {}
        touched = False
        for locator, node in found:
            if locator not in translations:
                continue
            paragraph = Paragraph(node)
            by_text[paragraph.marked.plain] = translations[locator]
            paragraph.write(translations[locator], language)
            touched = True
        # Old programs show a second copy of each text box. It must say the same.
        for fallback in root.iter(_FALLBACK):
            for node in fallback.iter(Q + "p"):
                paragraph = Paragraph(node)
                if paragraph.marked.plain in by_text:
                    paragraph.write(by_text[paragraph.marked.plain], language)
        if touched:
            package.put(name, root.getroottree().getroot())
