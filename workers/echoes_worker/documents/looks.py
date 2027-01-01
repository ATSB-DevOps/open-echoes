"""What a page says about its own words: which are taken out, which nobody sees, and whether anything else in the file can
change how they read. No style is worked out here. What is on the short lists below changes nothing; anything else is named."""

from __future__ import annotations

import re
from collections.abc import Iterable, Iterator

from lxml import etree

from .markers import marks_off

_STRUCK = {"del", "s", "strike"}
# Tags, and what may stand in them, that only make text, tables, lists and pictures.
_TEXT_TAGS = (
    "html head title meta link style body p div span br hr h1 h2 h3 h4 h5 h6 a b i u em strong small big sub sup font center tt "
    "abbr acronym address article section main header footer nav aside hgroup figure figcaption img picture source map area "
    "blockquote q cite code pre kbd samp var dfn time data bdi wbr ul ol li menu dir dl dt dd table caption colgroup col thead "
    "tbody tfoot tr td th ins del s strike"
)
_TAGS = set(_TEXT_TAGS.split())
_ATTRIBUTES = (
    "id class lang title href src srcset sizes alt width height align valign char charoff border cellpadding cellspacing colspan "
    "rowspan span scope headers abbr axis summary frame rules noshade nowrap clear start type value reversed compact name "
    "content charset http-equiv rel rev target media hreflang datetime cite face size dir hidden style role translate "
    "loading decoding download usemap ismap shape coords version profile xmlns property itemprop itemscope itemtype itemid"
)
_NAMED = set(_ATTRIBUTES.split())
_NAMED_TOO = re.compile(r"(?:data-|aria-|xmlns:|xml:)[\w.:-]*")
_ROOM = {"px": 200, "pt": 150, "em": 12, "rem": 12, "cm": 5, "mm": 50, "in": 2, "%": 60}  # more can push words off the page
_LEAST = {"px": 7, "pt": 5, "em": 0.7, "rem": 0.6, "cm": 0.2, "mm": 2, "in": 0.08, "%": 70}  # a smaller letter is hard to see
_SPACES = re.compile(r"(?:margin|padding)(?:-(?:top|right|bottom|left))?|border-spacing")
_WORDS = re.compile(
    r"(?:min-|max-)?width|text-align|vertical-align|font-weight|font-style|border-collapse|orphans|widows|size"
    r"|(?:page-)?break-(?:before|after|inside)"
)
_LETTERS = re.compile(r"font|font-family|font-size|line-height")
_BORDER = re.compile(r"border(?:-(?:top|right|bottom|left))?(?:-(?:width|style|color))?")
_LINE = re.compile(r"border-(?:top|bottom|left)(?:-(?:width|style|color))?")  # without the fourth side it is no frame
# A frame around a word can be an answer. Around these it is the line of a table.
_FRAMED = {"table", "td", "th", "tr", "tbody", "thead", "tfoot", "hr", "img"}
_FOR_TABLES = re.compile(rf"(?:^|[\s>+~])(?:{'|'.join(_FRAMED)})(?![\w-])[^\s>+~()]*$")
_SIGN_FONTS = re.compile(r"wingdings|webdings|dingbats|symbol(?!a)|barcode", re.I)
_BACK = re.compile(r"""url\(\s*(?:"([^"]*)"|'([^']*)'|([^)"']*))\s*\)""")
_NO_PICTURE = re.compile(r"^data:(?:font|application)/|\.(?:woff2?|ttf|otf|eot|css)(?:[?#]|$)", re.I)
_MOST_CSS = 2_000_000  # characters
SCRIPTED = "data-had-scripts"  # on the root of a page from which something was taken away that can change it


# Buttons say what they do and not what somebody has filled in. A picture is no text.
_NO_VALUE = {"submit", "reset", "button", "image", "file", "hidden"}


FIELDS = {"input", "select", "textarea"}


def _label(option: etree._Element) -> str:
    """What a browser shows for an option: its label, else its text."""
    return " ".join((option.get("label") or "").split()) or " ".join("".join(option.itertext()).split())


def chosen(node: etree._Element) -> list[str]:
    """What was chosen in a list, and not everything that could have been."""
    options = [o for o in node.iter("option") if _on(o)]
    picked = [o for o in options if o.get("selected") is not None]
    if node.get("multiple") is None:
        picked = picked[-1:]
        if not picked and not _open(node):
            picked = options[:1]  # a list that shows one line shows the first
    return [label for o in picked if (label := _label(o))]


