"""No result of a workbook may change because its text was translated (contract section 36). The workbooks are worked out before and
after, by the small calculator below, which knows nothing of how Echoes reads formulas."""

from __future__ import annotations

import io
import os
import random
import re
import time
from fnmatch import fnmatchcase

import pytest
from files import part, replace
from openpyxl import Workbook, load_workbook
from openpyxl.formatting.rule import CellIsRule, FormulaRule
from openpyxl.worksheet.datavalidation import DataValidation
from openpyxl.worksheet.table import Table

from echoes_worker.documents import ops
from echoes_worker.documents.compared import finds

ROUNDS = int(os.environ.get("ECHOES_ROUNDS", "150"))
SEED = int(os.environ.get("ECHOES_SEED", "31"))
NA = "#N/A"


# The calculator ----------------------------------------------------------------------------------------------------------------

_TOKEN = re.compile(
    r'\s*(?:("(?:[^"]|"")*")|((?:\'[^\']+\'!|\w+!)?\$?[A-Z]{1,2}\$?\d+(?::\$?[A-Z]{1,2}\$?\d+)?|(?:\w+!)?\$?[A-Z]:\$?[A-Z])(?![\w(])'
    r"|(\d+\.?\d*)|([A-Z][A-Z0-9.]*)\(|(\w+\[\w+\]|\w+)|(<>|<=|>=|[-+*/&=<>(),{};]))"
)


def number_of(column: str) -> int:
    out = 0
    for letter in column:
        out = out * 26 + ord(letter) - 64
    return out


def flat(value) -> list:
    return [cell for row in value for cell in row] if isinstance(value, list) else [value]


def like(value, criterion) -> bool:
    """SUMIF and the like: an operator, a number, or words with * and ?."""
    sign, rest = "=", criterion
    if isinstance(criterion, str):
        sign, rest = re.match(r"(<>|<=|>=|=|<|>)?(.*)", criterion, re.S).groups()
        sign = sign or "="
        rest = float(rest) if re.fullmatch(r"-?\d+(\.\d+)?", rest) else rest
    if isinstance(rest, (int, float)):
        same = isinstance(value, (int, float)) and value == rest
        if sign in ("=", "<>"):
            return same == (sign == "=")
        return isinstance(value, (int, float)) and {"<": value < rest, ">": value > rest, "<=": value <= rest, ">=": value >= rest}[sign]
    if rest == "":
        return (value in (None, "")) == (sign == "=")
    if sign in ("=", "<>"):
        return (isinstance(value, str) and wild(value, rest)) == (sign == "=")
    if not isinstance(value, str):
        return False
    a, b = value.lower(), rest.lower()
    return {"<": a < b, ">": a > b, "<=": a <= b, ">=": a >= b}[sign]


def wild(value: str, pattern: str) -> bool:
    pattern = pattern.lower().replace("[", "[[]")
    return fnmatchcase(value.lower(), re.sub(r"~([*?])", r"[\1]", pattern))


def order(value) -> tuple:
    return (0, value) if isinstance(value, (int, float)) and not isinstance(value, bool) else (1, str(value or "").lower())


