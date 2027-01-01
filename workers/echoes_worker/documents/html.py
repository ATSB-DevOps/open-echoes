"""HTML files and web pages. Nothing is fetched and no script survives."""

from __future__ import annotations

import base64
import contextlib
import re
from collections import Counter
from collections.abc import Iterator
from urllib.parse import unquote_to_bytes

import lxml.html
from lxml import etree

from ..errors import JobError
from ..notices import Notices
from ..speech.held import Held
from ..speech.words import units
from .account import Read
from .changes import COMPARE, HIDDEN, clean, now_and_before, passage, struck, unseen, versions
from .looks import FIELDS, SCRIPTED, Looks, backs, beside, chosen, filled, visible
from .looks import unseen as unseen_text
from .markers import Marked, Piece, marks_off
from .ooxml import MAX_UNITS, Unit
from .pictures import LEAST_SIDE, Picture, Shown
from .textfiles import decode

_INSIDE = {"iframe", "frame", "object", "embed", "applet", "portal"}  # other pages and programs
_DROP = {"script", "base", *_INSIDE}
_PLAYED = {"canvas", "video", "audio"}
_UNSEEN = {"style", "head", "datalist", *_PLAYED}
_ONLY_SOMETIMES = {"noscript", "template"}
_FIXED = {"code", "pre", "kbd", "samp", "svg", "math", "textarea", "select"}  # read, but never translated
_INLINE = {
    "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "br", "cite", "code", "data", "del", "dfn", "em", "font", "i",
    "img", "input", "ins", "kbd", "label", "mark", "q", "ruby", "s", "samp", "small", "span", "strike", "strong", "sub",
    "sup", "time", "tt", "u", "var", "wbr", "button", "svg", "math",
}  # fmt: skip
_FRONT = 10_000
TOO_COMPLEX = "The file is too large or too complex to process safely."
_NOISE = {"nav", "header", "footer", "aside", "form"}
_KEEP_WHOLE = {"code", "kbd", "samp", "svg", "math", "var"}


def load(data: bytes, notices: Notices | None = None) -> tuple[etree._Element, str | None]:
    """The page, and the name of its character set when that had to be guessed."""
    text, guessed = decode(data)
    declared = re.search(rb"charset=[\"']?([\w-]+)", data[:4096], re.I)
    if declared and not data.startswith((b"\xef\xbb\xbf", b"\xff\xfe", b"\xfe\xff")):
        try:
            data.decode("utf-8")
        except UnicodeDecodeError:
            name = declared[1].decode("ascii")
            with contextlib.suppress(LookupError):
                text = data.decode(name, "replace")
                guessed = name if chr(0xFFFD) in text else None
    text = re.sub(r"^\s*<\?xml[^>]*\?>", "", text)
    front = re.sub(r"<!DOCTYPE[^>\[]*(\[[^\]]*\])?[^>]*>", "", text[:_FRONT], count=1, flags=re.I)  # not in all of a long file
    text = front + text[_FRONT:]
    if not text.strip():
        raise JobError("file_empty", "This page is empty.")
    # Without huge_tree the parser leaves out, without a word, everything that comes after 255 elements inside one another.
    parser = lxml.html.HTMLParser(no_network=True, huge_tree=True, remove_comments=True, remove_pis=True)
    try:
        root = lxml.html.document_fromstring(text, parser=parser)
    except (etree.ParserError, etree.XMLSyntaxError, ValueError):
        raise JobError("file_damaged", "This page could not be read.") from None
    if any(entry.level == etree.ErrorLevels.FATAL for entry in parser.error_log):
        raise JobError("file_too_complex", TOO_COMPLEX)
    if notices is not None:
        swallowed = sum(bool(re.search(r"</?body\b", n.text or "", re.I)) for n in root.iter("script"))
        lists = list(root.iter("select", "optgroup"))
        between = sum(bool((text or "").strip()) for n in lists for text in (n.text, *(child.tail for child in n)))
        between += sum(next(o.iterancestors("select", "datalist"), None) is None for o in root.iter("option"))
        others = sum(child.tag not in ("option", "optgroup", "hr") for n in lists for child in n)
        if torn := swallowed + between + others + _torn(text):
            notices.add("text_not_read", count=torn)
    inside = _embedded(root)
    if inside and notices is not None:
        notices.add("embedded_content_skipped", count=inside)
    _clean(root)
    return root, guessed


