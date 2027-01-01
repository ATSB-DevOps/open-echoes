"""Which cells of a workbook its formulas, conditional formats, lists and filters compare. If the text of one of them became
another one, a result could change. So these cells keep their text."""

from __future__ import annotations

import re
from bisect import bisect_left, bisect_right
from collections.abc import Iterable, Iterator
from dataclasses import dataclass, field

_MOST_ROWS, _MOST_COLUMNS = 1_048_576, 16_384
_MOST_PATTERNS = 200
_ANY = ".*"  # what is compared with a text that is not known
_SHOW, _COMPARE = "show", "compare"

Box = tuple[str, int, int, int, int]  # sheet, first row, last row, first column, last column


@dataclass
class Node:
    """A part of a formula. kind: text, number, range, call, sign (an operator) or list."""

    kind: str
    value: str = ""
    parts: list[Node] = field(default_factory=list)


class Unread(Exception):
    """A formula that cannot be taken apart."""


_STRENGTH = {**dict.fromkeys(("=", "<>", "<", ">", "<=", ">="), 1), "&": 2, "+": 3, "-": 3, "*": 4, "/": 4, "^": 5}
_STRENGTH |= dict.fromkeys((":", ",", " "), 6)


def parsed(formula: str) -> Node:
    from openpyxl.formula import Tokenizer

    try:
        tokens = Tokenizer("=" + formula.strip().removeprefix("=")).items
    except Exception as exc:  # the tokenizer raises whatever comes
        raise Unread from exc
    at = 0

    def peek():
        return tokens[at] if at < len(tokens) else None

    def one() -> Node:
        nonlocal at
        token = peek()
        if token is None:
            raise Unread
        at += 1
        if token.type == "WHITE-SPACE":
            return one()
        if token.type == "OPERATOR-PREFIX":
            return Node("sign", token.value, [one()])
        if token.type == "OPERAND":
            if token.subtype == "TEXT":
                return behind(Node("text", token.value[1:-1].replace('""', '"')))
            return behind(Node("range" if token.subtype == "RANGE" else "number", token.value))
        if token.subtype == "OPEN":
            kind = {"FUNC": "call", "PAREN": "paren", "ARRAY": "list", "ARRAYROW": "list"}.get(token.type)
            if kind is None:
                raise Unread
            parts: list[Node] = []
            while True:
                skip()
                nxt = peek()
                if nxt is None:
                    raise Unread
                if nxt.subtype == "CLOSE":
                    at += 1
                    break
                if nxt.type == "SEP":
                    at += 1
                    before = tokens[at - 2]
                    if before.type == "SEP" or before.subtype == "OPEN":
                        parts.append(Node("number"))  # left empty
                    continue
                parts.append(expression(0))
            if kind == "paren":
                if len(parts) != 1:
                    raise Unread
                return behind(parts[0])
            return behind(Node(kind, token.value.rstrip("(").upper(), parts))
        raise Unread

    def skip() -> None:
        nonlocal at
        while (nxt := peek()) is not None and nxt.type == "WHITE-SPACE":
            at += 1

    def behind(node: Node) -> Node:
        nonlocal at
        while (nxt := peek()) is not None and nxt.type == "OPERATOR-POSTFIX":
            at += 1
            node = Node("sign", "%", [node])
        return node

    def expression(least: int) -> Node:
        nonlocal at
        left = one()
        while True:
            skip()
            nxt = peek()
            if nxt is None or nxt.type != "OPERATOR-INFIX" or _STRENGTH.get(nxt.value.strip() or " ", 9) < max(least, 1):
                if nxt is not None and nxt.type not in ("OPERATOR-INFIX", "SEP") and nxt.subtype != "CLOSE":
                    raise Unread
                return left
            at += 1
            left = Node("sign", nxt.value.strip() or " ", [left, expression(_STRENGTH.get(nxt.value.strip() or " ", 9) + 1)])

    whole = expression(0)
    if at != len(tokens):
        raise Unread
    return whole