class Calculator:
    def __init__(self, book) -> None:
        self.book, self.done = book, {}
        self.names = {name: one.attr_text for name, one in book.defined_names.items()}
        self.tables = {t.name: (s.title, t.ref, [s[c.coordinate].value for c in s[t.ref][0]]) for s in book for t in s.tables.values()}

    def cell(self, sheet: str, row: int, column: int):
        key = sheet, row, column
        if key not in self.done:
            value = self.book[sheet].cell(row, column).value
            self.done[key] = self.work(value, sheet) if isinstance(value, str) and value.startswith("=") else value
        return self.done[key]

    def work(self, formula: str, sheet: str):
        self.at, before = 0, getattr(self, "at", 0)
        text, at, tokens = formula.removeprefix("=").replace("_xlfn.", "").replace("_xlws.", ""), 0, []
        while text[at:].strip():
            match = _TOKEN.match(text, at)
            assert match, text[at:]
            tokens.append(match.groups())
            at = match.end()
        rest = getattr(self, "tokens", None)
        self.tokens = tokens
        value = self.compare(sheet)
        assert self.at == len(tokens), formula
        self.tokens, self.at = rest, before
        return value

    def sign(self, *some: str) -> str | None:
        if self.at < len(self.tokens) and self.tokens[self.at][5] in some:
            self.at += 1
            return self.tokens[self.at - 1][5]
        return None

    def both(self, a, b, how):
        if isinstance(a, list) or isinstance(b, list):
            rows = max(len(x) if isinstance(x, list) else 1 for x in (a, b))
            wide = max(len(x[0]) if isinstance(x, list) else 1 for x in (a, b))

            def get(x, r, c):
                return x[min(r, len(x) - 1)][min(c, len(x[0]) - 1)] if isinstance(x, list) else x

            return [[how(get(a, r, c), get(b, r, c)) for c in range(wide)] for r in range(rows)]
        return how(a, b)

    def compare(self, sheet):
        left = self.join(sheet)
        while found := self.sign("=", "<>", "<", ">", "<=", ">="):
            right = self.join(sheet)

            def how(a, b, found=found):
                a, b = order(a if a is not None else "" if isinstance(b, str) else 0), order(b if b is not None else "")
                return {"=": a == b, "<>": a != b, "<": a < b, ">": a > b, "<=": a <= b, ">=": a >= b}[found]

            left = self.both(left, right, how)
        return left

    def join(self, sheet):
        left = self.plus(sheet)
        while self.sign("&"):
            left = self.both(left, self.plus(sheet), lambda a, b: self.text(a) + self.text(b))
        return left

    @staticmethod
    def text(value) -> str:
        return "" if value is None else f"{value:g}" if isinstance(value, float) else str(value)

    def plus(self, sheet):
        left = self.times(sheet)
        while found := self.sign("+", "-"):
            left = self.both(left, self.times(sheet), lambda a, b, f=found: self.sum(a, b, f))
        return left

    @staticmethod
    def sum(a, b, found):
        a, b = (0 if v is None else v for v in (a, b))
        return "#VALUE!" if isinstance(a, str) or isinstance(b, str) else a + b if found == "+" else a - b

    def times(self, sheet):
        left = self.one(sheet)
        while found := self.sign("*", "/"):
            def how(a, b, f=found):
                a, b = (0 if v is None else v for v in (a, b))
                return "#VALUE!" if isinstance(a, str) or isinstance(b, str) else a * b if f == "*" else a / b if b else "#DIV/0!"

            left = self.both(left, self.one(sheet), how)
        return left

    def one(self, sheet):
        if self.sign("-"):
            return self.both(self.one(sheet), 0, lambda a, _: a if isinstance(a, str) else -(a or 0))
        if self.sign("("):
            value = self.compare(sheet)
            assert self.sign(")")
            return value
        if self.sign("{"):
            rows = [[self.compare(sheet)]]
            while found := self.sign(",", ";"):
                if found == ";":
                    rows.append([])
                rows[-1].append(self.compare(sheet))
            assert self.sign("}")
            return rows
        text, place, number, call, name, _ = self.tokens[self.at]
        self.at += 1
        if text is not None:
            return text[1:-1].replace('""', '"')
        if number is not None:
            return float(number)
        if place is not None:
            return self.cells(place, sheet)
        if name is not None:
            if "[" in name:
                table, column = name.rstrip("]").split("[")
                title, ref, heads = self.tables[table]
                a, b = ref.split(":")
                column = chr(ord(a[0]) + [str(h).lower() for h in heads].index(column.lower()))
                return self.cells(f"{title}!{column}{int(a[1:]) + 1}:{column}{b[1:]}", sheet)
            return {"TRUE": True, "FALSE": False}[name] if name in ("TRUE", "FALSE") else self.work(self.names[name], sheet)
        args: list = []
        while not self.sign(")"):
            if self.sign(","):
                if self.tokens[self.at - 2][5] == ",":
                    args.append(None)
                continue
            args.append(self.compare(sheet))
        return self.call(call, args)

    def cells(self, place: str, sheet: str):
        title, _, area = place.rpartition("!")
        title = title.strip("'") or sheet
        ends = [re.fullmatch(r"([A-Z]+)(\d*)", part).groups() for part in area.replace("$", "").split(":")]
        (c1, r1), (c2, r2) = ends[0], ends[-1]
        rows = range(int(r1 or 1), int(r2 or 60) + 1)
        value = [[self.cell(title, r, c) for c in range(number_of(c1), number_of(c2) + 1)] for r in rows]
        return value if ":" in area else value[0][0]

    def call(self, name: str, a: list):
        numbers = [v for part in a for v in flat(part) if isinstance(v, (int, float)) and not isinstance(v, bool)]
        if name in ("SUMIF", "AVERAGEIF", "COUNTIF"):
            some = flat(a[2]) if len(a) > 2 else flat(a[0])
            out = [[self.fold(name, [v for v, x in zip(some, flat(a[0]), strict=False) if like(x, c)]) for c in row]
                   for row in (a[1] if isinstance(a[1], list) else [[a[1]]])]  # fmt: skip
            return out if isinstance(a[1], list) else out[0][0]
        if name in ("SUMIFS", "COUNTIFS", "AVERAGEIFS", "MAXIFS", "MINIFS"):
            pairs = a if name == "COUNTIFS" else a[1:]
            some = flat(a[0])
            good = [all(like(flat(pairs[n])[i], pairs[n + 1]) for n in range(0, len(pairs), 2)) for i in range(len(some))]
            return self.fold(name, [v for v, one in zip(some, good, strict=True) if one])
        if name in ("MATCH", "XMATCH"):
            return self.match(a[0], flat(a[1]), a[2] if len(a) > 2 else (1 if name == "MATCH" else 0))
        if name == "VLOOKUP":
            at = self.match(a[0], [row[0] for row in a[1]], 0 if len(a) > 3 and not a[3] else 1)
            return at if at == NA else a[1][at - 1][int(a[2]) - 1]
        if name == "HLOOKUP":
            at = self.match(a[0], a[1][0], 0 if len(a) > 3 and not a[3] else 1)
            return at if at == NA else a[1][int(a[2]) - 1][at - 1]
        if name == "XLOOKUP":
            at = self.match(a[0], flat(a[1]), 0)
            return (a[3] if len(a) > 3 else NA) if at == NA else flat(a[2])[at - 1]
        if name == "INDEX":
            return NA if NA in a[1:] else flat(a[0])[int(a[1]) - 1]
        if name == "FILTER":
            return [row for row, one in zip(a[0], flat(a[1]), strict=True) if one] or [[a[2] if len(a) > 2 else NA]]
        if name in ("DSUM", "DCOUNTA"):
            heads = [str(h).lower() for h in a[0][0]]
            if {str(h).lower() for h in (a[1], *a[2][0])} - {*heads}:
                return "#VALUE!"
            field = heads.index(str(a[1]).lower())
            wanted = [
                [(heads.index(str(h).lower()), c) for h, c in zip(a[2][0], row, strict=True) if c is not None] for row in a[2][1:]
            ]
            some = [r[field] for r in a[0][1:] if any(all(like(r[n], c) for n, c in one) for one in wanted)]
            return self.fold("SUM" if name == "DSUM" else "COUNTIF", some)
        simple = {
            "SUM": lambda: sum(numbers), "ROWS": lambda: len(a[0]), "COUNTA": lambda: sum(v not in (None, "") for v in flat(a[0])),
            "SUMPRODUCT": lambda: sum(v for v in flat(self.product(a)) if not isinstance(v, str)), "NOT": lambda: not a[0],
            "MAX": lambda: max(numbers, default=0), "ISERROR": lambda: isinstance(a[0], str) and a[0].startswith("#"),
            "AND": lambda: all(flat(a)), "OR": lambda: any(flat(a)), "IFERROR": lambda: a[1] if self.call("ISERROR", a) else a[0],
        }  # fmt: skip
        if name in simple:
            return simple[name]()
        if name == "UNIQUE":
            return [[v] for v in {str(v).lower() for v in flat(a[0])}]
        if name == "IF":
            return self.both(a[0], None, lambda c, _: a[1] if c else (a[2] if len(a) > 2 else False))
        each = {
            "LEN": lambda v: float(len(self.text(v))), "UPPER": lambda v: self.text(v).upper(), "TRIM": lambda v: self.text(v).strip(),
            "LEFT": lambda v: self.text(v)[: int(a[1])], "ISNUMBER": lambda v: isinstance(v, (int, float)),
            "SEARCH": lambda v: self.search(a[0], self.text(v)), "EXACT": lambda v: self.text(v) == self.text(a[1]),
        }  # fmt: skip
        return self.both(a[1] if name == "SEARCH" else a[0], None, lambda v, _: each[name](v))

    @staticmethod
    def search(what: str, text: str):
        return next((n + 1 for n in range(len(text)) if wild(text[n:], what + "*")), "#VALUE!")

    def product(self, a: list):
        out = a[0]
        for more in a[1:]:
            out = self.both(out, more, lambda x, y: (0 if isinstance(x, str) else x or 0) * (0 if isinstance(y, str) else y or 0))
        return out

    @staticmethod
    def fold(name: str, some: list):
        some = some if "COUNT" in name else [v for v in some if isinstance(v, (int, float))]
        if "COUNT" in name:
            return len(some)
        if "AVERAGE" in name:
            return round(sum(some) / len(some), 6) if some else "#DIV/0!"
        return max(some, default=0) if "MAX" in name else min(some, default=0) if "MIN" in name else sum(some)

    @staticmethod
    def match(what, some: list, how):
        if not how:
            found = (n + 1 for n, v in enumerate(some) if order(v) == order(what) or (isinstance(v, str) and wild(v, str(what))))
            return next(found, NA)
        good = [n + 1 for n, v in enumerate(some) if order(v)[0] == order(what)[0] and v is not None]
        last = NA
        for n in good:
            if (order(some[n - 1]) <= order(what)) if how == 1 else (order(some[n - 1]) >= order(what)):
                last = n
            else:
                break
        return last