_RAW = re.compile(r"<!--|<(script|style|title|textarea|xmp)(?![\w-])", re.I)
_ENDS = re.compile(  # words that a damaged tag took in
    r"""</[a-z][\w:.-]*+(?!\s*+>)|<[a-z][\w:.-]*+(?:(?![\s/>])|(?:=\s*+"[^"]*+"|=\s*+'[^']*+'|[^<>])*+<)""", re.I
)
_LEFT_OPEN = re.compile(  # a value without its closing quote took in the tags up to the next one
    r"""<[a-z][\w:.-]*+(?:=\s*+"[^"<]*+"|=\s*+'[^'<]*+'|=\s*+"[^"]*+"(?=[\s/>])|=\s*+'[^']*+'(?=[\s/>])|=(?!\s*+["'])|[^<>"'=])*+"""
    r"""=\s*+(?:"[^"<]*+<[^"]*+"|'[^'<]*+<[^']*+')(?![\s/>])""",
    re.I,
)
_CLOSED = re.compile(r"<(/?)(select|iframe|object|noscript|template)(?![\w-])", re.I)


def _torn(text: str) -> int:
    """Tags that are damaged or never closed, so that the words behind them are lost here and in some browsers."""
    kept, at = [], 0
    while found := _RAW.search(text, at):
        kept.append(text[at : found.start()])
        end = re.compile("-->" if not found[1] else f"</{found[1]}", re.I).search(text, found.end())
        if end is None:
            break
        at = end.end() if not found[1] else end.start()
    else:
        kept.append(text[at:])
    page = " ".join(kept)
    tags = Counter((name.lower(), end) for end, name in _CLOSED.findall(page))
    damaged = len(_ENDS.findall(page)) + len(_LEFT_OPEN.findall(page))
    return damaged + sum(abs(tags[name, ""] - tags[name, "/"]) for name in {name for name, _ in tags})


def _embedded(root: etree._Element) -> int:
    """Other pages, programs, films and drawings of a script inside the page."""
    count = 0
    for node in root.iter(*_INSIDE, *_PLAYED):
        if any(a.tag in _INSIDE or a.tag in _PLAYED for a in node.iterancestors()):
            continue
        shows = any((node.get(name) or "").strip() for name in ("src", "srcdoc", "data", "code", "archive"))
        count += shows or node.tag == "canvas" or len(node) > 0 or bool((node.text or "").strip())
    return count


def _clean(root: etree._Element) -> None:
    """Takes away what can run. That it was there is kept on the root, for it may have changed the page."""
    kinds = ((n.get("type") or "").lower() for n in root.iter("script"))
    acts = any("json" not in kind for kind in kinds) or next(root.iter(*_INSIDE), None) is not None
    acts = acts or any(name.lower().startswith("on") for n in root.iter(etree.Element) for name in n.attrib)
    for node in list(root.iter()):
        if not isinstance(node.tag, str):
            continue
        if node.tag in _DROP or (node.tag == "meta" and (node.get("http-equiv") or "").lower() == "refresh"):
            if node.getparent() is not None:
                node.drop_tree()
            continue
        if node.tag in _ONLY_SOMETIMES:  # words that a visitor does not see
            node.tag = "div"
            node.set("hidden", "")
        for name, value in list(node.attrib.items()):
            target = re.sub(r"[\s\x00-\x1f]", "", value).lower()
            if name.lower().startswith("on") or name.lower() == "srcdoc" or target.startswith(("javascript:", "vbscript:")):
                del node.attrib[name]
    if acts:
        root.set(SCRIPTED, "")


def _is_inline(node: etree._Element) -> bool:
    """A label with a field in it is a line of its own, as people see it. The caption of a button beside a field is no part of the
    answer."""
    if node.tag == "label" and any(map(filled, node.iter(*FIELDS))):
        return False
    if node.tag in ("select", "textarea"):
        return any(a.tag == "label" for a in node.iterancestors())
    if node.tag == "button":
        around = next((a for a in node.iterancestors() if a.tag not in _INLINE), None)
        return around is None or next(around.iter(*FIELDS), None) is None
    return node.tag in _INLINE and all(map(_is_inline, node))


def _words_of(node: etree._Element) -> str:
    """The text of an element without what its fields show."""
    out = [node.text or "" if node.tag not in FIELDS else ""]
    for child in node:
        out += [_words_of(child), child.tail or ""]
    return "".join(out)