def _on(option: etree._Element) -> bool:
    if option.get("selected") is not None:
        return True
    above = option.getparent()
    return option.get("disabled") is None and (above is None or above.tag != "optgroup" or above.get("disabled") is None)


def _open(node: etree._Element) -> bool:
    """Whether a list shows more than one line."""
    size = re.match(r"\s*\+?(\d+)", node.get("size") or "")
    return node.get("multiple") is not None or (size is not None and int(size[1][-9:]) > 1)


def beside(node: etree._Element) -> int:
    """How many texts of a field are to be seen that nobody has filled in: hints, captions, and what was not chosen."""
    if node.tag == "select":
        return sum(1 for o in node.iter("option") if _label(o)) - len(chosen(node)) if _open(node) else 0
    if node.tag in ("input", "textarea"):
        kind = (node.get("type") or "text").strip().lower() if node.tag == "input" else "text"
        if kind in ("submit", "reset", "button", "image"):
            return bool((node.get("value") or node.get("alt") or "").strip())
        return bool((node.get("placeholder") or "").strip()) and kind != "hidden" and not filled(node)
    return int(node.tag in ("meter", "progress"))


def filled(node: etree._Element) -> str:
    """What a field of a form shows, for it stands in an attribute and not in the text: "" for all other elements."""
    if node.tag == "select":
        return ", ".join(chosen(node))
    if node.tag == "textarea":
        return " ".join("".join(node.itertext()).split())
    if node.tag != "input":
        return ""
    kind = (node.get("type") or "text").strip().lower()
    if kind in ("checkbox", "radio"):
        return "☑" if node.get("checked") is not None else "☐"
    value = " ".join((node.get("value") or "").split())
    if not value or kind in _NO_VALUE:
        return ""
    return "•" * 8 if kind == "password" else value


def visible(node: etree._Element) -> str:
    """The text of an element with what its fields show."""
    out = []
    walk = etree.iterwalk(node, events=("start", "end"))
    for event, one in walk:
        if event == "start":
            out += [f" {shows} " if (shows := filled(one)) else "", "" if one.tag in FIELDS else one.text or ""]
            if one.tag in FIELDS:
                walk.skip_subtree()
        elif one is not node:
            out.append(one.tail or "")
    return "".join(out)


def unseen(node: etree._Element) -> str:
    """The same for one that nobody sees. An empty box is nothing to tell."""
    return visible(node).replace("☐", "").strip()


def _plain(name: str, value: list, framed: bool) -> bool:
    """Whether a declaration is on the list of those that change nothing: a kind of letter that can be read, spaces, widths, lines
    of a table and alignment, with simple values."""
    border = bool(_BORDER.fullmatch(name))
    free = name == "size" or (name.endswith("width") and not border)
    letters = bool(_LETTERS.fullmatch(name))
    parts = [part for part in value if part.type not in ("whitespace", "comment")]
    if not (border or letters or _SPACES.fullmatch(name) or _WORDS.fullmatch(name)):
        return False
    if border and not (framed or _LINE.fullmatch(name) or all(getattr(part, "value", "") in ("none", 0) for part in parts)):
        return False
    for part in parts:
        if part.type in ("dimension", "percentage"):
            unit = "%" if part.type == "percentage" else part.lower_unit
            low, high = (_LEAST.get(unit, 1e9), 1e9) if letters else (0, 1e9 if free else _ROOM.get(unit, -1))
            if not low <= part.value <= high:
                return False
        elif part.type == "number":
            if not (part.value >= 1 if letters else part.value >= 0):
                return False
        elif part.type in ("ident", "string"):
            if _SIGN_FONTS.search(part.value):
                return False
        elif part.type != "hash" and part != "," and not (part == "/" and letters):
            return False
    return True


def _hides(one) -> bool:
    said = [part.lower_value for part in getattr(one, "value", ()) if part.type == "ident"] if one.type == "declaration" else []
    return said == ["none"] and one.lower_name == "display"


def _harmless(text: str | list, framed: bool, own: bool = False) -> bool:
    """Whether everything in a rule is on the list. `own`: it stands in the tag itself, where display:none hides beyond doubt."""
    import tinycss2

    return all(
        one.type == "declaration" and (_plain(one.lower_name, one.value, framed) or (own and _hides(one)))
        for one in tinycss2.parse_blocks_contents(text, skip_comments=True, skip_whitespace=True)
    )