def results(data: bytes) -> dict[str, object]:
    """What each formula gives, and for which cells each conditional format holds."""
    book = load_workbook(io.BytesIO(data))
    work = Calculator(book)
    out: dict[str, object] = {}
    for sheet in book:
        for row in sheet.iter_rows():
            for cell in row:
                if isinstance(cell.value, str) and cell.value.startswith("="):
                    out[f"{sheet.title}!{cell.coordinate}"] = work.cell(sheet.title, cell.row, cell.column)
        for area in sheet.conditional_formatting:
            for number, rule in enumerate(area.rules):
                for row in sheet[str(area.sqref)]:
                    for cell in row:
                        formula = rule.formula[0]
                        if rule.type == "cellIs":
                            formula = f"{cell.coordinate}{'=' if rule.operator == 'equal' else '<>'}{formula}"
                        else:  # written for the first row
                            formula = re.sub(r"\$?([A-Z])2\b", rf"\g<1>{cell.row}", formula)
                        out[f"{sheet.title}!{cell.coordinate}#{number}"] = bool(work.work(formula, sheet.title))
    return out


# Workbooks by chance -------------------------------------------------------------------------------------------------------------

WORDS = ["Batal", "Lulus", "Batal oleh bank", "Tidak batal", "Dibatalkan", "Menunggu", "Lulus bersyarat", "Tertangguh", "batal", "Bayaran"]
KINDS = ["Sewa", "Gaji", "Elaun", "Yuran"]