def letters(name: str) -> int:
    value = 0
    for char in name.upper():
        value = value * 26 + ord(char) - 64
    return value


_CELL = re.compile(r"(\$?)([A-Za-z]{1,3})(\$?)(\d{1,7})")
_COLUMNS = re.compile(r"(\$?)([A-Za-z]{1,3}):(\$?)([A-Za-z]{1,3})")
_ROWS = re.compile(r"(\$?)(\d{1,7}):(\$?)(\d{1,7})")
_COLUMN_OF = re.compile(r"([^\W\d][\w.]*)?\[(.*)\]", re.S)


def place_of(text: str) -> tuple[int, int, int, int] | None:
    """The first and last row and column of A1 or A1:B2."""
    ends = [_CELL.fullmatch(part) for part in text.split(":")]
    if len(ends) > 2 or None in ends:
        return None
    rows, columns = [int(m[4]) for m in ends if m], [letters(m[2]) for m in ends if m]
    return min(rows), max(rows), min(columns), max(columns)


@dataclass
class Table:
    name: str
    sheet: str
    box: tuple[int, int, int, int]
    columns: list[str]


@dataclass
class Home:
    """Where a formula stands, for what it says relative to its cell, and how far it was filled down and to the right."""

    sheet: str
    row: int = 1
    column: int = 1
    down: int = 0
    right: int = 0


class _Places:
    """Rows of columns of sheets, joined, so that a cell is found at once."""

    def __init__(self) -> None:
        self.rows: dict[tuple[str, int], list[tuple[int, int]]] = {}
        self.ready: dict[tuple[str, int], tuple[list[int], list[int]]] = {}
        self.wide: list[Box] = []

    def add(self, box: Box) -> None:
        sheet, a, b, c, d = box
        if d - c > 200:
            self.wide.append(box)
            return
        for column in range(c, d + 1):
            self.rows.setdefault((sheet, column), []).append((a, b))
        self.ready.clear()

    def __contains__(self, cell: tuple[str, int, int]) -> bool:
        sheet, row, column = cell
        if any(s == sheet and a <= row <= b and c <= column <= d for s, a, b, c, d in self.wide):
            return True
        key = sheet, column
        if key not in self.rows:
            return False
        if key not in self.ready:
            starts: list[int] = []
            ends: list[int] = []
            for a, b in sorted(self.rows[key]):
                if ends and a <= ends[-1] + 1:
                    ends[-1] = max(ends[-1], b)
                else:
                    starts.append(a)
                    ends.append(b)
            self.ready[key] = starts, ends
        starts, ends = self.ready[key]
        at = bisect_right(starts, row) - 1
        return at >= 0 and row <= ends[at]


# Functions for which the words of a cell count for nothing but being there.
_COUNTS_NO_WORDS = frozenset(
    """
    SUM SUMPRODUCT PRODUCT COUNT COUNTA COUNTBLANK AVERAGE AVERAGEA MIN MAX MINA MAXA MEDIAN STDEV STDEV.S STDEV.P
    STDEVP VAR VAR.S VAR.P VARP LARGE SMALL SUBTOTAL AGGREGATE ROUND ROUNDUP ROUNDDOWN MROUND CEILING FLOOR INT ABS
    MOD POWER SQRT TRUNC ISBLANK ISTEXT ISNONTEXT ISNUMBER ISERROR ISERR ISNA ISLOGICAL ISFORMULA NOT AND OR XOR N ROW
    COLUMN ROWS COLUMNS AREAS NA TRUE FALSE PI RAND RANDBETWEEN TODAY NOW DATE YEAR MONTH DAY HOUR MINUTE SECOND
    WEEKDAY WEEKNUM EDATE EOMONTH DAYS NETWORKDAYS NETWORKDAYS.INTL WORKDAY DATEDIF PMT IPMT PPMT PV FV NPER RATE NPV
    IRR SIGN EXP LN LOG LOG10 SUMSQ PERCENTILE PERCENTILE.INC QUARTILE QUARTILE.INC RANK RANK.EQ RANK.AVG CORREL SLOPE
    INTERCEPT FORECAST TREND SEQUENCE TYPE
    """.split()  # noqa: SIM905
)
# Functions that show what their cells say, more or less as it is.
_SHOWS = frozenset(
    """
    CONCATENATE CONCAT TEXTJOIN T TEXT UPPER LOWER PROPER TRIM CLEAN HYPERLINK IFERROR IFNA SINGLE ANCHORARRAY
    TRANSPOSE TAKE DROP VSTACK HSTACK TOCOL TOROW CHOOSECOLS CHOOSEROWS
    """.split()  # noqa: SIM905
)
_SAME_WORDS = {"UPPER", "LOWER", "PROPER", "TRIM", "T"}  # what is equal stays equal, whatever the case
_FAR = {"INDIRECT", "OFFSET"}  # which cells they mean is only known when they are worked out


