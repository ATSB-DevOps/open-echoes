"""Reports as Excel workbooks. Text is always stored as text, so a value can never become a formula."""

from __future__ import annotations

import re

from openpyxl import Workbook
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter

from .common import View
from .show import parse, value

_FORMATS = {
    "int": "#,##0", "number": "#,##0.##", "percent": "0.0%", "usd": "#,##0.00##", "duration_ms": "[h]:mm:ss",
    "bytes": "#,##0", "date": "yyyy-mm-dd", "datetime": "yyyy-mm-dd hh:mm:ss",
}  # fmt: skip
_DEEP = "163A5F"
_MOST_LETTERS = 32_767  # what a cell can hold
_LINE = Border(bottom=Side(style="thin", color="C9D1DC"))


def _put(cell, raw: object, kind: str, view: View) -> None:
    if raw is None or raw == "":
        return
    if kind in ("int", "number", "percent", "usd", "bytes"):
        cell.value = float(raw) if kind != "int" else int(raw)  # type: ignore[arg-type, call-overload]
    elif kind == "duration_ms":
        cell.value = float(raw) / 86_400_000  # type: ignore[arg-type]
    elif kind == "datetime":
        cell.value = parse(str(raw)).astimezone(view.dates.zone).replace(tzinfo=None, microsecond=0)
    elif kind == "date":
        moment = parse(str(raw)) if "T" not in str(raw) else parse(str(raw)).astimezone(view.dates.zone)
        cell.value = moment.replace(tzinfo=None).date()
    else:
        text = value(raw, kind, view.dates, view.t("yes"), view.t("no"))
        cell.value = text if len(text) <= _MOST_LETTERS else text[: _MOST_LETTERS - 1] + "…"
        cell.data_type = "s"
        cell.alignment = Alignment(wrap_text=len(text) > 40, vertical="top")
        return
    cell.number_format = _FORMATS[kind]
    cell.alignment = Alignment(vertical="top")


def _name(title: str, taken: set[str]) -> str:
    base = re.sub(r"[\[\]:*?/\\']", " ", title).strip()[:28] or "Sheet"
    name, n = base, 2
    while name.casefold() in taken:
        name, n = f"{base[:26]} {n}", n + 1
    taken.add(name.casefold())
    return name


def report(view: View, target: str) -> None:
    r, t = view.c["report"], view.t
    book = Workbook()
    front = book.active
    assert front is not None
    taken: set[str] = set()
    front.title = _name(r["title"], taken)
    front.column_dimensions["A"].width, front.column_dimensions["B"].width = 34, 80
    front.append([r["title"]])
    front["A1"].font = Font(size=16, bold=True, color=_DEEP)
    front["A1"].data_type = "s"

    def line(name: str, raw: object, kind: str = "text", bold: bool = False) -> None:
        row = front.max_row + 1
        front.cell(row, 1, name).data_type = "s"
        front.cell(row, 1).font = Font(color="4A5568", bold=bold)
        front.cell(row, 1).alignment = Alignment(wrap_text=True, vertical="top")
        _put(front.cell(row, 2), raw, kind, view)
        front.cell(row, 2).alignment = Alignment(wrap_text=True, vertical="top", horizontal="left")

    period = r.get("period") or {}
    line(t("organisation"), r.get("organisation"))
    line(t("scope"), r.get("scope"))
    line(t("period"), f"{view.dates.day(period.get('from'))} – {view.dates.day(period.get('to'))}")
    line(t("run_by"), r.get("run_by"))
    line(t("run_at"), view.dates.moment(r.get("run_at")))
    for figure in r.get("summary") or []:
        line(figure["label"], figure.get("value"), figure.get("type", "text"))
    for note in r.get("notes") or []:
        line("", note)
    if r.get("definitions"):
        line("", None)
        line(t("definitions"), None, bold=True)
        for entry in r["definitions"]:
            line(entry["term"], entry["meaning"])

    names = [_name(section["title"], taken) for section in r.get("sections") or []]
    for section, name in zip(r.get("sections") or [], names, strict=True):
        # The name of a sheet can hold only 31 letters, and a note has no place in a table.
        remarks = [section["title"]] * (name != section["title"]) + [x for x in (section.get("note"),) if x]
        remarks += [t("no_rows")] * (not section.get("rows"))
        if remarks:
            line(name, " – ".join(remarks))

    for section, name in zip(r.get("sections") or [], names, strict=True):
        sheet = book.create_sheet(name)
        columns = section["columns"]
        for number, column in enumerate(columns, 1):
            cell = sheet.cell(1, number, column["label"])
            cell.data_type = "s"
            cell.font = Font(bold=True, color="FFFFFF")
            cell.fill = PatternFill("solid", fgColor=_DEEP)
            cell.alignment = Alignment(wrap_text=True, vertical="center")
        widths = [len(c["label"]) + 2 for c in columns]
        for at, row in enumerate(section.get("rows") or [], 2):
            for number, column in enumerate(columns, 1):
                cell = sheet.cell(at, number)
                raw = row.get(column["key"])
                _put(cell, raw, column.get("type", "text"), view)
                cell.border = _LINE
                shown = value(raw, column.get("type", "text"), view.dates)
                widths[number - 1] = min(60, max(widths[number - 1], len(shown) + 2))
        for number, width in enumerate(widths, 1):
            sheet.column_dimensions[get_column_letter(number)].width = max(10, width)
        sheet.freeze_panes = "A2"
        if section.get("rows"):
            sheet.auto_filter.ref = sheet.dimensions
        sheet.page_setup.orientation = "landscape"
        sheet.page_setup.fitToHeight = 0
        sheet.sheet_properties.pageSetUpPr.fitToPage = True
        sheet.print_title_rows = "1:1"
    book.properties.creator = r.get("organisation") or "Echoes"
    book.save(target)