def book_of(r: random.Random, count: int = 14) -> bytes:
    book = Workbook()
    data = book.active
    data.title = "Data"
    data.append(["Status", "Jenis", "Jumlah", "Nama", "Semakan"])
    last = r.randint(6, 16)
    for n in range(2, last + 1):
        status, kind = r.choice(WORDS), r.choice(KINDS)
        data.append([status, kind, r.randint(1, 900), r.choice(["Ahmad", "Siti", "Mei Ling"]), None])
        data[f"E{n}"] = r.choice([f"=A{n}", f'=IF(A{n}="Batal","Batal","Lulus")', f"=UPPER(A{n})", f"=TRIM(B{n})"])
    data["G1"], data["G2"] = "Status", r.choice(["Batal", "<>Batal", "Lulus*", "*batal*", "Menunggu"])
    data["G3"], data["G4"] = r.choice(WORDS), r.choice(KINDS)
    if r.random() < 0.5:
        data.add_table(Table(displayName="Bayar", ref=f"A1:E{last}"))
    from openpyxl.workbook.defined_name import DefinedName

    book.defined_names["Dicari"] = DefinedName("Dicari", attr_text=r.choice(['"Batal"', "Data!$G$3", '"<>"&Data!$G$3']))
    book.defined_names["Senarai"] = DefinedName("Senarai", attr_text=f"Data!$A$2:$A${last}")
    sums = book.create_sheet("Rumusan")
    a, b, c, e = (f"Data!${x}$2:${x}${last}" for x in "ABCE")
    whole = r.choice([a, "Data!A:A"]), r.choice([c, "Data!C:C"])
    whole = whole if (":A" in whole[0]) == (":C" in whole[1]) and ("$" in whole[0]) == ("$" in whole[1]) else (a, c)
    word = lambda: r.choice(["Batal", "Lulus", "Menunggu", "Sewa", "Tertangguh"])  # noqa: E731
    asked = lambda: r.choice(  # noqa: E731
        [f'"{sign}{word()}"' for sign in ("", "<>", "=", ">=", "<", ">")]
        + ['"Batal*"', '"*Batal*"', '"<>*batal*"', '"Lulus?*"', '"?????"', '"=Batal*"', '"*"', '"<>"', '"<>"&Data!$G$3', "Data!$G$3",
           '"*"&Data!$G$3&"*"', "Dicari", '"<>"&Dicari', '">100"']
    )  # fmt: skip
    makes = [
        lambda: f"=SUMIF({whole[0]},{asked()},{whole[1]})", lambda: f"=COUNTIF({r.choice([a, e, 'Senarai'])},{asked()})",
        lambda: f"=SUMIFS({c},{a},{asked()},{b},{asked()})", lambda: f"=COUNTIFS({a},{asked()},{c},\">50\")",
        lambda: f"=AVERAGEIF({a},{asked()},{c})", lambda: f"=MAXIFS({c},{a},{asked()})", lambda: f"=MINIFS({c},{e},{asked()})",
        lambda: f"=AVERAGEIFS({c},{b},{asked()})", lambda: f'=SUM(COUNTIF({a},{{"Batal","Lulus*"}}))',
        lambda: f'=MATCH("{r.choice([word(), "Batal*", "*bank"])}",{a},0)', lambda: f"=MATCH(Data!$G$3,{a},{r.choice(['0', '1', '-1'])})",
        lambda: f'=VLOOKUP("{word()}",Data!$A$2:$C${last},3,{r.choice(["FALSE", "0", "TRUE"])})',
        lambda: f"=VLOOKUP(Data!$G$3,Data!$A$2:$C${last},3,FALSE)", lambda: '=HLOOKUP("Jumlah",Data!$A$1:$C$3,2,FALSE)',
        lambda: f"=_xlfn.XLOOKUP({r.choice(['Data!$G$3', chr(34) + word() + chr(34)])},{a},{c},0)",
        lambda: f"=INDEX({c},MATCH(Data!$G$4,{b},0))", lambda: f'=SUM(_xlfn._xlws.FILTER({c},{a}{r.choice(["=", "<>"])}"{word()}",0))',
        lambda: f'=SUMPRODUCT(({a}{r.choice(["=", "<>"])}"{word()}")*{c})', lambda: f"=SUMPRODUCT(({a}=Data!$G$3)*({b}=Data!$G$4)*{c})",
        lambda: f'=SUMPRODUCT(ISNUMBER(SEARCH("{r.choice(["batal", "lulus", "a?a"])}",{a}))*{c})',
        lambda: f'=SUMPRODUCT((LEFT({a},5)="Batal")*{c})', lambda: f"=SUMPRODUCT(LEN({b}))", lambda: f"=ROWS(_xlfn.UNIQUE({a}))",
        lambda: f'=IF(Data!A{r.randint(2, last)}="{word()}",1,2)', lambda: f"=IF(Data!A{r.randint(2, last)}>Data!B{r.randint(2, last)},1,2)",
        lambda: f'=IF(Data!E{r.randint(2, last)}="Batal",1,2)', lambda: f'=DSUM(Data!$A$1:$C${last},"Jumlah",Data!$G$1:$G$2)',
        lambda: f'=IF(EXACT(Data!A{r.randint(2, last)},"Batal"),1,2)', lambda: f"=COUNTA({a})", lambda: f"=SUM({c})",
        lambda: '=IF(Data!A2&Data!B2="BatalSewa",1,2)', lambda: f'=IFERROR(SEARCH("tal",Data!A{r.randint(2, last)}),0)',
    ]  # fmt: skip
    if data.tables:
        makes += [lambda: f"=SUMIF(Bayar[Status],{asked()},Bayar[Jumlah])"] * 2
    for n in range(1, count + 1):
        sums[f"A{n}"], sums[f"B{n}"] = r.choice(["Jumlah besar", "Batal", "Semua sekali"]), r.choice(makes)()
    if r.random() < 0.5:
        rule = r.choice([
            CellIsRule(operator=r.choice(["equal", "notEqual"]), formula=[r.choice(['"Batal"', "$G$3"])]),
            FormulaRule(formula=[r.choice(['$A2="Batal"', '$A2<>$G$3', 'ISNUMBER(SEARCH("batal",$A2))', 'COUNTIF($A:$A,$A2)>1'])]),
        ])  # fmt: skip
        data.conditional_formatting.add(f"A2:A{last}", rule)
    if r.random() < 0.3:
        check = DataValidation(type="list", formula1=r.choice(['"Batal,Lulus,Menunggu"', "$G$3:$G$4"]))
        check.add(f"A2:A{last}")
        data.add_data_validation(check)
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


