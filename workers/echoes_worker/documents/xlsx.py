"""Excel files. Cells are changed in the file's own XML, so charts, styles, formulas and widths stay as they were."""

from __future__ import annotations

import contextlib
import datetime as dt
import re
import warnings
from collections import Counter
from collections.abc import Iterable, Iterator
from copy import deepcopy
from decimal import ROUND_HALF_UP, Decimal
from functools import partial

from lxml import etree

from ..errors import JobError
from ..readings import changed
from .account import Read, passages, told_of_pictures, words
from .changes import COMPARE, HIDDEN, clean, hard_to_see, now_and_before, passage, struck, versions
from .compared import Compared, Home, Table, areas, finds, place_of
from .drawings import as_units, count_embedded, drawn, lines
from .guard import Package
from .markers import Marked, Piece, strip
from .ooxml import Unit, format_key, local, write_back
from .pictures import Picture, unclaimed, used
from .rules import translatable

S = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
_NEWER = "{http://schemas.microsoft.com/office/spreadsheetml/2009/9/main}"
_SPACE = "{http://www.w3.org/XML/1998/namespace}space"
MAX_CELLS = 50_000
_WRITERS = "124519"  # what programs that only write workbooks, such as XlsxWriter, call their calculation engine
TOO_MANY = JobError("file_too_large", f"Workbooks with more than {MAX_CELLS} filled cells are not supported.")


def _main(package: Package) -> str:
    return next((t for kind, t in package.rels("").values() if kind == "officeDocument"), "xl/workbook.xml")


def _sheets(package: Package, kind: str = "worksheet") -> list[tuple[str, str]]:
    main = _main(package)
    links = package.rels(main)
    out = []
    for node in package.xml(main).iter(S + "sheet"):
        link = links.get(node.get(R + "id") or "")
        if link and link[0] == kind:
            out.append((node.get("name") or "", link[1]))
    return out


def _shared_name(package: Package) -> str | None:
    return next((t for kind, t in package.rels(_main(package)).values() if kind == "sharedStrings"), None)


def _crossed(props: etree._Element | None) -> bool:
    mark = props.find(S + "strike") if props is not None else None
    return mark is not None and mark.get("val", "1") not in ("0", "false")


def _crossed_styles(package: Package) -> set[str]:
    """The cell formats, by number, whose font is struck out."""
    name = next((t for kind, t in package.rels(_main(package)).values() if kind == "styles"), "")
    if name not in package.parts:
        return set()
    root = package.xml(name)
    fonts = {str(n) for n, font in enumerate(root.iterfind(f"{S}fonts/{S}font")) if _crossed(font)}
    return {str(n) for n, form in enumerate(root.iterfind(f"{S}cellXfs/{S}xf")) if form.get("fontId", "0") in fonts}


def _marked(node: etree._Element) -> Marked:
    """`node` is a shared string (si) or an inline string (is). What is struck out stays where it is, and is not translated."""
    for extra in [c for c in node if local(c) in ("rPh", "phoneticPr")]:
        node.remove(extra)
    pieces = []
    for child in node:
        if local(child) == "t":
            pieces.append(Piece(child.text or "", parts=[child]))
        elif local(child) == "r":
            text = child.find(S + "t")
            words = (text.text or "") if text is not None else ""
            if words and _crossed(child.find(S + "rPr")):
                pieces.append(Piece(None, parts=[child]))
                continue
            pieces.append(Piece(words, key=format_key(child.find(S + "rPr"), set()), parts=[child]))
    return Marked(pieces)


def _write(node: etree._Element, translated: str) -> None:
    marked = _marked(node)

    def new_run(piece: Piece, text: str) -> etree._Element:
        copy = deepcopy(piece.parts[0])
        target = copy if local(copy) == "t" else copy.find(S + "t")
        target.text = text
        target.set(_SPACE, "preserve")
        return copy

    def set_text(piece: Piece, text: str) -> None:
        raise AssertionError

    write_back(node, marked, translated, at=0, new_run=new_run, set_text=set_text)
    plain = [c for c in node if local(c) == "t"]
    for extra in plain[1:]:  # a plain string may hold only one text node
        plain[0].text = (plain[0].text or "") + (extra.text or "")
        node.remove(extra)


def _text_cells(root: etree._Element, shared: list[etree._Element]) -> Iterator[tuple[str, etree._Element, etree._Element]]:
    """Reference, cell and string node of each cell that holds typed text (not a formula result)."""
    for cell in root.iter(S + "c"):
        kind = cell.get("t")
        if cell.find(S + "f") is not None:
            continue
        if kind == "s":
            value = cell.find(S + "v")
            index = int(value.text) if value is not None and (value.text or "").isdigit() else -1
            if 0 <= index < len(shared):
                yield cell.get("r") or "", cell, shared[index]
        elif kind == "inlineStr":
            node = cell.find(S + "is")
            if node is not None:
                yield cell.get("r") or "", cell, node


def _shared(package: Package) -> tuple[str | None, etree._Element | None, list[etree._Element]]:
    name = _shared_name(package)
    if not name or name not in package.parts:
        return None, None, []
    root = package.xml(name)
    return name, root, root.findall(S + "si")


def _formula_words(package: Package, sheets: list[tuple[str, str]]) -> tuple[set[str], bool]:
    """Texts that formulas and drop-down lists compare with, and whether formulas name table columns."""
    words: set[str] = set()
    columns = False
    roots = [package.xml(name) for _, name in sheets] + [package.xml(_main(package))]
    roots += [package.xml(n) for n in package.parts if n.startswith("xl/tables/")]
    for root in roots:
        for node in root.iter():
            if local(node) in ("f", "formula", "formula1", "formula2", "definedName", "calculatedColumnFormula"):
                text = node.text or ""
                for literal in re.findall(r'"((?:[^"]|"")*)"', text):
                    words.add(re.sub(r"^(?:<>|[<>]?=|[<>])", "", literal.replace('""', '"')).strip().casefold())
                    words.update(part.strip().casefold() for part in literal.replace('""', '"').split(","))
                    words.add(literal.strip().casefold())
                columns = columns or bool(re.search(r"[A-Za-z_]\w*\[", text))
    words.discard("")
    return words, columns


def _tables(package: Package, sheets: list[tuple[str, str]]) -> list[Table]:
    out = []
    for title, sheet in sheets:
        for kind, name in package.rels(sheet).values():
            if kind == "table" and name in package.parts:
                root = package.xml(name)
                if box := place_of(root.get("ref") or ""):
                    columns = [column.get("name") or "" for column in root.iter(S + "tableColumn")]
                    out += [Table(root.get(key) or "", title, box, columns) for key in ("name", "displayName")]
    return out


def _filters(asked: Compared, title: str, root: etree._Element) -> None:
    """The words that a filter shows or hides rows by."""
    for one in root.iter(S + "autoFilter"):
        box = place_of(one.get("ref") or "")
        if box is None:
            continue
        first, last, left, _ = box
        for column in one.iterfind(S + "filterColumn"):
            at = left + int(column.get("colId") or 0)
            cells = [(title, first + 1, last, at, at)]
            for node in column.iter(S + "filter"):
                asked.criterion(cells, "=" + (node.get("val") or "").replace("~", "~~").replace("*", "~*").replace("?", "~?"))
            for node in column.iter(S + "customFilter"):
                sign = "=" if node.get("operator") in (None, "equal", "notEqual") else "<"
                asked.criterion(cells, sign + (node.get("val") or ""))