def _kept(node: etree._Element) -> bool:
    return (node.get("translate") or "").strip().lower() == "no"


def _paragraphs(node: etree._Element, fixed: bool = False) -> Iterator[tuple[etree._Element, bool]]:
    """Elements that hold one paragraph of running text, and whether it must stay as it is in a translation. Loose text
    beside blocks is wrapped in a span first."""
    if node.tag in _UNSEEN:
        return
    fixed = fixed or node.tag in _FIXED or _kept(node)
    children = list(node)
    if node.tag in _FIXED or all(_is_inline(c) for c in children):
        words = _words_of(node).strip()
        if _as_it_is(node, visible(node)) if fixed else words:
            yield node, fixed
        elif not words and visible(node).strip():
            yield node, True  # only what somebody has filled in
        return
    run: list[etree._Element] = []
    text = node.text
    node.text = None

    def wrap(before: etree._Element | None) -> None:
        nonlocal text, run
        if (text or "").strip() or any(visible(c).strip() or (c.tail or "").strip() for c in run):
            span = etree.Element("span")
            span.text = text
            if before is None:
                node.append(span)
            else:
                before.addprevious(span)
            span.extend(run)
        text, run = None, []

    for child in children:
        if _is_inline(child):
            run.append(child)
            continue
        tail, child.tail = child.tail, None
        wrap(child)
        text = tail
    wrap(None)
    for child in list(node):
        yield from _paragraphs(child, fixed)


def _as_it_is(node: etree._Element, text: str) -> str:
    """The text of an element that is not translated. Lines matter in some of them."""
    if node.tag == "select":  # what was chosen, not everything that could have been
        return ", ".join(chosen(node))
    if node.tag in ("pre", "textarea"):
        return "\n".join(line.rstrip() for line in text.strip("\r\n").splitlines()).rstrip()
    return " ".join(text.split())


def _marked(node: etree._Element, looks: Looks, before: bool = False) -> Marked:
    """`before`: with the words that are struck out."""

    def tidy(text: str | None) -> str:
        return re.sub(r"[ \t\r\n\f]+", " ", text or "")

    pieces = [Piece(tidy(node.text), parts=[None])]
    for child in node:
        gone = child in looks.hidden or (child in looks.struck and not before)
        words = "" if gone else tidy(looks.text(child, struck=before))
        fields = "" if gone else tidy("".join(f" {shows} " for node in child.iter(*FIELDS) if (shows := filled(node))))
        if gone:
            pieces.append(Piece(None, parts=[child]))
        elif fields:  # what somebody filled in stays as it is, and with it the few words that one element has around it
            pieces.append(Piece(None, parts=[child], shown=fields if child.tag in FIELDS else words))
        elif words.strip() and child.tag not in _KEEP_WHOLE and not _kept(child):
            pieces.append(Piece(words, key=f"el{len(pieces)}", parts=[child], joinable=False, raised=child.tag == "sup"))
        else:
            pieces.append(Piece(None, parts=[child], shown="\n" if child.tag == "br" else words))
        if child.tail:
            pieces.append(Piece(tidy(child.tail), parts=[None]))
    return Marked([p for p in pieces if p.text != ""])


def _body(root: etree._Element) -> etree._Element:
    body = root.find("body")
    return root if body is None else body


def paragraphs(root: etree._Element) -> list[tuple[etree._Element, bool]]:
    found = list(_paragraphs(_body(root)))
    if len(found) > MAX_UNITS:
        raise JobError("file_too_large", "This page has too much text to process.")
    return found