def _harmless_sheet(rules: list) -> bool:
    import tinycss2

    for rule in rules:
        said = tinycss2.serialize(rule.prelude).strip().lower() if rule.type in ("at-rule", "qualified-rule") else ""
        if rule.type == "qualified-rule":
            if not _harmless(rule.content, all(_FOR_TABLES.search(one.strip()) for one in said.split(","))):
                return False
        elif rule.type != "at-rule" or rule.lower_at_keyword not in ("page", "media", "charset"):
            return False
        elif rule.lower_at_keyword == "page":
            if not _harmless(rule.content or [], False):
                return False
        elif rule.lower_at_keyword == "media":
            inside = tinycss2.parse_rule_list(rule.content or [], skip_comments=True, skip_whitespace=True)
            if said not in ("print", "screen", "all") or not _harmless_sheet(inside):
                return False
    return True


def backs(node: etree._Element) -> list[str]:
    """Addresses of the pictures that a page can put behind its elements."""
    said = node.text if node.tag == "style" else node.get("style")
    found = ("".join(parts).strip() for parts in _BACK.findall(said or ""))
    found = (one for one in found if not _NO_PICTURE.search(one))
    return [*filter(None, (*found, (node.get("background") or "").strip()))]


class Looks:
    """Which elements of a page are taken out or hidden, and beside which ones it says something that is not worked out here."""

    def __init__(self, root: etree._Element) -> None:
        import tinycss2

        self.struck: set[etree._Element] = set()
        self.hidden: set[etree._Element] = set()
        self.formatted = self.revised = 0
        self.unsure: set[etree._Element] = set()  # elements with something that is on no list
        self.elsewhere = int(SCRIPTED in root.attrib)  # what can change any part of the page
        for node in root.iter(etree.Element):
            if node.tag == "style":
                text = node.text or ""
                self.elsewhere += len(text) > _MOST_CSS or not _harmless_sheet(
                    tinycss2.parse_stylesheet(text, skip_comments=True, skip_whitespace=True)
                )
                continue
            if node.tag == "link":
                self.elsewhere += "stylesheet" in (node.get("rel") or "").lower().split()
                continue
            own = tinycss2.parse_blocks_contents(node.get("style") or "", skip_comments=True, skip_whitespace=True)
            if (
                node.tag not in _TAGS
                or any(name not in _NAMED and not _NAMED_TOO.fullmatch(name) and name != SCRIPTED for name in node.attrib)
                or _SIGN_FONTS.search(node.get("face") or "")
                or not _harmless(node.get("style") or "", node.tag in _FRAMED, own=True)
            ):
                self.unsure.add(node)
            if any(map(_hides, own)) or node.get("hidden") is not None:
                self.hidden.add(node)
            if node.tag in _STRUCK:
                self.struck.add(node)
                self.revised += node.tag == "del"
                self.formatted += node.tag != "del"
            self.revised += node.tag == "ins"
        self._around: set[etree._Element] = set()  # what they are, and all that they stand in
        for node in self.unsure:
            while node is not None and node not in self._around:
                self._around.add(node)
                node = node.getparent()

    def doubtful(self, node: etree._Element) -> bool:
        """Whether a browser may show the words of an element in another way than they are read here."""
        return node in self._around or not self.unsure.isdisjoint(node.iterancestors())

    def of(self, node: etree._Element) -> str:
        """How an element looks, also because of what it stands in."""
        around = [node, *node.iterancestors()]
        return "hidden" if not self.hidden.isdisjoint(around) else "struck" if not self.struck.isdisjoint(around) else ""

    def text(self, node: etree._Element, *, struck: bool = False) -> str:
        """The words of an element that can be seen; with `struck`, also those that are struck out."""
        return "".join(self._walk(node, struck))

    def _walk(self, node: etree._Element, struck: bool) -> Iterator[str]:
        said = node.text or ""
        yield said
        for child in node:
            if child not in self.hidden and (struck or child not in self.struck):
                if shows := filled(child):
                    yield f" {shows} "
                if child.tag not in FIELDS:
                    if child.tag == "sup" and marks_off(said, child.text or ""):
                        yield "^"
                    yield from self._walk(child, struck)
            said = child.tail or "".join(child.itertext())
            yield child.tail or ""

    def outermost(self, some: Iterable[etree._Element]) -> list[etree._Element]:
        some = set(some)
        return [node for node in some if some.isdisjoint(node.iterancestors())]

    def covert(self, node: etree._Element) -> list[str]:
        """The texts inside an element that nobody sees."""
        inside = [n for n in node.iter(etree.Element) if n is not node and n in self.hidden]
        return [unseen(n) for n in inside if self.hidden.isdisjoint(a for a in n.iterancestors() if a is not node)]