def _rules(asked: Compared, title: str, root: etree._Element) -> None:
    """Conditional formats and the lists and conditions of what may be typed, of both kinds that Excel writes."""
    for node in root.iter(*(f"{space}{kind}" for space in (S, _NEWER) for kind in ("conditionalFormatting", "dataValidation"))):
        some = list(areas(node.get("sqref") or next((n.text or "" for n in node if local(n) == "sqref"), "")))
        if not some:
            continue
        cells = [(title, *box) for box in some]
        top, left = min(box[0] for box in some), min(box[2] for box in some)
        home = Home(title, top, left, max(box[1] for box in some) - top, max(box[3] for box in some) - left)

        def like(sign: str, formula: str, cells: list = cells, home: Home = home, some: list = some) -> None:
            """The cells of the rule against a word, a list of words or other cells."""
            for a, b, c, d in some:
                here = f"${_letters(c)}${a}:${_letters(d)}${b}"
                asked.take(f"SUMPRODUCT(--({here}{sign}({formula})))", home)

        if local(node) == "dataValidation":
            formulas = [n.text or next((m.text or "" for m in n), "") for n in node if local(n) in ("formula1", "formula2")]
            formulas = [f for f in formulas if f.strip()]
            if node.get("type") == "custom":
                for formula in formulas:
                    asked.take(formula, home)
            elif node.get("type") == "list" and formulas:
                if quoted := re.fullmatch(r'\s*"(.*)"\s*', formulas[0], re.S):
                    for word in quoted[1].replace('""', '"').split(","):
                        asked.criterion(cells, "=" + word.strip())
                else:
                    asked.take(f"LEFT({formulas[0]})", home)  # each word that can be chosen
                    for box in cells:
                        asked.cells(box)
            continue
        for rule in node:
            if local(rule) != "cfRule":
                continue
            kind = rule.get("type") or ""
            formulas = [n.text or "" for n in rule if local(n) in ("formula", "f") and n.text]
            if kind in ("duplicateValues", "uniqueValues"):
                for box in cells:
                    asked.cells(box)
            elif kind == "cellIs":
                order = {"equal": "=", "notEqual": "<>"}.get(rule.get("operator") or "", "<")
                for formula in formulas:
                    like(order, formula)
            elif kind not in ("colorScale", "dataBar", "iconSet", "top10", "aboveAverage"):
                for formula in formulas:
                    asked.take(formula, home)


def _compared(package: Package, sheets: list[tuple[str, str]]) -> Compared:
    """All that formulas, conditional formats, lists and filters of the workbook compare."""
    book = package.xml(_main(package))
    order = [node.get("name") or "" for node in book.iter(S + "sheet")]
    names = {}
    for node in book.iter(S + "definedName"):
        own = node.get("localSheetId") or ""
        names[order[int(own)] if own.isdigit() and int(own) < len(order) else "", node.get("name") or ""] = node.text or ""
    asked = Compared(order, _tables(package, sheets), names)
    formulas: dict[tuple[str, int, int], tuple[str, Home]] = {}
    for title, name in sheets:
        root = package.xml(name)
        shared: dict[str, tuple[str, Home]] = {}  # one that was filled down is written once
        arrays: list[tuple[tuple[int, int, int, int], tuple[str, Home]]] = []
        for cell in root.iter(S + "c"):
            node, at = cell.find(S + "f"), place_of(cell.get("r") or "")
            if at is None:
                continue
            row, _, column, _ = at
            own = next((made for (a, b, c, d), made in arrays[-20:] if a <= row <= b and c <= column <= d), None)
            if node is not None:
                number = node.get("si") or ""
                if (node.text or "").strip():
                    home, filled = Home(title, row, column), place_of(node.get("ref") or "")
                    own = node.text or "", home
                    if node.get("t") == "shared":
                        shared[number] = own
                        if filled:
                            home.down, home.right = max(0, filled[1] - row), max(0, filled[3] - column)
                    elif node.get("t") == "array" and filled:
                        arrays.append((filled, own))
                    asked.take(*own)
                elif node.get("t") == "shared":
                    own = shared.get(number)
            if own:
                formulas[title, row, column] = own
        _rules(asked, title, root)
        _filters(asked, title, root)
        for kind, part in package.rels(name).values():
            if kind == "table" and part in package.parts:
                _filters(asked, title, package.xml(part))
    asked.close(formulas)
    return asked


def _table_headers(package: Package, sheet: str) -> dict[str, tuple[str, int]]:
    """Cell reference of each table heading to (table part, column number)."""
    out = {}
    for kind, name in package.rels(sheet).values():
        if kind != "table" or name not in package.parts:
            continue
        root = package.xml(name)
        match = re.match(r"([A-Z]+)(\d+)", root.get("ref") or "")
        if not match or root.get("headerRowCount") == "0":
            continue
        first = _column(match[1])
        for number, _ in enumerate(root.iter(S + "tableColumn")):
            out[f"{_letters(first + number)}{match[2]}"] = (name, number)
    return out


def _column(letters: str) -> int:
    value = 0
    for char in letters:
        value = value * 26 + ord(char) - 64
    return value


def _letters(value: int) -> str:
    out = ""
    while value:
        value, rest = divmod(value - 1, 26)
        out = chr(65 + rest) + out
    return out


def translatable_units(package: Package, wanted: set[str] = frozenset()) -> list[Unit]:  # type: ignore[assignment]
    """Text cells that may be translated without breaking the workbook. `wanted`: cells for which there is a text of a person."""
    sheets = _sheets(package)
    _, _, shared = _shared(package)
    words, columns = _formula_words(package, sheets)
    asked_for = _compared(package, sheets)
    crossed = _crossed_styles(package)
    out: list[Unit] = []
    for title, name in sheets:
        headers = _table_headers(package, name) if columns else {}
        for ref, cell, node in _text_cells(package.xml(name), shared):
            marked = _marked(node)
            asked = f"{title}!{ref}" in wanted and bool(marked.plain)
            if not (translatable(marked.plain) or asked) or cell.get("s", "0") in crossed:
                continue
            at = place_of(ref)
            patterns = asked_for.patterns(title, at[0], at[2]) if at else []
            if marked.plain.casefold() in words or finds(patterns, marked.plain):
                package.notices.add("values_used_by_formulas_kept")
            elif ref in headers:
                package.notices.add("table_headers_kept")
            else:
                out += passage(f"{title}!{ref}", marked.plain, marked.text, marked)
                out[-1].never = patterns
            if len(out) > MAX_CELLS:
                raise TOO_MANY
    if asked_for.unread:
        numbers = {node.get("name"): n for n, node in enumerate(package.xml(_main(package)).iter(S + "sheet"), 1)}
        found = sorted({(numbers[home.sheet], home.row) for home in asked_for.unread if home.sheet in numbers})
        rows = {n: {row for number, row in found if number == n} for n, _ in found}
        places = [f"sheet{n}/rows{r}" for n in rows for r in _ranges(rows[n], rows[n])]
        package.notices.add("formulas_not_judged", count=len(found), places=places[:200])
    _find_pictures(package, {})
    unclaimed(package, 0)
    package.unread = sum(count_embedded(package.xml(name)) for _, name in sheets)
    if any(n.startswith("xl/drawings/drawing") and b"<a:t>" in data for n, data in package.parts.items()):
        package.notices.add("drawing_text_skipped")
    if any(n.startswith(("xl/comments", "xl/threadedComments")) for n in package.parts):
        package.notices.add("comments_skipped")  # they are read with the file, but not translated in it
    _hidden(package)
    _warn(package)
    return out


def _warn(package: Package) -> None:
    if any(n.startswith("xl/pivotCache/") for n in package.parts):
        package.notices.add("pivot_tables_not_updated")


_DAY = 86_400_000_000  # microseconds
_NOISE = 20  # microseconds that adding up times leaves behind


def _moment(value: float, *args: object, **more: object) -> object:
    """A stored number as date and time, to the microsecond. openpyxl stops at the millisecond."""
    from openpyxl.utils.datetime import from_excel

    known = from_excel(value, *args, **more)
    if not isinstance(value, float) or not isinstance(known, (dt.datetime, dt.time, dt.timedelta)):
        return known
    exact = round((value % 1) * _DAY)
    rough = round(exact, -3)
    if abs(exact - rough) <= _NOISE:
        return known
    if isinstance(known, dt.time):
        return (dt.datetime.combine(dt.date(2000, 1, 1), known) + dt.timedelta(microseconds=exact - rough)).time()
    return known + dt.timedelta(microseconds=exact - rough)