OTHERS = [*WORDS, *KINDS, "Cancelled", "Passed", "A longer text than before", "Zero", "»Batal", "bank"]


def translated(tmp_path, data: bytes, r: random.Random) -> tuple[bytes, dict, dict[str, str]]:
    """Each text that may be changed becomes any other one, also the word that a formula looks for, unless Echoes forbids it."""
    source, target = tmp_path / "a.xlsx", tmp_path / "b.xlsx"
    source.write_bytes(data)
    found = ops.marked(str(source), "xlsx")
    new = {u["locator"]: r.choice(OTHERS) for u in found["units"]}
    new = {u["locator"]: new[u["locator"]] for u in found["units"] if not finds(u.get("never", []), new[u["locator"]])}
    ops.rewrite(str(source), "xlsx", new, "en", str(target), [])
    return target.read_bytes(), found, new


def same(before: dict, after: dict) -> list[str]:
    """The places whose number, truth or fault is another one. A text may show what was translated."""
    shown = lambda v: isinstance(v, str) and not v.startswith("#")  # noqa: E731
    return [p for p, v in before.items() if after[p] != v and not (shown(v) and shown(after[p]))]


def test_no_result_changes_through_a_translation(tmp_path):
    r = random.Random(SEED)
    formulas = changed = 0
    for n in range(ROUNDS):
        data = book_of(r)
        after, _, new = translated(tmp_path, data, r)
        one, two = results(data), results(after)
        wrong = same(one, two)
        texts = load_workbook(io.BytesIO(data))
        assert not wrong, (n, [(p, texts[p.split("!")[0]][p.split("!")[1].split("#")[0]].value, one[p], two[p]) for p in wrong][:3])
        formulas += len(one)
        changed += len(new)
    print(f"{ROUNDS} workbooks, {formulas} results, {changed} texts changed")
    assert changed > 4 * ROUNDS  # what no formula compares is still translated