def read(root: etree._Element, notices: Notices | None = None, *, content_only: bool = False) -> list[Unit]:
    out: list[Unit] = []
    found = paragraphs(root)
    looks = Looks(root)
    unsure: list[int] = []
    for number, (node, fixed) in enumerate(found, 1):
        if content_only and _beside_the_text(node):
            continue
        first = len(out)
        look, place = looks.of(node), f"p{number}"
        if look == "hidden":
            text = _as_it_is(node, unseen_text(node))
            out += [Unit(place, text, "", flags=[HIDDEN])] if text else []
            continue
        if fixed:  # no marked text: nothing to translate
            now, marked = _as_it_is(node, looks.text(node)), ""
            before = _as_it_is(node, looks.text(node, struck=True))
        else:
            one = _marked(node, looks)
            earlier = _marked(node, looks, before=True)
            now, marked, before = (re.sub(" {2,}", " ", text) for text in (one.plain, one.text, earlier.plain))
        if look == "struck":
            now = ""
        if now or before:
            out += passage(place, now, marked, None if fixed else one, before)
        out += unseen(place, looks.covert(node))
        if len(out) > first and looks.doubtful(node):
            unsure.append(number)
            for unit in out[first:]:
                unit.flags.append(COMPARE)
    if notices is not None:
        if looks.revised:
            notices.add("tracked_changes", count=looks.revised)
        if looks.formatted:
            notices.add("struck_out", count=looks.formatted)
        covert = sum(HIDDEN in unit.flags for unit in out)
        if covert:
            notices.add("hidden_content", count=covert)
        hidden = [n for n in root.iter("input") if (n.get("type") or "").strip().lower() == "hidden"]
        secret = sum(bool((n.get("value") or "").strip()) for n in hidden)
        if secret:
            notices.add("fields_not_shown", count=secret)
        if not content_only:
            if count := len(unsure) + looks.elsewhere or int(bool(looks.unsure)):
                notices.add("looks_not_decided", count=count, **({"paragraphs": unsure[:200]} if unsure else {}))
            _account(root, looks, out, notices)
    return out


def _texts(node: etree._Element) -> Iterator[list[str]]:
    """Every text of a page."""
    if node.tag in ("style", "title", "select", "datalist", *_PLAYED):
        return
    if (node.text or "").strip():
        yield [node.text or ""]
    for child in node:
        yield from _texts(child)
        if (child.tail or "").strip():
            yield [child.tail or ""]


_MARKUP = re.compile(r"</?(?:html|head|body|p|div|table|h\d|br|form|style|title)\b[^<>]*>", re.I)


def _account(root: etree._Element, looks: Looks, units: list[Unit], notices: Notices) -> None:
    """Names what can be seen on the page, or belongs to it, and was not read."""
    read = Read(units)
    left = read.without(_texts(root))
    # An element that was never closed swallows the page behind it, here and in a browser.
    left += sum(_MARKUP.search(node.text or "") is not None for node in root.iter("title", "style", "textarea"))
    if left:
        known = next((w["params"]["count"] for w in notices.list() if w["code"] == "text_not_read"), 0)
        notices.add("text_not_read", count=left + known)
    title = " ".join((root.findtext(".//title") or "").split())
    more = bool(title) and not any(title in unit.plain for unit in units)
    more += sum(bool((node.get("alt") or "").strip()) for node in root.iter("img", "area") if looks.of(node) != "hidden")
    more += sum(beside(node) for node in root.iter(*FIELDS, "meter", "progress") if looks.of(node) != "hidden")
    if more:
        notices.add("descriptions_not_read", count=more)
    numbered = sum(1 for one in root.iter("ol") for item in one if item.tag == "li" and looks.of(item) != "hidden")
    if numbered:
        notices.add("list_numbers_not_read", count=numbered)


def _beside_the_text(node: etree._Element) -> bool:
    return node.tag in _NOISE or any(a.tag in _NOISE for a in node.iterancestors())


_MOST_PICTURES = 2000
_NO_PICTURE = {"link", "meta", "script", "style"}
_DRAWN = ("path", "polygon", "polyline", "line", "circle", "ellipse", "rect")