def _time_shown(value: dt.datetime | dt.time | dt.timedelta, number_format: str) -> tuple[str, str | None]:
    """A time as Excel shows it, and with its whole fraction of a second when the format hides some of it."""
    bare = _LITERAL.sub(lambda m: m[0] if re.fullmatch(r"\[[hms]+\]", m[0], re.I) else "", number_format)
    found = re.search(r"s\]?\.(0+)", bare, re.I)
    places = len(found[1]) if found else 0
    if isinstance(value, dt.timedelta):
        micro = value // dt.timedelta(microseconds=1)
    else:
        day = value if isinstance(value, dt.datetime) else dt.datetime.combine(dt.date(2000, 1, 1), value)
        micro = (day - dt.datetime(2000, 1, 1)) // dt.timedelta(microseconds=1)
    step = 10 ** (6 - min(places, 6))
    rounded = (micro + step // 2) // step * step

    def text(at: int, digits: int) -> str:
        seconds, rest = divmod(at if not isinstance(value, dt.timedelta) else abs(at), 1_000_000)
        part = f".{rest:06d}"[: digits + 1] if digits else ""
        if isinstance(value, dt.timedelta):
            return f"{'-' if at < 0 else ''}{seconds // 3600}:{seconds // 60 % 60:02d}:{seconds % 60:02d}{part}"
        when = dt.datetime(2000, 1, 1) + dt.timedelta(seconds=seconds)
        if isinstance(value, dt.time):
            return when.strftime("%H:%M:%S") + part
        if not digits and when.time() == dt.time():
            return when.strftime("%Y-%m-%d")
        return when.strftime("%Y-%m-%d %H:%M:%S" if when.second or digits else "%Y-%m-%d %H:%M") + part

    return text(rounded, places), None if rounded == micro else text(micro, 3 if micro % 1000 == 0 else 6)


def _by_its_section(value: object, number_format: str, epoch: dt.datetime) -> tuple[object, str]:
    """A stored number and the format that shows it. Which part of a format counts is decided before the number is a date, so that
    a loss that is not shown does not become a day in 1899."""
    from openpyxl.styles.numbers import is_date_format, is_timedelta_format

    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return value, number_format
    exact, form = _exact(value), number_format
    if exact is not None and not any(map(_CONDITION.search, _numeric(number_format)[0])):
        form = _section(exact, number_format)[0]
    if not is_date_format(form):
        return value, number_format
    try:
        return _moment(value, epoch, timedelta=is_timedelta_format(form)), form
    except (OverflowError, ValueError):
        return "#VALUE!", number_format


_DASH = re.compile(r'"?-"?[?]*')
_PADS = re.compile(r"_.|\*.|\[\$-[\w-]+(?:,\d+)?\]|\\ |\" *\"| ")  # only room between the signs
_COLOUR = re.compile(r"\[(black|blue|cyan|green|magenta|red|white|yellow|colou?r *\d+)\]", re.I)
_NAMED_COLOURS = {
    "black": (0, 0, 0), "blue": (0, 0, 255), "cyan": (0, 255, 255), "green": (0, 255, 0), "magenta": (255, 0, 255),
    "red": (255, 0, 0), "white": (255, 255, 255), "yellow": (255, 255, 0),
}  # fmt: skip
_COIN = r"rm|myr|[a-z]{0,3}[$£¥€₹฿₩₫₱৳]|usd|sgd|eur|gbp|idr|rp|thb|cny|jpy|aud|hkd|inr|bnd|chf|nzd|krw|twd|php|vnd"
_MONEY = re.compile(rf"(?:\"(?:{_COIN})\.? *\"|\[\$(?:{_COIN})\.? *(?:-[0-9a-f]+)?\]|(?:\\[rm]){{2}}|[$£¥€₹])", re.I)
_AMOUNT = re.compile(r"(?:General|[#?]*[0#?]*(?:,[0#?]{2,3})*(?:\.[0#?]+)?(?:E[+-]0+)?)%?")
_DATE = re.compile(r"(?=[^\"]*[ymdhs])(?:y+|m+|d+|h+|s+(?:\.0+)?|\[(?:h+|m+|s+)\]|am/pm|a/p|\\?[-/.:,]|\"[-/.:, ]*\")+", re.I)


def _numeric(number_format: str) -> tuple[list[str], str | None]:
    """The parts of a format for numbers, and the one for text if there is any."""
    sections = _sections(number_format)
    if len(sections) > 3:
        return sections[:3], sections[3]
    if "@" in _LITERAL.sub("", sections[-1]):
        return sections[:-1] or ["General"], sections[-1]
    return sections, None


def _harmless(form: str, exact: Decimal, alone: bool, moment: bool) -> bool:
    """Whether the part of a format that is used for a value is General, a plain number, percent, a currency, a date or a time,
    and nothing else. A loss has to look like one, and nothing else may. `alone`: Excel puts the minus itself."""
    bare = _PADS.sub("", form)
    if moment:
        return bool(_DATE.fullmatch(bare))
    bare = _MONEY.sub("", bare)
    if exact == 0 and _DASH.fullmatch(bare):
        return True  # a dash is a zero in accounts
    bare = bare.replace('"-"', "-").replace('"("', "(").replace('")"', ")").replace("\\", "")
    signs = {"-": "", "(": ")"}
    said = bare[:1] in signs and bare.endswith(signs[bare[:1]]) and len(bare) > 1
    core = bare[1 : len(bare) - (bare[:1] == "(")] if said else bare
    shows = "0" in core or "General" in core or (bool(re.search(r"[#?]", core)) and abs(exact) >= 1)  # # shows nothing for a zero
    return shows and bool(_AMOUNT.fullmatch(core)) and said == (exact < 0 and not alone)


def _date_shown(value: dt.datetime | dt.time, form: str) -> str | None:
    """A date as a format with words shows it. None where the language of the computer or more than one reading counts."""
    when = value if isinstance(value, dt.datetime) else dt.datetime.combine(dt.date(2000, 1, 1), value)
    twelve = bool(re.search(r"am/pm|a/p", _LITERAL.sub("", form), re.I))
    hour = (when.hour + 11) % 12 + 1 if twelve else when.hour
    names = {
        "yyyy": "%Y", "yy": "%y", "mmmm": "%B", "mmm": "%b", "mm": "%m", "m": str(when.month), "dddd": "%A", "ddd": "%a",
        "dd": "%d", "d": str(when.day), "hh": f"{hour:02}", "h": str(hour), "ss": "%S",
        "s": str(when.second), "am/pm": "%p", "a/p": "%p",
    }  # fmt: skip
    out, last = "", ""
    for match in re.finditer(rf"{_LITERAL.pattern}|am/pm|a/p|y+|m+|d+|h+|s+|.", form, re.I):
        part = match[0].lower()
        if _LITERAL.fullmatch(match[0]):
            if part.startswith("[") and not part.startswith("[$"):
                return None
            out += _said(match[0]) or (" " if part[0] == "_" else "")
        elif part in ("m", "mm") and (last[:1] == "h" or re.match(r"[^a-z]*s", form[match.end() :], re.I)):
            out, last = out + (f"{when.minute:02}" if part == "mm" else str(when.minute)), part
        elif part in names:
            out, last = out + when.strftime(names[part]), part
        elif part[0].isalpha():
            return None
        else:
            out += match[0]
    return " ".join(out.split())


def _as_excel(exact: Decimal, form: str, alone: bool) -> str | None:
    """A number with the words and signs that a part of a format gives it, and with no other ones. None: not without doubt."""
    bare = _LITERAL.sub(lambda m: "\0" * len(m[0]), form)
    core = _CORE.search(bare)
    sign = "-" if alone and exact < 0 else ""
    if "General" in bare:
        at = bare.index("General")
        text = " ".join((_said(form[:at]) + _plain(abs(exact)) + _said(form[at + 7 :])).split())
        return sign + text
    if not core:
        return sign + " ".join(_said(form).split()) if not re.search(r"[a-z]", bare, re.I) else None
    if re.search(r"[0#?]", bare[core.end() :]) or re.search(r"[a-z]", bare.replace(core[0], ""), re.I):
        padded = _padded(float(abs(exact)), form, abs(exact))
        return sign + padded if padded else None
    if "/" in core[0] or "E" in core[0] or " " in core[0].strip():
        return None
    number = abs(exact) * (100 if "%" in bare else 1)
    number = number.scaleb(-3 * (len(core[0]) - len(core[0].rstrip(","))))
    whole_form, _, part_form = core[0].rstrip(",").partition(".")
    if number >= Decimal(10) ** 20:
        return None
    number = number.quantize(Decimal(1).scaleb(-len(part_form)), rounding=ROUND_HALF_UP)
    whole, _, part = f"{number:f}".partition(".")
    while part and len(part) > part_form.count("0") and part[-1] == "0" and part_form[len(part) - 1] != "0":
        part = part[:-1]
    whole = whole.lstrip("0").rjust(whole_form.count("0"), "0")
    if "," in whole_form:
        whole = re.sub(r"(?<=\d)(?=(?:\d{3})+$)", ",", whole)
    text = _said(form[: core.start()]) + whole + ("." + part if part else "") + _said(form[core.end() :])
    return sign + " ".join(text.split())


def _odd_format(value: object, number_format: str) -> tuple[str, str | None, str] | None:
    """What a format that is not on the list of the harmless ones (contract, section 36) makes of a value: the text that Excel
    shows, the stored one if that is another, and how sure this is: "shown", the name of a colour, "unseen" or "not decided".
    None for the harmless ones."""
    if not number_format or number_format == "General" or value is None:
        return None
    numeric, words = _numeric(number_format)
    if isinstance(value, bool) or not isinstance(value, (int, float, dt.datetime, dt.time, dt.timedelta)):
        if isinstance(value, bool) or words is None:
            blank = [s for s in _sections(number_format) if not _PADS.sub("", s) or _COLOUR.search(s)]
            return (_show(value, "General"), None, "not decided") if isinstance(value, bool) and blank else None
        text = " ".join(str(value).split()) if isinstance(value, str) else str(value)
        if _PADS.sub("", words) == "@":
            return None
        bare = _LITERAL.sub(lambda m: "\0" * len(m[0]), words)
        colour = _COLOUR.search(words)
        shown = " ".join((_said(words) if "@" not in bare else _around(words, "@", text)).split())
        if not shown:
            return text, None, "unseen"
        return shown, text if shown != text else None, colour[1].lower() if colour else "shown"
    if isinstance(value, dt.datetime):
        exact: Decimal | None = Decimal(1)
    elif isinstance(value, dt.time):
        exact = Decimal(value != dt.time())
    elif isinstance(value, dt.timedelta):
        exact = Decimal((value > dt.timedelta()) - (value < dt.timedelta()))
    else:
        exact = _exact(value)
    moment = not isinstance(value, (int, float))
    stored = _time_shown(value, "")[0] if moment else str(value) if exact is None else _plain(exact)  # type: ignore[arg-type]
    if exact is None or any(map(_CONDITION.search, numeric)):
        return stored, None, "not decided"
    form, alone = _section(exact, number_format)
    if _harmless(form, exact, alone, moment):
        return None
    if not _PADS.sub("", _COLOUR.sub("", form)):
        return stored, None, "unseen"
    colour, form = _COLOUR.search(form), _COLOUR.sub("", form)
    if moment:
        shown = None if isinstance(value, dt.timedelta) else _date_shown(value, form)  # type: ignore[arg-type]
    else:
        shown = _as_excel(exact, form, alone)
    if shown == "":
        return stored, None, "unseen"
    if shown is None:
        return stored, None, colour[1].lower() if colour else "not decided"
    return shown, stored if shown != stored else None, colour[1].lower() if colour else "shown"


def _shown(value: object, number_format: str) -> tuple[str, str | None]:
    """A cell as Excel shows it, and the same with all its digits when some of them are hidden."""
    if isinstance(value, (dt.datetime, dt.time, dt.timedelta)):
        return _time_shown(value, number_format)
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return _show(value, number_format), None
    exact = _exact(value)
    if exact is None:
        return str(value), None
    form = _section(exact, number_format)[0]
    if exact == 0 and _DASH.fullmatch(_MONEY.sub("", _PADS.sub("", form))):
        return " ".join(_said(form).replace("?", " ").split()), "0"
    bare = _LITERAL.sub(lambda m: "\0" * len(m[0]), form)
    core = _CORE.search(bare)
    full = _show(value, number_format)
    if "General" in bare or "@" in bare or (not core and not bare.strip("\0 ") and not _said(form).strip()):
        return full, None  # a format that shows nothing at all would hide the cell, so the number is read as it is
    if not core:
        return " ".join(_said(form).split()), _plain(exact)  # a word stands for the number
    if "/" in core[0]:
        return full, None  # Excel would look for a fraction that is nearly right
    if "E" in core[0]:
        digits = sum(c in "0#?" for c in core[0].partition("E")[0].partition(".")[2])
        number, _, power = f"{exact:.{digits}E}".partition("E")
        shown = f"{number}E{power[0]}{power[1:].rjust(core[0].partition('E')[2].count('0'), '0')}"
        return shown, None if Decimal(shown) == exact else _plain(exact)
    thousands = len(core[0]) - len(core[0].rstrip(","))
    places = sum(c in "0#?" for c in core[0].partition(".")[2]) + 2 * ("%" in bare) - 3 * thousands
    rounded = exact.quantize(Decimal(1).scaleb(-places), rounding=ROUND_HALF_UP) if abs(exact) < Decimal(10) ** 20 else exact
    if rounded == exact and not thousands:
        return full, None
    shown = _padded(float(rounded), number_format, rounded, exact) or _dressed(rounded, number_format, exact)
    return shown, _plain(exact) if thousands else full


def _show(value: object, number_format: str) -> str:
    """A cell as a reader sees it, with all the digits that are stored."""
    if isinstance(value, bool):
        return "TRUE" if value else "FALSE"
    if isinstance(value, dt.date):
        return value.isoformat()
    if isinstance(value, (int, float)):
        exact = _exact(value)
        if exact is None:
            return str(value)
        return _padded(value, number_format, exact) or _dressed(exact, number_format)
    text = str(value).strip()
    form = next((s for s in _sections(number_format) if "@" in _LITERAL.sub("", s)), "")
    return _around(form, "@", text) if text and form else text


def _exact(value: float) -> Decimal | None:
    """The digits that were stored, without the noise at the end that adding up leaves behind: 0.30000000000000004."""
    if isinstance(value, int):
        return Decimal(value)
    if value != value or value in (float("inf"), float("-inf")):
        return None
    if value.is_integer():
        return Decimal(int(value)) if abs(value) < 1e21 else Decimal(repr(value))
    whole, short = Decimal(repr(value)), Decimal(f"{value:.15g}")
    return short if abs(whole - short) <= abs(whole) * Decimal("1e-15") else whole


def _plain(number: Decimal) -> str:
    text = f"{number:f}"
    if len(text) > 40:
        return f"{number:.15g}"
    return text.rstrip("0").rstrip(".") if "." in text else text


_LITERAL = re.compile(r'"([^"]*)"|\\(.)|_.|\*.|\[\$([^\]-]*)[^\]]*\]|\[[^\]]*\]')
_CONDITION = re.compile(r"\[(<=|>=|<>|<|>|=)(-?\d+(?:\.\d+)?)\]")
_NAMED_ELSEWHERE = {S + "sheetData", S + "headerFooter"}
_RULES = frozenset({"formula", "formula1", "formula2", "sqref"})  # of a sheet; nobody sees them
_AUTHORS = frozenset({"authors", "author"})
_CORE = re.compile(r"[0#?](?:[0#?.,/ ]*[0#?.,/])?(?:E[+-]0+)?")


def _sections(number_format: str) -> list[str]:
    """The parts of a format: for positive numbers, negative ones, zero and text. A ";" in quotes separates nothing."""
    hidden = re.sub(r'"[^"]*"|\\.', lambda m: m[0].replace(";", "\0"), number_format)
    return [s.replace("\0", ";") for s in hidden.split(";")]


def _said(form: str) -> str:
    return _LITERAL.sub(lambda m: m[1] or m[2] or m[3] or (" " if m[0][0] == "*" else ""), form)


def _around(form: str, core: str, text: str) -> str:
    """The text with the fixed words that a format puts before and behind it. Quoted words can hold the core sign too."""
    at = _LITERAL.sub(lambda m: "\0" * len(m[0]), form).index(core)
    return re.sub(r"\s+", " ", _said(form[:at]) + text + _said(form[at + len(core) :])).strip()


def _section(number: Decimal, number_format: str) -> tuple[str, bool]:
    """The one part of a format that Excel uses for a number, and whether it puts the minus of a loss there itself."""
    sections = _numeric(number_format)[0]
    at = 1 if number < 0 and len(sections) > 1 else 2 if number == 0 and len(sections) > 2 else 0
    return sections[at], at == 0


def _dressed(number: Decimal, number_format: str, stored: Decimal | None = None) -> str:
    """The number with the words its format shows, such as a currency or a unit. `stored` is the number before rounding."""
    form, _ = _section(number if stored is None else stored, number_format)
    negative = (number if stored is None else stored) < 0
    bare = _LITERAL.sub(lambda m: "\0" * len(m[0]), form)
    words = "".join(m[1] or m[2] or m[3] or "" for m in _LITERAL.finditer(form)) + "".join(re.findall(r"[$£¥€₹]", bare))
    core = _CORE.search(bare)
    percent = "%" in bare
    if percent:
        number *= 100
    if core:  # each comma at the end divides by a thousand
        number = number.scaleb(-3 * (len(core[0]) - len(core[0].rstrip(","))))
    if not re.search(r"[^\W_]|[$£¥€₹]", words) and (not core or "/" in core[0] or "E" in core[0]):
        return _plain(number) + ("%" if percent else "")
    if "General" in bare:
        return _around(form, "General", _plain(number))
    if not core:
        # The format hides the number behind a word, such as "Yes". Both are kept.
        return " ".join([*_said(form).split(), f"({_plain(number)})"])
    whole, _, part = _plain(abs(number)).partition(".")
    part = part.ljust(core[0].partition(".")[2].count("0"), "0")
    if re.search(r"[0#?],[0#?]", core[0]) and whole.isdigit():
        whole = f"{int(whole):,}"
    text = whole + (f".{part}" if part else "")
    shown = re.sub(r"\s+", " ", _said(form[: core.start()]) + text + _said(form[core.end() :])).strip()
    if not negative:
        return shown
    # Brackets around a loss become a minus, so that nobody has to know the custom.
    inner = re.fullmatch(r"(.*?)\((.*)\)(.*)", shown)
    shown = " ".join(f"{inner[1]}{inner[2]}{inner[3]}".split()) if inner else shown
    return shown if "-" in shown else f"-{shown}"


def _padded(value: float, number_format: str, exact: Decimal, stored: Decimal | None = None) -> str | None:
    """A number whose format gives it leading zeros, such as an identity card or account number. None for other formats.
    `stored` is the number before rounding: 0.2 is a positive number, and shown as one."""
    form, alone = _section(exact if stored is None else stored, number_format)
    # Fixed text is set aside first, so that a zero in it is not taken for a digit.
    fixed: list[str] = []

    def aside(match: re.Match[str]) -> str:
        fixed.append(match[1] or match[2] or match[3] or "")
        return chr(0xE000 + len(fixed) - 1)

    form = _LITERAL.sub(aside, form)
    whole, dot, part = form.partition(".")
    if (
        len(fixed) > 200
        or whole.count("0") < 2
        or re.search(r"[A-Za-z,%?/]", form)
        or not re.fullmatch(r"[^\d#]*|[0#]*[^\d#]*", part)
    ):
        return None
    decimals = part.count("0") + part.count("#")
    if round(exact, min(decimals, 15)) != exact:
        return None  # the format would hide digits
    digits, _, rest = f"{abs(exact):.{min(decimals, 15)}f}".partition(".")
    out = ""
    places = sum(c in "0#" for c in whole)
    digits = digits.rjust(places, " ")
    extra = len(digits) - places
    at = 0
    for char in whole:
        if char not in "0#":
            out += char
            continue
        take = 1 + (extra if at == 0 else 0)
        for digit in digits[at : at + take]:
            out += ("0" if char == "0" else "") if digit == " " else digit
        at += take
    out += (dot + rest if rest else "") + part.lstrip("0#")
    if value < 0 and alone:  # else the format itself says how "minus" looks
        out = "-" + out
    return "".join(fixed[ord(c) - 0xE000] if 0xE000 <= ord(c) < 0xE000 + len(fixed) else c for c in out).strip()


def _find_pictures(package: Package, ends: dict[str, int]) -> None:
    """Pictures on the sheets and in their page headers. `ends` says how many cells come before the end of each sheet."""
    for number, (title, name) in enumerate(_sheets(package), 1):
        parts: list[tuple[str | None, bool]] = []
        for kind, target in package.rels(name).values():
            if kind == "drawing" and target in package.parts:
                parts += [(part, False) for _, part in used(package, target, package.xml(target))]
            elif kind == "vmlDrawing":  # not always proper XML, so only its list of files is read
                parts += [(part, True) for what, part in package.rels(target).values() if what == "image"]
        at = ends.get(title, max(ends.values(), default=0))
        for n, (part, framed) in enumerate(parts, 1):
            package.pictures.append(Picture(part, f"{title}!picture{n}", at, number, framed))


def _drawings(package: Package, title: str, name: str) -> list[Unit]:
    """Text on a sheet that is not in its cells: boxes, charts and diagrams."""
    out: list[Unit] = []
    for kind, target in package.rels(name).values():
        if kind != "drawing" or target not in package.parts:
            continue
        root = package.xml(target)
        bodies = [n for n in root.iter(etree.Element) if local(n) == "txBody"]
        for number, texts in enumerate(filter(None, map(lines, bodies)), 1):
            out += as_units(f"{title}!box{number}", texts)
        for number, (_, what, texts) in enumerate(drawn(package, target, root), 1):
            out += as_units(f"{title}!{what}{number}", texts)
    return out


def _order(reference: str) -> tuple[int, int]:
    match = re.fullmatch(r"([A-Z]{1,3})(\d{1,7})", reference)
    return (int(match[2]), _column(match[1])) if match else (0, 0)


_PAGE_CODES = re.compile(r'&(?:&|"[^"]*"|\d+|K(?:[0-9A-Fa-f]{6}|\d\d[+-]\d{3})|[A-Za-z])')


def _around_the_page(title: str, root: etree._Element) -> list[Unit]:
    """What the sheet prints above and below its cells."""
    out: list[Unit] = []
    for holder in root.iter(S + "headerFooter"):
        for node in holder:
            for part in re.split("&[LCR]", node.text or ""):
                text = " ".join(_PAGE_CODES.sub(lambda m: "&" if m[0] == "&&" else " ", part).split())
                if any(map(str.isalnum, text)):
                    out.append(Unit(f"{title}!margin{len(out) + 1}", text, ""))
    return out


_CHOICES = ("CheckBox", "Radio", "Drop", "List", "EditBox", "Spin", "Scroll")
_VML_TEXT = re.compile(r"<(?:\w+:)?textbox\b[^>]*>(.*?)</(?:\w+:)?textbox>", re.S | re.I)


def _cell_of(locator: str) -> str:
    """The cell of "Sheet!A1/deleted1", "" for what is in no cell or beside one."""
    title, _, rest = locator.rpartition("!")
    cell, _, more = rest.partition("/")
    return f"{title}!{cell}" if re.fullmatch(r"[A-Z]{1,3}\d+", cell) and not more.startswith("comment") else ""


def _beside(text: etree._Element) -> bool:
    """Whether a text of a sheet has words that do not stand where its words belong."""
    known = [t for t in text.iter(S + "t") if not any(local(a) == "rPh" for a in t.iterancestors())]
    found = "".join("".join(row) for row in passages(text))
    return bool(words(found)) and words("".join(t.text or "" for t in known)) != words(found)


def _account(package: Package, units: list[Unit]) -> None:
    """Names what is on the sheets, or belongs to them, and was not read."""
    _, _, shared = _shared(package)
    strings = ["".join(t.text or "" for t in s.iter(S + "t")).strip() for s in shared]
    read_of = Read(units)
    left = described = 0
    form = any(
        re.search(rb'objectType="(?:%s)"' % "|".join(_CHOICES).encode(), data)
        for name, data in package.parts.items()
        if name.startswith("xl/ctrlProps/")
    )
    sheets = _sheets(package)
    known = {name for _, name in sheets}
    # Also sheets that the list of sheets does not name, for example because the file is damaged.
    others = [n for n in package.parts if re.fullmatch(r"xl/worksheets/[^/]+\.xml", n) and n not in known]
    places = {_cell_of(unit.locator) for unit in units}
    cells = Counter(place.rpartition("!")[0] for place in places if place)
    for title, name in [*sheets, *((None, other) for other in others)]:
        root = package.xml(name)
        filled = 0
        for cell in root.iter(S + "c"):
            value, inside = cell.find(S + "v"), cell.find(S + "is")
            told = (value.text or "").strip() if value is not None else ""
            if cell.get("t") == "s":
                told = strings[int(told)] if told.isdigit() and int(told) < len(strings) else "?" * bool(told)
            elif inside is not None:
                told = "".join(t.text or "" for t in inside.iter(S + "t")).strip()
            filled += bool(told)
        left += max(0, filled - (cells[title] if title is not None else 0))
        for node in root.iterchildren("{*}*"):
            if node.tag not in _NAMED_ELSEWHERE:  # texts outside the cells, such as a header in an element with another name
                left += any(any(map(str.isalpha, "".join(row))) for row in passages(node, _RULES))
        for node in (n for data in root.iter(S + "sheetData") for n in data.iter("{*}*")):
            # A value whose element, or the one around it, has a name that no cell has.
            if not (node.text or "").strip() or (node.tag in (S + "v", S + "f") and node.getparent().tag == S + "c"):
                continue
            around = {local(a) for a in node.iterancestors()}
            left += not around & {"extLst", "rPh"} and not (node.tag == S + "t" and {"c", "is"} <= around)
        described += not filled and title is not None  # its name is all that it says
        for rule in root.iter(S + "dataValidation"):
            described += any((rule.get(a) or "").strip() for a in ("prompt", "promptTitle", "error", "errorTitle"))
    # Words beside those that the cells and the comments take from here, for example in an element with another name.
    for text in shared:
        left += _beside(text)
    # A discussion is stored a second time as one text for old programs. That one is not read.
    talks = [n for n in package.parts if n.startswith("xl/threadedComments/")]
    for name in talks or [n for n in package.parts if re.fullmatch(r"xl/comments[^_]*\.xml", n)]:
        left += read_of.without(passages(package.xml(name), _AUTHORS))
    for name, data in package.parts.items():
        if re.fullmatch(r"xl/drawings/[^/]+\.xml", name):
            root = package.xml(name)
            described += told_of_pictures(root)
            left += read_of.without(passages(root))
        elif name.endswith(".vml"):  # the captions of older buttons and boxes; those of comments are empty
            found = _VML_TEXT.findall(data.decode("utf-8", "replace"))
            left += read_of.without([re.sub(r"<[^>]*>", " ", text)] for text in found)
    left += read_of.of_charts(package)
    if form:
        package.notices.add("form_not_read")
    if left:
        package.notices.add("text_not_read", count=left)
    if described:
        package.notices.add("descriptions_not_read", count=described)


def _comments(package: Package, sheet: str) -> dict[str, list[str]]:
    """What people wrote beside the cells, by cell. A discussion is stored twice: whole, and as one text for old programs."""
    old: dict[str, list[str]] = {}
    new: dict[str, list[str]] = {}
    for kind, target in package.rels(sheet).values() if sheet else []:
        if kind not in ("comments", "threadedComment") or target not in package.parts:
            continue
        for node in package.xml(target).iter(etree.Element):
            if local(node) == "comment":
                parts = [t.text or "" for t in node.iter(S + "t") if not any(local(a) == "rPh" for a in t.iterancestors())]
                old.setdefault(node.get("ref") or "", []).append("".join(parts))
            elif local(node) == "threadedComment":
                new.setdefault(node.get("ref") or "", []).append("".join(t.text or "" for t in node if local(t) == "text"))
    return {place: [t for t in texts if t.strip()] for place, texts in {**old, **new}.items() if place}


def _notes(title: str, place: str, texts: list[str]) -> list[Unit]:
    return [Unit(f"{title}!{place}/comment{n}", text.strip(), "") for n, text in enumerate(texts, 1)]


def _ranges(numbers: set[int], filled: set[int]) -> list[str]:
    """Numbers in a row as "4-9", where at least one of them has content."""
    out = []
    first = last = 0
    for number in [*sorted(numbers), 0]:
        if last and number == last + 1:
            last = number
            continue
        if last and any(first <= n <= last for n in filled):
            out.append(f"{first}-{last}" if last > first else str(first))
        first = last = number
    return out


def _hidden(package: Package, units: Iterable[Unit] = ()) -> None:
    """Names the sheets, rows and columns with content that Excel does not show. Sheets by number, because a name is content.
    What stands there carries a flag, so that an export can say it beside the text, and with the name of the sheet."""
    unseen: dict[str, tuple[set[int], set[int]] | None] = {}  # rows and columns by the name of the sheet; None: all of it
    names = dict(_sheets(package)) | dict(_sheets(package, "chartsheet"))
    places: list[str] = []
    for number, node in enumerate(package.xml(_main(package)).iter(S + "sheet"), 1):
        name = names.get(node.get("name") or "")
        if name is None:
            continue
        root = package.xml(name)
        rows: set[int] = set()
        filled_rows: set[int] = set()
        filled_columns: set[int] = set()
        for at, row in enumerate(root.iter(S + "row"), 1):
            here = int(row.get("r") or at) if (row.get("r") or "1").isdigit() else at
            cells = [c for c in row if any((n.text or "").strip() for n in c.iter(S + "v", S + "t"))]
            if cells:
                filled_rows.add(here)
                filled_columns.update(_order(c.get("r") or "")[1] for c in cells)
            if row.get("hidden") in ("1", "true") or (row.get("ht") or "1").strip("0.") == "":
                rows.add(here)
        if node.get("state") in ("hidden", "veryHidden"):
            if filled_rows or local(root) != "worksheet":
                places.append(f"sheet{number}")
            unseen[node.get("name") or ""] = None
            continue
        columns: set[int] = set()
        for column in root.iter(S + "col"):
            if column.get("hidden") in ("1", "true") or (column.get("width") or "1").strip("0.") == "":
                low, high = int(column.get("min") or 0), int(column.get("max") or 0)
                columns.update(n for n in range(low, min(high, 16_384) + 1))
        unseen[node.get("name") or ""] = (rows, columns)
        places += [f"sheet{number}/rows{r}" for r in _ranges(rows, filled_rows)]
        places += [f"sheet{number}/columns{r}" for r in _ranges(columns, filled_columns)]
    if not places:
        return
    package.notices.add("hidden_content", places=places)
    for unit in units:
        sheet, _, cell = unit.locator.rpartition("!")
        where = unseen.get(sheet, (set(), set()))
        row, column = _order(cell.partition("/")[0])
        if where is None or row in where[0] or column in where[1]:
            unit.flags.append("hidden_in_file")


_RANGE = re.compile(r"\$?([A-Z]{0,3})\$?(\d{0,7})(?::\$?([A-Z]{0,3})\$?(\d{0,7}))?")
_MOST_RANGES = 300
_HARD_TO_SEE = 40  # of 255: how little letters differ from what is behind them


_ONLY_COLOURS = {"colorScale", "dataBar", "iconSet"}


def _spans(places: Iterable[str]) -> list[tuple[int, int, int, int]]:
    """First row, last row, first column and last column of each range."""
    out = []
    for place in dict.fromkeys(places):
        if match := _RANGE.fullmatch(place):
            a, b, c, d = match.groups()
            c, d = (c, d) if c or d else (a, b)
            out.append((int(b or 1), int(d or 1 << 21), _column(a) if a else 0, _column(c) if c else 1 << 15))
    if len(out) > _MOST_RANGES:
        some = list(zip(*out, strict=True))
        out = [(min(some[0]), max(some[1]), min(some[2]), max(some[3]))]
    return out


def _by_rule(package: Package, sheet: str, own: set[str | None]) -> tuple[list, list]:
    """Where a sheet has rules for the looks of its cells, and where these only add bars, signs or a scale of colours. `own`:
    the kinds of tables that this workbook brings along."""
    rules, colours = [], []
    for node in package.xml(sheet).iter("{*}conditionalFormatting"):
        places = (node.get("sqref") or "").split() + [p for n in node.iter("{*}sqref") for p in (n.text or "").split()]
        for rule in node.iter("{*}cfRule"):
            bare = any(n.get("showValue") in ("0", "false") for n in rule.iter("{*}dataBar", "{*}iconSet"))
            (colours if rule.get("type") in _ONLY_COLOURS and not bare else rules).extend(places)
    for kind, target in package.rels(sheet).values() if own else ():
        if kind == "table" and target in package.parts:
            table = package.xml(target)
            if any(info.get("name") in own for info in table.iter(S + "tableStyleInfo")):
                rules.append(table.get("ref") or "")
    return _spans(rules), _spans(colours)


class _Colours:
    """The colours of a workbook, as red, green and blue."""

    def __init__(self, package: Package, styles: etree._Element) -> None:
        name = next((n for n in package.parts if re.fullmatch(r"xl/theme/theme\d*\.xml", n)), None)
        scheme = next(package.xml(name).iter("{*}clrScheme"), None) if name else None
        found = [one[0].get("lastClr") or one[0].get("val") for one in scheme if len(one)] if scheme is not None else []
        found = found if len(found) > 1 else ["000000", "FFFFFF"]
        self.theme = [found[1], found[0], *(found[2:4][::-1]), *found[4:]]  # Excel counts light before dark
        self.fills = [self._fill(one) for one in styles.iterfind(f"{S}fills/{S}fill")]
        fonts = [self.of(one.find(S + "color")) for one in styles.iterfind(f"{S}fonts/{S}font")]
        self.back: list[tuple[int, ...] | None] = []  # of each format of a cell
        self.faint: set[int] = set()  # formats whose letters look like what is behind them
        for n, form in enumerate(styles.iterfind(f"{S}cellXfs/{S}xf")):
            self.back.append(self._one(self.fills, form.get("fillId")))
            if self.alike(self._one(fonts, form.get("fontId")), self.back[n]):
                self.faint.add(n)

    @staticmethod
    def _one(some: list, number: str | None) -> tuple[int, ...] | None:
        at = int(number) if (number or "").isdigit() else 0
        return some[at] if at < len(some) else None

    def _fill(self, fill: etree._Element) -> tuple[int, ...] | None:
        pattern = fill.find(S + "patternFill")
        if pattern is None:
            return None  # from one colour to another
        return self.of(pattern.find(S + "fgColor")) if pattern.get("patternType") == "solid" else (255, 255, 255)

    def of(self, colour: etree._Element | None) -> tuple[int, ...] | None:
        """None: nobody can say. Without a colour, letters are black."""
        from openpyxl.styles.colors import COLOR_INDEX

        if colour is None:
            return 0, 0, 0
        said, number = colour.get("rgb"), colour.get("theme") or colour.get("indexed") or ""
        if said is None and number.isdigit():
            some = self.theme if colour.get("theme") else [*COLOR_INDEX[:64], "000000", "FFFFFF"]
            said = some[int(number)] if int(number) < len(some) else None
        if not re.fullmatch(r"(?:[0-9A-Fa-f]{2})?[0-9A-Fa-f]{6}", said or ""):
            return (0, 0, 0) if colour.get("auto") else None
        try:
            tint = float(colour.get("tint") or 0)
        except ValueError:
            tint = 0.0
        parts = (int((said or "")[-6:][n : n + 2], 16) for n in (0, 2, 4))
        return tuple(round(p * (1 + tint) if tint < 0 else p + (255 - p) * tint) for p in parts)

    @staticmethod
    def alike(a: tuple[int, ...] | None, b: tuple[int, ...] | None) -> bool:
        if a is None or b is None:
            return False
        return max(abs(p - q) for p, q in zip(a, b, strict=True)) <= _HARD_TO_SEE or hard_to_see(a, b)

    def blends(self, name: str | None, form: str | None) -> bool:
        """Whether the colour that a number format names is hard to see in a cell with this format."""
        from openpyxl.styles.colors import COLOR_INDEX

        number = re.fullmatch(r"colou?r *(\d+)", name or "")
        if number:
            ink = self.of(etree.Element("none", rgb=COLOR_INDEX[int(number[1]) + 7])) if 0 < int(number[1]) < 57 else None
        else:
            ink = _NAMED_COLOURS.get(name or "")
        at = int(form) if (form or "").isdigit() else 0
        return self.alike(ink, self.back[at] if at < len(self.back) else (255, 255, 255))

    def unseen(self, cell: etree._Element, words: etree._Element | None) -> bool:
        """Whether letters of a cell have nearly the colour behind them."""
        number = int(cell.get("s") or 0) if (cell.get("s") or "0").isdigit() else 0
        own = list(words.iterfind(f"{S}r/{S}rPr/{S}color")) if words is not None else []
        behind = self.back[number] if number < len(self.back) else (255, 255, 255)
        return any(self.alike(self.of(c), behind) for c in own) or number in self.faint


def _conditional(package: Package, units: Iterable[Unit]) -> None:
    """Names the cells that a rule can strike out, hide or show with other words, those whose letters have the colour behind them,
    and those with a format that is not on the list of the harmless ones (_odd_format). Whether a rule holds is for Excel to work
    out. Bars, signs and scales of colours are only mentioned."""
    name = next((t for kind, t in package.rels(_main(package)).values() if kind == "styles" and t in package.parts), None)
    styles = package.xml(name) if name else etree.Element("none")
    colours = _Colours(package, styles)
    own = {style.get("name") for style in styles.iter(S + "tableStyle")}
    names = dict(_sheets(package))
    shared = _shared(package)[2]
    found: dict[str, tuple[int, list, list, set[str]]] = {}
    forms: dict[str, dict[str, str]] = {}  # the number of the format of each cell
    for number, node in enumerate(package.xml(_main(package)).iter(S + "sheet"), 1):
        if sheet := names.get(title := node.get("name") or ""):
            root = package.xml(sheet)
            typed = {place: words for place, _, words in _text_cells(root, shared)}
            faint = {c.get("r") or "" for c in root.iter(S + "c") if colours.unseen(c, typed.get(c.get("r") or ""))}
            found[title] = number, *_by_rule(package, sheet, own), faint
            forms[title] = {c.get("r") or "": c.get("s") or "0" for c in root.iter(S + "c")}
    cells: tuple[set, set] = set(), set()
    for unit in units:
        title, _, cell = _cell_of(unit.locator).rpartition("!")
        if title not in found or not cell:
            continue
        row, column = _order(cell)
        number, rules, scales, faint = found[title]
        kind, stored = package.formats.get(f"{title}!{cell}", ("", ""))
        if kind == "unseen" or colours.blends(kind, forms[title].get(cell)):
            unit.flags += [HIDDEN] if HIDDEN not in unit.flags else []
            unit.plain, unit.words = (stored, None) if "/" not in unit.locator else (unit.plain, unit.words)

        def within(some: list, row: int = row, column: int = column) -> bool:
            return any(a <= row <= b and c <= column <= d for a, b, c, d in some)

        if kind or cell in faint or within(rules):
            unit.flags.append(COMPARE)
            cells[0].add((number, row, cell))
        elif within(scales):
            cells[1].add((number, row, cell))
    for code, some in zip(("cells_not_decided", "cell_colours_not_read"), cells, strict=True):
        if some:
            sheets = sorted({number for number, *_ in some})
            rows = {n: {row for number, row, _ in some if number == n} for n in sheets}
            places = [f"sheet{n}/rows{r}" for n in sheets for r in _ranges(rows[n], rows[n])]
            package.notices.add(code, count=len(some), places=places[:200])


def _without_result(package: Package) -> int:
    """Formula cells for which the file holds no result, because no spreadsheet program has worked them out yet. Some programs
    write 0 for all of them and ask Excel to work them out when the file is opened."""
    count = zeros = others = 0
    for _, name in _sheets(package):
        for cell in package.xml(name).iter(S + "c"):
            if cell.find(S + "f") is None:
                continue
            value = cell.find(S + "v")
            if value is None or (not value.text and cell.get("t") != "str"):
                count += 1
            elif value.text == "0" and cell.get("t") in (None, "n"):
                zeros += 1
            else:
                others += 1
    calc = package.xml(_main(package)).find(S + "calcPr")
    if calc is None or calc.get("fullCalcOnLoad") not in ("1", "true"):
        return count
    return count + (zeros if not others or calc.get("calcId") == _WRITERS else 0)


def read(package: Package) -> list[Unit]:
    """Every filled cell with the value a reader sees, numbers and formula results included."""
    import openpyxl
    from openpyxl.cell.rich_text import CellRichText, TextBlock
    from openpyxl.worksheet import _read_only, _reader

    out: list[Unit] = []
    crossed = 0
    ends: dict[str, int] = {}
    parts = dict(_sheets(package))
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        _read_only.WorkSheetParser = partial(_reader.WorkSheetParser, rich_text=True)  # text written into the cell itself
        source = open(package.path, "rb")  # noqa: SIM115 - given a name, openpyxl insists on an .xlsx ending
        book = openpyxl.load_workbook(source, read_only=True, data_only=True, keep_links=False, rich_text=True)
        book._date_formats, book._timedelta_formats = set(), set()  # it would go by the first part of a format
        for sheet in book.worksheets:
            with contextlib.suppress(AttributeError):
                sheet.reset_dimensions()  # the size a file claims can be a lie
            notes = _comments(package, parts.get(sheet.title, ""))
            for row in sheet.iter_rows():
                for cell in row:
                    if cell.value is None:
                        continue
                    value = cell.value
                    place = f"{sheet.title}!{cell.coordinate}"
                    if isinstance(value, CellRichText):
                        value = "".join(
                            struck(str(part)) if isinstance(part, TextBlock) and part.font.strike else clean(str(part))
                            for part in value
                        )
                    value, form = _by_its_section(value, cell.number_format or "", book.epoch)
                    odd = _odd_format(value, form)
                    text, full = odd[:2] if odd else _shown(value, form)
                    if odd:
                        package.formats[place] = odd[2], full or text
                    if cell.font.strike:
                        text = struck(text)
                    now, before = now_and_before(text)
                    if now != before:
                        crossed += 1
                        out += versions(place, now, "", before)
                        out += _notes(sheet.title, cell.coordinate, notes.pop(cell.coordinate, []))
                    elif text:
                        words = changed(text, full, "stored_value", disputed=False)[0] if full is not None else None
                        out.append(Unit(place, text, "", words))
                        out += _notes(sheet.title, cell.coordinate, notes.pop(cell.coordinate, []))
                        if len(out) > MAX_CELLS:
                            raise TOO_MANY
            for at in sorted(notes, key=_order):  # beside empty cells
                out += _notes(sheet.title, at, notes[at])
            out += _drawings(package, sheet.title, parts.get(sheet.title, ""))
            if sheet.title in parts:
                out += _around_the_page(sheet.title, package.xml(parts[sheet.title]))
            ends[sheet.title] = len(out)
        book.close()
        source.close()
    for title, name in _sheets(package, "chartsheet"):
        out += _drawings(package, title, name) + _around_the_page(title, package.xml(name))
    package.unread = sum(count_embedded(package.xml(name)) for _, name in _sheets(package))
    _find_pictures(package, ends)
    unclaimed(package, len(out))
    _account(package, out)
    missing = _without_result(package)
    if missing:
        package.notices.add("formula_results_missing", cells=missing)
    if crossed:
        package.notices.add("struck_out", count=crossed)
    _hidden(package, out)
    _conditional(package, out)
    _warn(package)
    return out


def write(package: Package, translations: dict[str, str], language: str) -> None:
    sheets = _sheets(package)
    shared_name, shared_root, shared = _shared(package)
    # A style may also be used by numbers or formulas. Change only translated text cells.
    style_file = None
    if language in ("ar", "ur"):
        style_file = next((t for k, t in package.rels(_main(package)).values() if k == "styles" and t in package.parts), None)
    styles = package.xml(style_file) if style_file else None
    formats = styles.find(S + "cellXfs") if styles is not None else None
    original = list(formats) if formats is not None else []
    rtl: dict[int, str] = {}
    made: dict[tuple[int, str], int] = {}
    total = len(shared)
    for title, name in sheets:
        root = package.xml(name)
        headers = _table_headers(package, name)
        tables: dict[str, etree._Element] = {}
        touched = False
        for ref, cell, node in list(_text_cells(root, shared)):
            translated = translations.get(f"{title}!{ref}")
            if translated is None:
                continue
            touched = True
            if formats is not None:
                index = int(cell.get("s", "0"))
                if index not in rtl and 0 <= index < len(original) and len(formats) < 65_490:
                    style = deepcopy(original[index])
                    align = style.find(S + "alignment")
                    if align is None:
                        align = etree.Element(S + "alignment")
                        style.insert(0, align)
                    align.set("readingOrder", "2")
                    align.set("horizontal", "right")
                    style.set("applyAlignment", "1")
                    rtl[index] = str(len(formats))
                    formats.append(style)
                if index in rtl:
                    cell.set("s", rtl[index])
            if ref in headers:
                # Excel calls the file damaged when a table heading and its cell differ.
                part, number = headers[ref]
                table = tables.setdefault(part, package.xml(part))
                columns = list(table.iter(S + "tableColumn"))
                taken = {(c.get("name") or "").casefold() for i, c in enumerate(columns) if i != number}
                base = " ".join(strip(translated).split())
                translated, n = base, 2
                while translated.casefold() in taken:
                    translated, n = f"{base} {n}", n + 1
                columns[number].set("name", translated)
            if cell.get("t") == "inlineStr":
                _write(node, translated)
                continue
            assert shared_root is not None
            key = (id(node), translated)
            if key not in made:
                # A new string, because other cells may still need the old one.
                copy = deepcopy(node)
                _write(copy, translated)
                shared_root.append(copy)
                made[key] = total
                total += 1
            cell.find(S + "v").text = str(made[key])
        for part, table in tables.items():
            package.put(part, table)
        if touched:
            package.put(name, root)
    if rtl and style_file and styles is not None and formats is not None:
        formats.set("count", str(len(formats)))
        package.put(style_file, styles)
    if made and shared_name and shared_root is not None:
        for attribute in ("count", "uniqueCount"):
            shared_root.attrib.pop(attribute, None)
        package.put(shared_name, shared_root)
        # Formulas that show translated cells are worked out again when the file is opened.
        main = _main(package)
        book = package.xml(main)
        calc = book.find(S + "calcPr")
        if calc is not None:
            calc.set("fullCalcOnLoad", "1")
            package.put(main, book)