# One by one ----------------------------------------------------------------------------------------------------------------------


def small(formula: str, *more, words: tuple = ("Batal", "Lulus", "Batal oleh bank")) -> bytes:
    book = Workbook()
    sheet = book.active
    sheet.title = "Data"
    for n, word in enumerate(words, 2):
        sheet[f"A{n}"], sheet[f"B{n}"] = word, n * 100
    sheet["D1"] = formula
    for place, value in more:
        sheet[place] = value
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


def left_alone(tmp_path, data: bytes) -> tuple[set[str], list[str]]:
    """Cells that are not translated, and the codes of the warnings."""
    (tmp_path / "a.xlsx").write_bytes(data)
    found = ops.marked(str(tmp_path / "a.xlsx"), "xlsx")
    sheet = load_workbook(io.BytesIO(data))["Data"]
    texts = {c.coordinate for row in sheet for c in row if isinstance(c.value, str) and not c.value.startswith("=")}
    return texts - {u["locator"].rpartition("!")[2] for u in found["units"]}, [w["code"] for w in found["warnings"]]


@pytest.mark.parametrize("formula, kept", [
    ('=SUMIF(A2:A4,"<>Batal",B2:B4)', {"A2"}), ('=SUMIF(A2:A4,"=Batal",B2:B4)', {"A2"}), ('=COUNTIF(A:A,"Batal*")', {"A2", "A4"}),
    ('=COUNTIF(A:A,"*bank*")', {"A4"}), ('=COUNTIF(A2:A4,">=M")', {"A2", "A3", "A4"}), ('=COUNTIF(A2:A4,"<>"&A3)', {"A2", "A3", "A4"}),
    ('=SUMPRODUCT((A2:A4<>"Batal")*B2:B4)', {"A2"}), ('=SUMIF(A2:A4,"<>",B2:B4)', set()), ('=COUNTIF(B2:B4,">100")', set()),
    ("=SUM(A2:B4)", set()), ("=A2", set()), ("=LEN(A3)", {"A3"}), ('=VLOOKUP("Lulus",A2:B4,2,FALSE)', {"A3"}),
])  # fmt: skip
def test_only_the_words_that_a_formula_compares_stay(tmp_path, formula, kept):
    alone, warned = left_alone(tmp_path, small(formula))
    assert alone == kept and ("values_used_by_formulas_kept" in warned) == bool(kept) and "formulas_not_judged" not in warned