def shown(root: etree._Element, units: list[Unit], inventory: bool = False) -> Shown:
    """The pictures of a page, each with its place. Those that the page only points to are named, never fetched."""
    ends: dict[str, int] = {}
    for n, unit in enumerate(units, 1):
        ends[unit.locator.partition("/")[0]] = n
    starts = {node: f"p{n}" for n, (node, _) in enumerate(paragraphs(root), 1)}
    looks = Looks(root)
    out = Shown([], {})
    place, at = "p0", 0
    linked: dict[str, Picture] = {}
    count: Counter[str] = Counter()
    for node in root.iter(etree.Element):
        if node in starts:
            place = starts[node]
            at = ends.get(place, at)
        if len(out.pictures) >= _MOST_PICTURES:
            break
        covert = looks.of(node) == "hidden"
        behind = backs(node)
        if node.tag in ("img", "image") or (node.tag == "input" and (node.get("type") or "").lower() == "image"):
            named = (v.strip() for k, v in node.attrib.items() if k in ("src", "href") or k.endswith(("}href", ":href")))
            other = (v.strip() for k, v in node.attrib.items() if k in ("srcset", "data-src", "data-srcset", "data-original"))
            source = next(filter(None, (*named, *other)), "")
            sizes = [int(v) for v in (node.get("width") or "", node.get("height") or "") if v.isdigit()]
            if not source.startswith("data:") and sizes and min(sizes) < LEAST_SIDE:
                out.tiny += 1
                continue  # a dot that counts visitors
        elif node.tag == "svg" and next(node.iter(*_DRAWN), None) is not None:
            source = f"svg{len(linked)}"  # nothing here can draw it
        elif node.tag not in _NO_PICTURE:  # a tag with a slip in its name, or one that a script of the page turns into a picture
            source = next((v for v in map(str.strip, node.attrib.values()) if v.startswith("data:image/")), "")
        for address in filter(None, dict.fromkeys((source, *behind))):
            if not address.startswith("data:"):
                if covert:
                    continue
                if address in linked:
                    if not inventory:
                        continue
                    count[place] += 1
                    prior = linked[address]
                    if prior.other_places is None:
                        prior.other_places = []
                    prior.other_places.append(f"{place}/picture{count[place]}")
                    continue
            name = address if inventory and node.tag == "svg" else None
            head, comma, body = address.partition(",")
            if address.startswith("data:") and comma and not covert:  # one that nobody sees is named, and not read
                name = f"picture{len(out.pictures) + 1}"  # its own, also when it cannot be unpacked
                data = unquote_to_bytes(body)
                with contextlib.suppress(ValueError):
                    out.parts[name] = base64.b64decode(b"".join(data.split()) + b"==") if head.endswith(";base64") else data
            count[place] += 1
            out.pictures.append(Picture(name, f"{place}/picture{count[place]}", at))
            if not address.startswith("data:"):
                linked[address] = out.pictures[-1]
    return out


def write(root: etree._Element, translations: dict[str, str], language: str, notice: str, target: str) -> None:
    found = paragraphs(root)
    looks = Looks(root)
    for number, (node, fixed) in enumerate(found, 1):
        translated = translations.get(f"p{number}")
        if translated is not None and not fixed and not looks.of(node):
            _write_one(node, translated, looks)
    root.set("lang", language)
    root.set("dir", "rtl" if language in ("ar", "ur") else "ltr")
    root.attrib.pop(SCRIPTED, None)
    head = root.find("head")
    if head is None:
        head = etree.Element("head")
        root.insert(0, head)
    for meta in head.findall("meta"):
        if meta.get("charset") or (meta.get("http-equiv") or "").lower() == "content-type":
            head.remove(meta)
    charset = etree.Element("meta")
    charset.set("charset", "utf-8")
    head.insert(0, charset)
    body = root.find("body")
    if notice and body is not None:
        said = etree.Element("p")
        small = etree.SubElement(said, "small")
        small.text = notice
        said.tail, body.text = body.text, None
        body.insert(0, said)
    html = lxml.html.tostring(root, encoding="unicode", doctype="<!DOCTYPE html>")
    with open(target, "w", encoding="utf-8") as fh:
        fh.write(html)


def _write_one(node: etree._Element, translated: str, looks: Looks) -> None:
    marked = _marked(node, looks)
    order: list[tuple[etree._Element | None, str]] = []
    tokens = marked.tokens(translated)
    for piece in marked.head:
        order += [(part, "") for part in piece.parts if part is not None]
    main_element = marked.main.parts[0] if marked.main is not None else None
    for token in tokens:
        element = main_element if token.piece is None else token.piece.parts[0]
        if element is None:
            order.append((None, token.text or ""))
            continue
        if token.text is not None:
            _set_words(element, token.text, looks)
        order.append((element, ""))
    for piece in marked.tail:
        order += [(part, "") for part in piece.parts if part is not None]
    for child in list(node):
        child.tail = None
        node.remove(child)
    node.text = None
    last: etree._Element | None = None
    for element, text in order:
        if element is not None:
            node.append(element)
            last = element
        elif last is None:
            node.text = (node.text or "") + text
        else:
            last.tail = (last.tail or "") + text


def _set_words(element: etree._Element, text: str, looks: Looks) -> None:
    """Put the words where the first words were, inside any nested tags, and empty the rest. Struck or hidden text stays."""
    done = False
    for node in element.iter():
        if any(a.tag in FIELDS for a in (node, *node.iterancestors())):
            continue
        if (node.text or "").strip() and not looks.of(node):
            node.text = "" if done else text
            done = True
        if node is not element and (node.tail or "").strip() and not looks.of(node.getparent()):
            node.tail = "" if done else text
            done = True