def _wild(text: str) -> str:
    """A search text of Excel, with its * and ?, as a regular expression."""
    out, n = "", 0
    while n < len(text):
        char = text[n]
        if char == "~" and text[n + 1 : n + 2] in ("*", "?", "~"):
            out, n = out + re.escape(text[n + 1]), n + 2
            continue
        out += {"*": ".*", "?": "."}.get(char) or re.escape(char)
        n += 1
    return out


def _number(text: str) -> bool:
    return bool(re.fullmatch(r"\s*[-+(]?[$€£]?\s*[\d.,/:\s-]*\d[\d.,/:\s-]*%?\)?\s*", text))


class Compared:
    """What the formulas of a workbook compare. `cells`: the formula of each cell that has one."""

    def __init__(self, sheets: list[str], tables: list[Table], names: dict[tuple[str, str], str]) -> None:
        self.sheets = {name.casefold(): name for name in sheets}
        self.tables = {table.name.casefold(): table for table in tables}
        self.names = {(sheet, name.casefold()): text for (sheet, name), text in names.items()}  # "" for the whole workbook
        self.whole = _Places()  # these keep their text, whatever it is
        self.found: dict[str, _Places] = {}  # these keep it where it fits the expression, and no other text may come to fit it
        self.unread: list[Home] = []  # where something stands that cannot be judged
        self._boxes: list[Box] = []
        self._known: set[tuple] = set()
        self._parsed: dict[str, Node | None] = {}
        self._lost = False

    # Taking in ------------------------------------------------------------------------------------------------------------------

    def take(self, formula: str, home: Home, how: str = _SHOW) -> None:
        """Goes through one formula."""
        self._lost = False
        node = self._node(formula)
        if node is None:
            self._lost = True  # and the words that stand in it count everywhere
            for literal in re.findall(r'"((?:[^"]|"")*)"', formula):
                self._everywhere(literal.replace('""', '"'))
        else:
            self._visit(node, how, home, 0)
        self.unread += [home] * self._lost

    def cells(self, box: Box, pattern: str = _ANY) -> None:
        """These cells are compared with a pattern."""
        if pattern not in self.found and len(self.found) >= _MOST_PATTERNS:
            pattern = _ANY  # as many expressions take too long to look for: these cells keep their text
        if (box, pattern) in self._known:
            return
        self._known.add((box, pattern))
        (self.whole if pattern == _ANY else self.found.setdefault(pattern, _Places())).add(box)
        self._boxes.append(box)

    def criterion(self, boxes: Iterable[Box], text: str) -> None:
        for pattern in self._patterns(text):
            for box in boxes:
                self.cells(box, pattern)

    def close(self, formulas: dict[tuple[str, int, int], tuple[str, Home]]) -> None:
        """Where a cell that is compared holds a formula, what it is made of counts as well."""
        left: dict[str, dict[int, list[int]]] = {}  # the rows of each column with a formula that was not looked at yet
        for sheet, row, column in sorted(formulas):
            left.setdefault(sheet, {}).setdefault(column, []).append(row)
        while self._boxes:
            boxes, self._boxes = self._boxes, []
            for sheet, a, b, c, d in boxes:
                columns = left.get(sheet, {})
                for column in list(columns) if d - c > len(columns) else [n for n in range(c, d + 1) if n in columns]:
                    if not c <= column <= d:
                        continue
                    rows = columns[column]
                    start, end = bisect_left(rows, a), bisect_right(rows, b)
                    here, rows[start:end] = rows[start:end], []
                    for row in here:
                        self.take(*formulas[sheet, row, column], how=_COMPARE)

    # Asking ---------------------------------------------------------------------------------------------------------------------

    def patterns(self, sheet: str, row: int, column: int) -> list[str]:
        """The expressions that a cell is compared with. Its text may neither lose nor gain one of them."""
        if (sheet, row, column) in self.whole:
            return [_ANY]
        return [pattern for pattern, places in self.found.items() if (sheet, row, column) in places]

    # Reading --------------------------------------------------------------------------------------------------------------------

    def _node(self, formula: str) -> Node | None:
        if formula not in self._parsed:
            try:
                self._parsed[formula] = parsed(formula)
            except (Unread, RecursionError):
                self._parsed[formula] = None
        return self._parsed[formula]

    def _everywhere(self, text: str) -> None:
        """A word that is compared with cells nobody knows: it counts in all of them."""
        for pattern in self._patterns(text):
            if pattern == _ANY:
                self._lost = True
                continue
            for sheet in self.sheets.values():
                self.cells((sheet, 1, _MOST_ROWS, 1, _MOST_COLUMNS), pattern)

    @staticmethod
    def _patterns(text: str) -> list[str]:
        """What a criterion asks of the words of a cell. No translation empties a cell or changes a number."""
        sign, words = re.fullmatch(r"(<>|>=|<=|=|<|>)?(.*)", text, re.S).groups()  # type: ignore[union-attr]
        if not words or _number(words):
            return []
        if sign in ("<", ">", "<=", ">="):
            return [_ANY]  # the order of the alphabet
        if words.replace("*", "") in ("", "?"):
            return []  # any text at all
        return list(dict.fromkeys((_wild(words.strip()), re.escape(words.strip()))))

    def _boxes_of(self, text: str, home: Home) -> tuple[list[Box], Node | None] | None:
        """The cells that an operand names, or the formula behind a name. None: not known."""
        text = text.strip().lstrip("@").rstrip("#")
        sheet, _, rest = text.rpartition("!")
        if sheet:
            sheet = sheet.strip("'").replace("''", "'")
            if "[" in sheet:
                return [], None  # another file, of which nothing is translated here
            if sheet.casefold() not in self.sheets:
                known = [name.casefold() for name in sheet.split(":")]
                order = list(self.sheets)
                if len(known) != 2 or any(name not in order for name in known):
                    return None
                a, b = sorted(map(order.index, known))
                boxes = [self._area(rest, self.sheets[name], home) for name in order[a : b + 1]]
                return None if None in boxes else ([box for box in boxes if box], None)
        name = self.sheets[sheet.casefold()] if sheet else home.sheet
        if box := self._area(rest, name, home):
            return [box], None
        said = self.names.get((name, rest.casefold()), self.names.get(("", rest.casefold())))
        if said is not None:
            node = self._node(said)
            return ([], node) if node else None
        if rest.casefold() in self.tables:
            table = self.tables[rest.casefold()]
            return [(table.sheet, *table.box)], None
        if (part := _COLUMN_OF.fullmatch(rest)) and (boxes := self._of_table(part[1], part[2], home)):
            return boxes, None
        return None

    def _of_table(self, name: str | None, inside: str, home: Home) -> list[Box] | None:
        table = self.tables.get((name or "").casefold())
        if table is None and not name:
            here = (home.row, home.column)
            table = next(
                (
                    t
                    for t in self.tables.values()
                    if t.sheet == home.sheet and t.box[0] <= here[0] <= t.box[1] and t.box[2] <= here[1] <= t.box[3]
                ),
                None,
            )
        if table is None:
            return None
        columns = [column.casefold() for column in table.columns]
        said = re.findall(r"\[([^\[\]]*)\]", inside) or [inside]
        said = [re.sub(r"'(.)", r"\1", part).strip().lstrip("@").casefold() for part in said]
        known = [columns.index(part) for part in said if part in columns]
        if any(part and not part.startswith("#") and part not in columns for part in said):
            return None
        a, b, c, d = table.box
        return [(table.sheet, a, b, c + min(known), c + max(known))] if known else [(table.sheet, a, b, c, d)]

    @staticmethod
    def _area(text: str, sheet: str, home: Home) -> Box | None:
        def spread(value: int, fixed: str, more: int, most: int) -> tuple[int, int]:
            return (value, value) if fixed else (value, min(value + more, most))

        if m := _COLUMNS.fullmatch(text):
            ends = [spread(letters(m[n + 1]), m[n], home.right, _MOST_COLUMNS) for n in (1, 3)]
            return sheet, 1, _MOST_ROWS, min(ends)[0], max(b for _, b in ends)
        if m := _ROWS.fullmatch(text):
            ends = [spread(int(m[n + 1]), m[n], home.down, _MOST_ROWS) for n in (1, 3)]
            return sheet, min(ends)[0], max(b for _, b in ends), 1, _MOST_COLUMNS
        cells = [_CELL.fullmatch(part) for part in text.split(":")]
        if len(cells) > 2 or None in cells:
            return None
        rows = [spread(int(m[4]), m[3], home.down, _MOST_ROWS) for m in cells if m]
        columns = [spread(letters(m[2]), m[1], home.right, _MOST_COLUMNS) for m in cells if m]
        if any(not 0 < a <= _MOST_ROWS for a, _ in rows) or any(not 0 < a <= _MOST_COLUMNS for a, _ in columns):
            return None
        return sheet, min(rows)[0], max(b for _, b in rows), min(columns)[0], max(b for _, b in columns)

    # Judging --------------------------------------------------------------------------------------------------------------------

    def _visit(self, node: Node, how: str, home: Home, depth: int) -> None:
        """`how`: whether a change of the words that this part gives changes a result (_COMPARE) or only shows (_SHOW)."""
        if depth > 40:
            self._lost = True
        elif node.kind == "range":
            found = self._boxes_of(node.value, home)
            if how == _COMPARE:
                self._lost = self._lost or found is None
                for box in found[0] if found else []:
                    self.cells(box)
            if found and found[1] is not None:
                self._visit(found[1], how, home, depth + 1)
        elif node.kind == "list":
            for part in node.parts:
                self._visit(part, how, home, depth + 1)
        elif node.kind == "sign":
            if node.value in ("=", "<>", "<", ">", "<=", ">=") and len(node.parts) == 2:
                self._held_against(node.value, *node.parts, home, depth)
                return
            for part in node.parts:
                self._visit(part, how if node.value in ("&", ":", ",", " ") else _SHOW, home, depth + 1)
        elif node.kind == "call":
            self._call(node, how, home, depth)

    def _words(self, node: Node, home: Home, depth: int = 0) -> list[str] | None:
        """The texts that a part of a formula is, where that is written in the formula."""
        if depth > 10:
            return None
        if node.kind in ("text", "number"):
            return [node.value]
        if node.kind == "list" or (node.kind == "sign" and node.value in "+-" and len(node.parts) == 1):
            some = [self._words(part, home, depth + 1) for part in node.parts]
            return None if None in some else [word for part in some for word in part or []]
        if node.kind == "sign" and node.value == "&":
            a, b = (self._words(part, home, depth + 1) for part in node.parts)
            return [x + y for x in a for y in b] if a is not None and b is not None and len(a) * len(b) < 1000 else None
        if node.kind == "range" and (found := self._boxes_of(node.value, home)) and found[1] is not None:
            return self._words(found[1], home, depth + 1)
        return None

    def _places(self, node: Node, home: Home, depth: int = 0) -> list[Box] | None:
        """The cells that a part of a formula is, with nothing done to them but to change the case."""
        if node.kind == "call" and node.value.removeprefix("_XLFN.") in _SAME_WORDS and len(node.parts) == 1 and depth < 10:
            return self._places(node.parts[0], home, depth + 1)
        if node.kind == "sign" and node.value == "," and depth < 10:
            some = [self._places(part, home, depth + 1) for part in node.parts]
            return None if None in some else [box for part in some for box in part or []]
        if node.kind != "range" or (found := self._boxes_of(node.value, home)) is None:
            return None
        return found[0] if found[1] is None else self._places(found[1], home, depth + 1) if depth < 10 else None

    def _held_against(self, sign: str, one: Node, two: Node, home: Home, depth: int) -> None:
        """one = two and the like."""
        for a, b in ((one, two), (two, one)):
            words, boxes = self._words(a, home), self._places(b, home)
            if words is None:
                continue
            wanted = [word for word in words if word and not _number(word)]
            if boxes is not None:
                for word in wanted:
                    pattern = re.escape(word.strip()) if sign in ("=", "<>") else _ANY
                    for box in boxes:
                        self.cells(box, pattern)
            else:  # a number and nothing at all no other words can become
                self._visit(b, _COMPARE if wanted else _SHOW, home, depth + 1)
            return
        for part in (one, two):
            self._visit(part, _COMPARE, home, depth + 1)

    def _asked(self, where: Node | None, what: Node | None, home: Home, depth: int, wild: bool = True) -> None:
        """Cells of `where` that have to be like `what`."""
        if where is None or what is None:
            self._lost = True
            return
        words, boxes = self._words(what, home), self._places(where, home)
        if words is None:
            self._visit(what, _COMPARE, home, depth + 1)
            self._visit(where, _COMPARE, home, depth + 1)
        elif boxes is None:
            wanted = [word for word in words if self._patterns(word)]
            self._visit(where, _COMPARE if wanted else _SHOW, home, depth + 1)
            for word in wanted:
                self._everywhere(word)
        else:
            for word in words:
                self.criterion(boxes, word if wild else "=" + word)

    @staticmethod
    def _exact(node: Node | None) -> bool:
        return node is not None and node.kind == "number" and node.value.upper() in ("0", "FALSE", "")

    def _call(self, node: Node, how: str, home: Home, depth: int) -> None:
        name = node.value.removeprefix("_XLFN.").removeprefix("_XLWS.")
        parts: list[Node | None] = list(node.parts)
        parts += [None] * (6 - len(parts))

        def go(part: Node | None, way: str = _SHOW) -> None:
            if part is not None:
                self._visit(part, way, home, depth + 1)

        if name in ("SUMIF", "COUNTIF", "AVERAGEIF"):
            self._asked(parts[0], parts[1], home, depth)
            go(parts[2])
        elif name in ("SUMIFS", "COUNTIFS", "AVERAGEIFS", "MAXIFS", "MINIFS"):
            pairs = node.parts if name == "COUNTIFS" else node.parts[1:]
            for n in range(0, len(pairs), 2):
                self._asked(pairs[n], pairs[n + 1] if n + 1 < len(pairs) else None, home, depth)
        elif name in ("MATCH", "XMATCH"):
            exact = self._exact(parts[2]) or (name == "XMATCH" and (parts[2] is None or parts[2].value == "2"))
            self._sought(parts[0], parts[1], exact, home, depth)
        elif name == "XLOOKUP":
            exact = parts[4] is None or (parts[4].kind == "number" and parts[4].value in ("0", "", "2"))
            self._sought(parts[0], parts[1], exact, home, depth)
            go(parts[2], how)
            go(parts[3], how)
        elif name in ("VLOOKUP", "HLOOKUP"):
            self._sought(parts[0], self._edge(parts[1], name, home), self._exact(parts[3]), home, depth)
            go(parts[1], how)
            go(parts[2])
        elif name == "LOOKUP":
            self._sought(parts[0], parts[1], False, home, depth)
            go(parts[2], how)
        elif name in ("SEARCH", "FIND"):
            words = self._words(parts[0], home) if parts[0] else None
            boxes = self._places(parts[1], home) if parts[1] else None
            if words is None or boxes is None:
                go(parts[0], _COMPARE)
                go(parts[1], _COMPARE)
            else:
                for word in filter(None, words):
                    for box in boxes:
                        self.cells(box, f".*{_wild(word)}.*")
        elif name == "EXACT" and len(node.parts) == 2:
            self._held_against("=", *node.parts, home, depth)
        elif name == "IF":
            go(parts[0])
            go(parts[1], how)
            go(parts[2], how)
        elif name == "IFS":
            for n, part in enumerate(node.parts):
                go(part, how if n % 2 else _SHOW)
        elif name == "SWITCH":
            rest = node.parts[1:]
            for n in range(0, len(rest) - 1, 2):
                self._held_against("=", node.parts[0], rest[n], home, depth)
                go(rest[n + 1], how)
            if len(rest) % 2:
                go(rest[-1], how)
        elif name == "CHOOSE":
            for n, part in enumerate(node.parts):
                go(part, how if n else _SHOW)
        elif name in ("INDEX", "FILTER"):
            for n, part in enumerate(node.parts):
                go(part, how if n == 0 or (name == "FILTER" and n == 2) else _SHOW)
        elif name == "SORTBY":
            for n, part in enumerate(node.parts):
                go(part, _COMPARE if n % 2 else how if n == 0 else _SHOW)
        elif name in _FAR:
            self._lost = self._lost or how == _COMPARE
            go(parts[0], _COMPARE if name == "INDIRECT" else how)
            for part in node.parts[1:]:
                go(part)
        elif name in ("LET", "LAMBDA", "MAP", "REDUCE", "SCAN", "BYROW", "BYCOL", "MAKEARRAY"):
            # Names of its own: everything that such a formula touches keeps its words.
            lost = self._lost
            for part in node.parts:
                go(part, _COMPARE)
            self._lost = lost or how == _COMPARE
        elif name in _COUNTS_NO_WORDS:
            for part in node.parts:
                go(part)
        elif name in _SHOWS:
            for part in node.parts:
                go(part, how)
        elif ":" in name:  # A1:INDEX(…)
            self._lost = self._lost or how == _COMPARE
            for part in node.parts:
                go(part)
        else:  # LEN, LEFT, SUBSTITUTE, DSUM, UNIQUE, SORT and all that are not known
            for part in node.parts:
                go(part, _COMPARE)

    def _edge(self, table: Node | None, name: str, home: Home) -> Node | None:
        """The first column or row of a table, in which VLOOKUP and HLOOKUP look."""
        boxes = self._places(table, home) if table else None
        if not boxes:
            return table
        sheet, a, b, c, d = boxes[0]
        a, b, c, d = (a, b, c, c) if name == "VLOOKUP" else (a, a, c, d)
        return Node("range", f"'{sheet.replace(chr(39), chr(39) * 2)}'!${_name(c)}${a}:${_name(d)}${b}")

    def _sought(self, what: Node | None, where: Node | None, exact: bool, home: Home, depth: int) -> None:
        if exact and where is not None:
            self._asked(where, what, home, depth, wild=False)
            return
        words = self._words(what, home) if what else None
        if words is not None and all(map(_number, words)):
            return  # among numbers
        for part in (what, where):
            if part is not None:
                self._visit(part, _COMPARE, home, depth + 1)


def _name(column: int) -> str:
    out = ""
    while column:
        column, rest = divmod(column - 1, 26)
        out = chr(65 + rest) + out
    return out


def areas(text: str) -> Iterator[tuple[int, int, int, int]]:
    """The places of a list such as "A1:B2 C4"."""
    for part in text.split():
        if found := place_of(part):
            yield found


def finds(patterns: Iterable[str], text: str) -> bool:
    """Whether a formula that asks for one of these expressions would take a cell with this text."""
    said = " ".join(text.split())
    return any(re.fullmatch(one, some, re.I | re.S) for one in patterns for some in {text.strip(), said})