@pytest.mark.parametrize("formula, judged", [
    ('=COUNTIF(INDIRECT("A"&"2:A4"),"<>Batal")', False), ('=SUMIF(OFFSET(A1,1,0,3),"Batal",B2:B4)', False),
    ('=MATCH("Batal",Unknown,0)', False), ("=SUM(INDIRECT(\"B2:B4\"))", True), ("=SUM(OFFSET(B1,1,0,3))", True),
])  # fmt: skip
def test_a_formula_that_cannot_be_judged_is_named(tmp_path, formula, judged):
    alone, warned = left_alone(tmp_path, small(formula))
    assert ("formulas_not_judged" not in warned) == judged and (judged or "A2" in alone)


def test_a_formula_that_was_filled_down_and_a_filter_count_too(tmp_path):
    book = load_workbook(io.BytesIO(small("=SUM(B2:B4)")))
    sheet = book["Data"]
    sheet["C2"], sheet["C3"], sheet["C4"] = '=IF(A2="Lulus",1,0)', None, None
    sheet.auto_filter.ref = "A1:B4"
    sheet.auto_filter.add_filter_column(0, ["Batal oleh bank"])
    out = io.BytesIO()
    book.save(out)
    name, data = "xl/worksheets/sheet1.xml", out.getvalue()
    data = replace(data, {name: part(data, name).replace(b"<f>IF(A2", b'<f t="shared" ref="C2:C4" si="0">IF(A2')})
    assert left_alone(tmp_path, data)[0] == {"A3", "A4"}


def test_a_cancelled_payment_stays_out_of_the_total(api, run):
    from test_documents import codes, ingest

    data = small('=SUMIF(A2:A3,"<>Batal",B2:B3)', words=("Batal", "Lulus"))
    context = ingest(api, data, "fees.xlsx")
    segments = [{"id": f"s{n}", "locator": f"Data!A{n}", "text": text} for n, text in ((2, "Batal"), (3, "Lulus"))]
    texts = [{"segment_id": "s2", "text": "Cancelled", "edited": True}, {"segment_id": "s3", "text": "Batal", "edited": True}]
    result = run("translate_file", {**context, "target_language": "en", "segments": segments, "translations": texts})
    after = api.blobs[result["blob_id"]]
    assert results(after)["Data!D1"] == results(data)["Data!D1"] == 300
    assert "values_used_by_formulas_kept" in codes(result) and result["not_written"] == ["s2", "s3"]


def test_many_formulas_do_not_keep_the_worker_busy(tmp_path):
    book = Workbook()
    sheet = book.active
    for n in range(2, 3002):
        sheet.append(["Batal", f'=IF(B{n - 1}="x",A{n},B{n - 1}&"y")', f'=COUNTIF(A:A,"*a{n}*b*")', f"=VLOOKUP(A{n},A$1:C{n},2,FALSE)"])
    book.save(tmp_path / "a.xlsx")
    began = time.monotonic()
    found = ops.marked(str(tmp_path / "a.xlsx"), "xlsx")
    assert time.monotonic() - began < 20 and not found["units"]