def _with_signs(root: etree._Element, notices: Notices) -> bool:
    """Put signs around what is struck out and take away what nobody sees, before another program picks out the main text.
    True when something was taken away."""
    for node in root.iter(etree.Element):
        node.text, node.tail = (clean(t) if t else t for t in (node.text, node.tail))
    looks = Looks(root)
    for node in list(root.iter(*FIELDS)):
        if (shows := filled(node)) and not looks.of(node):
            for child in list(node):
                node.remove(child)
            node.tag, node.text = "span", f" {shows} "
    for node in looks.outermost(looks.struck):
        if looks.of(node) != "hidden" and "".join(node.itertext()).strip():
            text = " ".join("".join(node.itertext()).split())
            for child in list(node):
                node.remove(child)
            node.tag, node.text = "span", struck(text)
            node.attrib.clear()
    if looks.revised:
        notices.add("tracked_changes", count=looks.revised)
    if looks.formatted:
        notices.add("struck_out", count=looks.formatted)
    gone = [n for n in looks.outermost(looks.hidden) if n.getparent() is not None]
    said = any("".join(n.itertext()).strip() for n in gone)
    for node in gone:
        node.drop_tree()
    return said


def _unsure(root: etree._Element) -> tuple[set[str], int]:
    """The words of a web page that a browser may show otherwise than they are read here, and how much can change all of it."""
    looks, out = Looks(root), set()
    for node in looks.unsure:
        if looks.of(node) == "hidden" or _beside_the_text(node):
            continue
        while node is not None and not (text := " ".join(visible(node).split())):
            node = node.getparent()  # a sign that is an element of its own
        if node is not None:
            out.add(text)
    return out, looks.elsewhere


def web_page(data: bytes, url: str, notices: Notices) -> tuple[str | None, list[Unit], str | None, bool]:
    """Title and main text of a web page, without menus and advertisements, the character set if it was guessed, and whether
    the page says anything else, such as readers' comments, a note at the side or words that a visitor does not see."""
    import trafilatura

    other = Notices()
    root, guessed = load(data, other)
    for node in root.iter("sup"):
        above, last = node.getparent(), node.getprevious()
        said = (last.tail or "".join(last.itertext())) if last is not None else above.text if above is not None else ""
        if marks_off(said or "", "".join(node.itertext())):
            node.text = "^" + (node.text or "").lstrip()
    unsure, elsewhere = _unsure(root)
    covert = _with_signs(root, notices)
    title = " ".join((root.findtext(".//title") or "").split()) or None
    texts: list[str] = []
    found = trafilatura.extract(
        lxml.html.tostring(root, encoding="unicode"),
        url=url or None,
        output_format="xml",
        include_comments=False,
        include_tables=True,
        include_images=False,
        include_links=False,
        favor_recall=True,
    )
    if found:
        tree = etree.fromstring(found.encode(), etree.XMLParser(resolve_entities=False, no_network=True))
        main = tree.find("main")
        holders = ("p", "item", "cell", "quote", "head", "code")
        for node in main.iter(*holders) if main is not None else ():
            if any(a.tag in holders for a in node.iterancestors()):
                continue
            words = " ".join("".join(node.itertext()).split())
            if words:
                texts.append(words)
    if sum(map(len, texts)) < 200:
        plain = [unit.plain for unit in read(root, content_only=True)]
        if sum(map(len, plain)) > sum(map(len, texts)):
            texts = plain
    kept = Held([clean(text) for text in texts])
    partly = covert or bool(other.list()) or next(root.iter("img", "svg"), None) is not None
    partly = partly or any(units(unit.plain) and not kept.take(clean(unit.plain)) for unit in read(root))
    out: list[Unit] = []
    for number, text in enumerate(texts, 1):
        now, before = now_and_before(text)
        out += versions(f"p{number}", now, "", before) if now != before else [Unit(f"p{number}", text, "")]
    known = [n for n, unit in enumerate(out, 1) if any(text in " ".join(unit.plain.split()) for text in unsure)]
    for number in known:
        out[number - 1].flags.append(COMPARE)
    if known or elsewhere:
        notices.add("looks_not_decided", count=len(known) + elsewhere, **({"paragraphs": known[:200]} if known else {}))
    return title, out, guessed, partly
