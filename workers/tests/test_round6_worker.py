"""Faults found by the sixth round of the independent audit in the worker, as classes instead of single cases: covered or pale words
and drawings in a PDF, number formats of Excel, parts of a line that a translation cannot change, and figures. The cases are made by
chance (contract section 36). ECHOES_SEED and ECHOES_ROUNDS try others and more; the rates there come from ECHOES_ROUNDS=2000."""

from __future__ import annotations

import io
import math
import os
import random
import re
from decimal import ROUND_HALF_UP, Decimal

import pytest
from docx import Document
from openpyxl import Workbook
from openpyxl.styles import PatternFill
from test_audit import outside_pdf, read, serious, texts, warned
from test_audit2 import translated
from test_made_documents import extract
from test_round1 import by_hand, segments_of, web
from test_round5_worker import FORMATS

from echoes_worker.figures import numbers_differ

SEED, ROUNDS = int(os.environ.get("ECHOES_SEED", "6")), int(os.environ.get("ECHOES_ROUNDS", "120"))


def codes(result: dict) -> set[str]:
    return {w["code"] for w in result["warnings"]}


# PDF: C-51 ---------------------------------------------------------------------------------------------------------------


FONTS = " ".join(f"/F{n} << /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>" for n, name in
                 enumerate(("Times-Roman", "Courier", "Helvetica-Bold"), 2))  # fmt: skip


def drawn(content: str, extra: str = "", more: dict[int, str] | None = None, page: str = "") -> bytes:
    """A page of 400 by 200 points with this content. /F1 is Helvetica, /F2 Times, /F3 Courier, /F4 bold."""
    objects = {
        1: "<< /Type /Catalog /Pages 2 0 R >>", 2: "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        3: f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 200] {page} /Contents 4 0 R /Resources << /Font << /F1 5 0 R {FONTS} >> {extra} >> >>",
        4: f"<< /Length {len(content)} >>\nstream\n{content}\nendstream",
        5: "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>", **(more or {}),
    }  # fmt: skip
    out, places = b"%PDF-1.7\n", {}
    for number, body in sorted(objects.items()):
        places[number] = len(out)
        out += f"{number} 0 obj\n{body}\nendobj\n".encode("latin-1")
    start = len(out)
    out += f"xref\n0 {max(objects) + 1}\n0000000000 65535 f \n".encode()
    out += b"".join(f"{places.get(n, 0):010} 00000 {'n' if n in places else 'f'} \n".encode() for n in range(1, max(objects) + 1))
    return out + f"trailer\n<< /Size {max(objects) + 1} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF".encode()


def contrast(a: tuple, b: tuple) -> float:
    def light(colour: tuple) -> float:
        parts = [p / 12.92 if p <= 0.04 else ((p + 0.055) / 1.055) ** 2.4 for p in colour]
        return 0.2126 * parts[0] + 0.7152 * parts[1] + 0.0722 * parts[2] + 0.05

    return max(light(a), light(b)) / min(light(a), light(b))


def ink(colour: tuple) -> str:
    return " ".join(f"{c:.3f}" for c in colour) + " rg"


def colour(r: random.Random) -> tuple:
    return r.choice([(0, 0, 0), (1, 1, 1), (0.8, 0, 0), (0, 0, 0.5), (0.5, 0.5, 0.5), tuple(r.random() for _ in range(3))])


def near(r: random.Random, one: tuple) -> tuple:
    while True:
        other = tuple(min(1, max(0, c + r.uniform(-0.08, 0.08))) for c in one)
        if contrast(one, other) < 1.4:
            return other


def far(r: random.Random, one: tuple) -> tuple:
    while True:
        other = colour(r)
        if contrast(one, other) > 2.5:
            return other


COVERS = ["same", "back", "bar", "strong", "picture", "form", "clear", "clip", "outside", "dust", "mode", "remark", "white", "none", "edge"]


def covered(r: random.Random, kind: str) -> tuple[bytes, bool]:
    """"Saya tidak setuju." with a word that cannot be seen in one of many ways, or can be, and which of the two."""
    size = r.randrange(8, 25)
    unit = size * 0.5
    at, y = 20 + 5 * unit, r.randrange(40, 150)
    wide, middle, extra, more, page = 4.6 * unit, "", "", {}, ""
    box = f"{at - 1:.1f} {y - size * 0.3:.1f} {wide + 2:.1f} {size * 1.2:.1f} re f"
    here, word = f"/F1 {size} Tf {at:.1f} {y} Td", "(tidak) Tj"
    back = colour(r)
    seen = kind in ("back", "none", "edge")
    if kind == "same":
        middle = f"{ink(back)} {box} BT {ink(near(r, back))} {here} {word} ET"
    elif kind == "back":
        middle = f"{ink(back)} {box} BT {ink(far(r, back))} {here} {word} ET"
    elif kind == "white":
        middle = f"BT {ink(near(r, (1, 1, 1)))} {here} {word} ET"
    elif kind == "bar":
        middle = f"BT {ink(far(r, (1, 1, 1)))} {here} {word} ET {ink(back)} {box}"
    elif kind == "strong":  # nearly full
        extra, more = "/ExtGState << /G 6 0 R >>", {6: "<< /ca 0.97 >>"}
        middle = f"BT 0 g {here} {word} ET /G gs 0 0 0.3 rg {box} "
    elif kind == "clear":
        extra, more = "/ExtGState << /G 6 0 R >>", {6: f"<< /ca {r.uniform(0, 0.12):.2f} >>"}
        middle = f"BT /G gs 0 g {here} {word} ET"
    elif kind == "picture":
        extra = "/XObject << /X 6 0 R >>"
        more = {6: f"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n{chr(r.randrange(33, 126))}\nendstream"}
        middle = f"BT 0 g {here} {word} ET q {wide + 2:.1f} 0 0 {size * 1.2:.1f} {at - 1:.1f} {y - size * 0.3:.1f} cm /X Do Q"
    elif kind == "form":
        extra, look = "/XObject << /X 6 0 R >>", f"{ink(back)} {box}"
        more = {6: f"<< /Type /XObject /Subtype /Form /BBox [0 0 400 200] /Length {len(look)} >>\nstream\n{look}\nendstream"}
        middle = f"BT 0 g {here} {word} ET /X Do"
    elif kind == "clip":
        middle = f"0 0 5 5 re W n BT 0 g {here} {word} ET"
    elif kind == "outside":
        middle = f"BT 0 g /F1 {size} Tf {r.choice([-300, 420])} {y} Td {word} ET"
    elif kind == "dust":
        middle = f"BT 0 g /F1 {r.uniform(0.2, 1.0):.2f} Tf {at:.1f} {y} Td {word} ET"
    elif kind == "mode":
        middle = f"BT 3 Tr 0 g {here} {word} ET"
    elif kind == "remark":
        look = f"{ink(back)} 0 0 100 100 re f"
        page = "/Annots [6 0 R]"
        rect = f"[{at - 1:.1f} {y - size * 0.3:.1f} {at + wide + 1:.1f} {y + size * 0.9:.1f}]"
        more = {
            6: f"<< /Type /Annot /Subtype /Square /F 4 /Rect {rect} /AP << /N 7 0 R >> >>",
            7: f"<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Length {len(look)} >>\nstream\n{look}\nendstream",
        }
        middle = f"BT 0 g {here} {word} ET"
    elif kind == "edge":  # a line under the word and an area beside it
        middle = f"BT 0 g {here} {word} ET {ink(back)} {at:.1f} {y - 2} {wide:.1f} 0.7 re f {at + wide + 80:.1f} {y} 40 20 re f"
    else:
        middle = f"BT {ink(far(r, (1, 1, 1)))} {here} {word} ET"
    around = f"BT 0 g /F1 {size} Tf 20 {y} Td (Saya) Tj ET", f"BT 0 g /F1 {size} Tf {at + 5 * unit:.1f} {y} Td (setuju.) Tj ET"
    return drawn(f"{around[0]} q {middle} Q {around[1]}", extra, more, page), seen


def test_c51_a_word_without_contrast_or_under_a_cover_is_no_part_of_the_sentence(tmp_path):
    r, wrong = random.Random(SEED), []
    for n in range(ROUNDS):
        kind = COVERS[n % len(COVERS)]
        data, seen = covered(r, kind)
        result = extract(tmp_path, data, "pdf")
        plain = " ".join(s["text"] for s in result["segments"] if "hidden_in_file" not in (s.get("flags") or []))
        apart = " ".join(s["text"] for s in result["segments"] if "hidden_in_file" in (s.get("flags") or []))
        if seen:
            good = "tidak" in plain and not apart and "hidden_content" not in codes(result)
        else:
            good = "tidak" not in plain and apart == "tidak" and {"hidden_content", "marks_not_decided"} <= codes(result) and result["images"]
        if not good:
            wrong.append((n, kind, plain, apart))
    print(f"{ROUNDS} pages, {len(wrong)} wrong")
    assert not wrong, wrong[:10]


@pytest.mark.parametrize("name", ["black", "navy", "red", "#888", "white", "yellow"])
def test_c51_the_audited_papers(api, run, name):
    seen = []
    api.on["ocr"] = lambda data, n: seen.append(n) or {"blocks": [{"text": "Saya setuju."}], "language": "ms"}
    result = read(api, run, outside_pdf(f'<p>Saya <span style="background:{name};color:{name}">tidak</span> setuju.</p>'), "a.pdf")
    assert warned(result)["marks_not_decided"]["pages"] == [1] and "hidden_content" in serious(result) and seen
    assert "Saya tidak setuju." not in texts(result)


# PDF: C-44 ---------------------------------------------------------------------------------------------------------------


def shape(r: random.Random, x: float, y: float, wide: float, high: float) -> str:
    """Something that can be a choice: with a curve, with a slanting line, or a small full box."""
    paint = f"{r.choice([0.4, 1, 2])} w {ink(colour(r)).replace('rg', 'RG')}"
    kind = r.choice(["ring", "ring", "polygon", "tick", "cross", "slash", "wave", "round", "arc"])
    if kind in ("ring", "arc", "round"):
        k, a, b = 0.5523, wide / 2, high / 2
        cx, cy = x + a, y + b
        parts = [f"{cx + a} {cy} m", f"{cx + a} {cy + k * b} {cx + k * a} {cy + b} {cx} {cy + b} c", f"{cx - k * a} {cy + b} {cx - a} {cy + k * b} {cx - a} {cy} c",
                 f"{cx - a} {cy - k * b} {cx - k * a} {cy - b} {cx} {cy - b} c", f"{cx + k * a} {cy - b} {cx + a} {cy - k * b} {cx + a} {cy} c h"]  # fmt: skip
        if kind == "round":  # a box with one round corner
            return f"{paint} {x} {y} m {x + wide} {y} l {x + wide} {y + high - 3} l {x + wide} {y + high} {x + wide} {y + high} {x + wide - 3} {y + high} c {x} {y + high} l h S"
        return f"{paint} {' '.join(parts if kind == 'ring' else parts[:3])} S"
    if kind == "polygon":  # a ring made of straight lines
        some = r.randrange(5, 60)
        points = [(x + wide / 2 * (1 + math.cos(2 * math.pi * n / some)), y + high / 2 * (1 + math.sin(2 * math.pi * n / some))) for n in range(some)]
    elif kind == "tick":
        points = [(x, y + high / 2), (x + wide / 3, y), (x + wide, y + high)]
    elif kind == "cross":
        return f"{paint} {x} {y} m {x + wide} {y + high} l S {x} {y + high} m {x + wide} {y} l S"
    elif kind == "slash":
        points = [(x, y), (x + wide, y + high)]
    else:
        points = [(x + wide * n / 8, y + high * (n % 2)) for n in range(9)]
    return f"{paint} {' '.join(f'{a:.2f} {b:.2f} {chr(108) if n else chr(109)}' for n, (a, b) in enumerate(points))} {'h ' * (kind == 'polygon')}S"


def test_c44_a_curve_or_a_slanting_line_is_never_harmless_wherever_it_stands(tmp_path):
    r, wrong = random.Random(SEED), []
    for n in range(ROUNDS):
        count, wide, high = r.randrange(1, 5), r.uniform(6, 70), r.uniform(6, 40)
        gap = r.choice([-1, 0, 0, 0.5, 1.5, 2, 6, 20])
        level = r.random() < 0.5
        content = " BT 0 g /F1 11 Tf 20 180 Td (Wang diterima?) Tj ET"
        for one in range(count):
            x, y = 20 + (wide + gap) * one * level, 40 + (high + gap) * one * (not level)
            content += f" BT 0 g /F1 {min(11, high * 0.6):.1f} Tf {x + 3} {y + high * 0.3:.1f} Td ({r.choice(['Ya', 'Tidak', '1', 'RM500'])}) Tj ET"
            if r.random() < 0.4:  # the cell of a table around it
                content += f" 0.5 w 0 G {x} {y} {wide} {high} re S"
            if one == 0 or r.random() < 0.7:
                content += " " + shape(r, x, y, wide, high)
        result = extract(tmp_path, drawn(content), "pdf")
        if "marks_not_decided" not in codes(result) or not result["images"]:
            wrong.append((n, content))
    print(f"{ROUNDS} pages, {len(wrong)} not named")
    assert not wrong, wrong[:3]


def test_a_ring_made_of_many_single_lines_is_named(tmp_path):
    for some in (24, 60, 200):
        points = [(60 + 20 * math.cos(2 * math.pi * n / some), 60 + 9 * math.sin(2 * math.pi * n / some)) for n in range(some + 1)]
        lines = " ".join(f"{a:.2f} {b:.2f} m {c:.2f} {d:.2f} l S" for (a, b), (c, d) in zip(points, points[1:], strict=False))
        result = extract(tmp_path, drawn(f"BT /F1 11 Tf 50 57 Td (Ya) Tj ET BT /F1 11 Tf 20 150 Td (Wang diterima?) Tj ET {lines}"), "pdf")
        assert "marks_not_decided" in codes(result), some


RING = "80 60 m 80 66 70 70 58 70 c 46 70 38 66 38 60 c 38 54 46 50 58 50 c 70 50 80 54 80 60 c h"
RUNS = ("/Shading << /S << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 400 0] /Extend [true true] "
        "/Function << /FunctionType 2 /Domain [0 1] /C0 [1 .7 .7] /C1 [1 .5 .5] /N 1 >> >> >>")  # fmt: skip
TILE = "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 400 200] /XStep 400 /YStep 200 /Resources << >> /Length"


@pytest.mark.parametrize("content, extra, more, named", [
    (f"q {RING} W n 1 .7 .7 rg 0 0 400 100 re f Q", "", None, True),
    (f"q {RING} W n /S sh Q", RUNS, None, True),
    ("q 40 50 40 20 re W n /S sh Q", RUNS, None, True),
    ("/Pattern cs /P scn 40 50 40 20 re f", "/Pattern << /P 6 0 R >>",
     {6: f"{TILE} {len(RING) + 14} >>\nstream\n1 0 0 RG {RING} S \nendstream"}, True),
    ("1 J 12 w 60 60 m 60 60 l S", "", None, True),
    ("q 10 10 380 180 re W n 1 w 10 100 m 390 100 l S .8 g 10 170 380 5 re f Q", "", None, False),
    ("q 10 100 m 390 100 l 389 101 l 11 101 l h W n 10 90 380 40 re f Q", "", None, False),
], ids=["cut out", "runs in a ring", "runs", "tile", "broad pen", "cut out level", "side of a frame"])  # fmt: skip
def test_a_shape_that_is_no_outline_is_named_too(tmp_path, content, extra, more, named):
    words = "0 g BT /F1 11 Tf 90 57 Td (Ya) Tj ET BT /F1 11 Tf 20 150 Td (Wang diterima?) Tj ET"
    assert ("marks_not_decided" in codes(extract(tmp_path, drawn(f"{content} {words}", extra, more), "pdf"))) is named


def test_level_and_upright_lines_and_closed_boxes_of_a_table_are_not_named(tmp_path):
    r, wrong, unsure = random.Random(SEED), [], 0
    for n in range(ROUNDS):
        wide, high, columns, rows = r.uniform(46, 90), r.uniform(12, 25), r.randrange(2, 5), r.randrange(2, 6)
        content = ""
        lined = r.random() < 0.5
        for row in range(rows):
            y = 20 + row * high
            content += f" {r.choice(['0.9 0.9 1', '1 1 0.8', '1 1 1'])} rg 20 {y:.2f} {wide * columns:.2f} {high:.2f} re f" if r.random() < 0.6 else ""
            for column in range(columns):
                x = 20 + column * wide
                content += f" BT 0 g /F1 8 Tf {x + 4:.2f} {y + 4:.2f} Td ({r.choice(['Ali', 'RM500', 'Johor'])}) Tj ET"
                content += "" if lined else f" 0.5 w 0 G {x:.2f} {y:.2f} {wide:.2f} {high:.2f} re S"
        if lined:
            content += "".join(f" 0.5 w 0 G 20 {20 + row * high:.2f} m {20 + wide * columns:.2f} {20 + row * high:.2f} l S" for row in range(rows + 1))
            content += "".join(f" 0.5 w 0 G {20 + c * wide:.2f} 20 m {20 + c * wide:.2f} {20 + rows * high:.2f} l S" for c in range(columns + 1))
        result = extract(tmp_path, drawn(content), "pdf")
        # tables_unsure is about rows and columns, not about marks: a few are named without need.
        unsure += "tables_unsure" in codes(result)
        if marks := [code for code in codes(result) if code != "tables_unsure"]:
            wrong.append((n, marks, content))
    print(f"{ROUNDS} tables, {len(wrong)} named, {unsure} unsure")
    assert not wrong, wrong[:2]
    assert unsure <= max(1, ROUNDS * 0.05)


@pytest.mark.parametrize("wide, gap", [(22, 0), (32, 0), (32, 2), (42, 1), (60, 0)])
def test_c44_the_audited_rings_beside_each_other(tmp_path, wide, gap):
    spans = "".join(
        f"<span style='display:inline-block;width:{wide}px;height:22px;border:1px solid {'black' if one else 'white'};border-radius:50%;margin-left:{gap}px'>{word}</span>"
        for one, word in enumerate(["Ya", "Tidak"])
    )
    assert "marks_not_decided" in codes(extract(tmp_path, outside_pdf(f"<p>Wang diterima? {spans}</p>"), "pdf"))


@pytest.mark.parametrize("dots", [["f", "s"], ["f", "f", "s"], ["s", "s"]])
def test_small_dots_that_differ_are_named_and_the_points_of_a_list_are_not(tmp_path, dots):
    def dot(y: int, paint: str) -> str:
        return f" 20 {y} m 20 {y + 2} 24 {y + 2} 24 {y} c 24 {y - 2} 20 {y - 2} 20 {y} c h {paint} BT 0 g /F1 10 Tf 32 {y - 3} Td (Lulus) Tj ET"

    assert "marks_not_decided" in codes(extract(tmp_path, drawn("".join(dot(150 - 20 * n, p) for n, p in enumerate(dots))), "pdf"))
    assert not codes(extract(tmp_path, drawn("".join(dot(150 - 20 * n, "f") for n in range(3))), "pdf"))


def test_the_one_full_box_of_a_row_is_named(tmp_path):
    row = "".join(f" 0.5 w 0 G {20 + 15 * n} 100 15 15 re S" for n in range(5))
    assert "marks_not_decided" in codes(extract(tmp_path, drawn(f"BT /F1 11 Tf 20 130 Td (Markah 1 hingga 5) Tj ET 0 g 50 100 15 15 re f{row}"), "pdf"))


# Excel: C-50 -------------------------------------------------------------------------------------------------------------


def book(rows: list[tuple[str, object, str | None]]) -> bytes:
    made = Workbook()
    for n, (form, value, fill) in enumerate(rows, 1):
        cell = made.active.cell(n, 1, value)
        cell.number_format = form
        if fill:
            cell.fill = PatternFill("solid", fgColor=fill)
    made.save(out := io.BytesIO())
    return out.getvalue()


def core(r: random.Random) -> tuple[str, int, bool]:
    form = r.choice(["0", "#,##0", "0.00", "#,##0.00", "0.0"])
    return form, len(form.partition(".")[2]), "," in form


def said(value: float, places: int, grouped: bool) -> str:
    exact = Decimal(str(abs(value))).quantize(Decimal(1).scaleb(-places), ROUND_HALF_UP)
    return f"{exact:{',' if grouped else ''}.{places}f}"


WORDS = ["LULUS ", "DITOLAK ", "BATAL ", "x", "k", "TIDAK ", "%", "1", "DR "]


def odd_format(r: random.Random) -> tuple[str, float | str, str | None, str | None, bool]:
    """A format that is not on the list, a value, what Excel shows (None: not checked), the colour behind, and whether nobody sees it."""
    value: float | str = r.choice([-1, 1]) * r.randrange(1, 99_999) / r.choice([1, 10])
    (form, places, grouped), word = core(r), r.choice(WORDS)
    number = said(value, places, grouped)
    front = r.random() < 0.6
    dressed = f'"{word}"{form}' if front else f'{form}" {word}"'
    shown = " ".join((f"{word}{number}" if front else f"{number} {word}").split())
    kind = r.choice(["one", "sections", "empty", "all", "colour", "white", "text", "no text", "condition", "bare", "ink", "zero"])
    if kind == "one":
        return dressed, value, ("-" if value < 0 else "") + shown, None, False
    if kind == "sections":  # each part has its own words; no part says that a loss is one
        return ";".join([dressed, dressed, '"-"'][: r.randrange(2, 4)]), value, shown, None, False
    if kind == "empty":
        value = -abs(value)
        return r.choice([f"{form};", f"{form};;", f"{form};;0", f'{form};;"-"', f"{form}; ;0", f"{form};_-;0"]), value, None, None, True
    if kind == "zero":
        return r.choice([f"{form};{form};", f"{form};-{form};;@"]), 0, None, None, True
    if kind == "all":
        return r.choice([";;;", ";;", ' ; ; ;"x"@']), value, None, None, True
    if kind == "colour":
        name = r.choice(["Red", "Blue", "Black", "Color 3", "Magenta"])
        return f"{form};[{name}]{form}", -abs(value), number, None, False
    if kind == "white":
        return f"{form};[{r.choice(['White', 'white', 'Color 2', 'Yellow'])}]{r.choice(['', '-'])}{form}", -abs(value), None, None, True
    if kind == "ink":
        name, fill = r.choice([("Black", "FF000000"), ("Red", "FFFF0000"), ("Blue", "FF0000FF"), ("Color 1", "FF101010")])
        return f"[{name}]{form}", abs(value), None, fill, True
    if kind == "text":
        text = r.choice(["RM500", "Ya", "Ali"])
        return f'{form};-{form};0;"{word}"@', text, " ".join(f"{word}{text}".split()), None, False
    if kind == "no text":
        return r.choice(["0;0;0;", ";;;"]), r.choice(["RM500", "Ya"]), None, None, True
    if kind == "condition":
        return f"[<{r.randrange(1, 900)}]{dressed};{form}", value, None, None, False
    return f"{form};{form}", -abs(value), number, None, False


def plain_format(r: random.Random) -> tuple[str, float, str | None]:
    form, _, _ = core(r)
    coin = r.choice(['"RM"', "[$RM-43E]", "$", '"RM" ', "[$USD] ", "\\R\\M"])
    value = r.choice([-1, 0, 1]) * r.randrange(1, 99_999)
    forms = [form, f"{coin}{form}", f"{form}%", f"{form};-{form}", f"{coin}{form};({coin}{form})", f"{form}_);({form})", f"{form};-{form};0", "General", "@", "0;-0;;@"[: 7 if value else 4],
             f'_-{coin}* {form}_-;-{coin}* {form}_-;_-{coin}* "-"??_-;_-@_-']  # fmt: skip
    return r.choice(forms), value, None


def test_c50_a_format_is_read_only_when_it_is_harmless_and_named_otherwise(tmp_path):
    r, wrong = random.Random(SEED), []
    for _ in range(0, ROUNDS, 100):
        odd = [odd_format(r) for _ in range(100)]
        result = extract(tmp_path, book([(form, value, fill) for form, value, _, fill, _ in odd]), "xlsx")
        assert "cells_not_decided" in codes(result)
        cells = {s["locator"].rpartition("!A")[2]: s for s in result["segments"]}
        for n, (form, value, shown, _, unseen) in enumerate(odd, 1):
            cell = cells[str(n)]
            other = " ".join(w["alt"] for w in cell.get("words") or [] if w.get("alt"))
            stored = f"{value:g}" if isinstance(value, float) else str(value)
            flags = cell.get("flags") or []
            good = "compare_with_original" in flags and ("hidden_in_file" in flags) == unseen
            good = good and (shown is None or cell["text"] == shown)
            good = good and (cell["text"].replace(",", "") == stored if unseen else stored in cell["text"].replace(",", "") or stored in other or float(stored) == float(other or "nan"))
            if not good:
                wrong.append((form, value, shown, cell["text"], other, flags))
    print(f"{ROUNDS} cells, {len(wrong)} wrong")
    assert not wrong, wrong[:10]


def test_c50_a_harmless_format_is_not_named(tmp_path):
    r = random.Random(SEED)
    for _ in range(0, ROUNDS, 100):
        some = [plain_format(r) for _ in range(100)]
        result = extract(tmp_path, book(some), "xlsx")
        flagged = [some[int(s["locator"].rpartition("!A")[2]) - 1] for s in result["segments"] if s.get("flags")]
        assert not flagged and "cells_not_decided" not in codes(result), flagged[:5]
        for s in result["segments"]:
            form, value, _ = some[int(s["locator"].rpartition("!A")[2]) - 1]
            assert float(re.sub(r"[^\d.-]|-$", "", s["text"].replace("%", "")) or 0) == value * (100 if form.endswith("%") else 1), (form, value, s["text"])


# Fixed parts: C-48, C-36 --------------------------------------------------------------------------------------------------


def written(tmp_path, data: bytes, name: str, text: str) -> tuple[bool, str]:
    """Whether a correction may go into the file, and what the file then says."""
    from echoes_worker.documents import ops
    from echoes_worker.documents.markers import repeats

    kind = name.rpartition(".")[2]
    path, target = tmp_path / name, tmp_path / f"made.{kind}"
    path.write_bytes(data)
    unit = next(u for u in ops.marked(str(path), kind, ["p1"])["units"] if u.get("stays"))
    ops.rewrite(str(path), kind, {unit["locator"]: text}, "en", str(target), [unit["locator"]])
    again = next(u for u in ops.marked(str(target), kind, ["p1", "p2"])["units"] if u.get("stays"))
    return repeats(text, unit["stays"], unit["plain"], "en"), again["plain"]


def value(r: random.Random) -> tuple[str, list[str]]:
    """What a field says, and ways to make another thing of it with words around it."""
    kind = r.choice(["money", "money", "count", "date", "time", "percent"])
    if kind == "money":
        one = f"RM{r.randrange(100, 999)}"
        return one, [f"− {one}", f"-{one}", f"- {one}", f"( {one} )", f"({one})", f"{one}−", f"{one} -", f"{one} 000", f"{one},000", f"{one} thousand", f"{one} million",
                     f"{one}k", f"not more than {one}", f"more than {one}", f"minus {one}", f"~{one}", f"{one} CR", f"{one}.50", f"{one}%", f"USD {one}", f"{one} x 3", f"+{one}"]  # fmt: skip
    if kind == "count":
        one = str(r.randrange(20, 99))
        return one, [f"-{one}", f"{one} 000", f"{one}%", f"{one} kg", f"RM{one}", f"{one} days", f"{one} million", f"{one}/100", f"< {one}", f"1 {one}", f"{one}.5"]
    if kind == "date":
        one = f"{r.randrange(13, 28)}/12/2026"
        return one, [f"{one}1", f"1{one}", f"{one[:-2]}", one.replace("12", "11", 1) if "12" in one[:2] else one.replace("/12/", "/11/")]
    if kind == "time":
        one = f"{r.randrange(1, 9)}:{r.randrange(10, 59)}"
        return one, [f"{one}:30", f"{one} pm", f"{one} am", f"1{one}"]
    one = f"{r.randrange(2, 99)}%"
    return one, [f"-{one}", f"{one[:-1]}", f"1{one}", f"less than {one}", f"{one[:-1]}.5%"]


def test_c48_a_correction_that_makes_something_else_of_a_fixed_part_is_not_written(tmp_path):
    r, wrong = random.Random(SEED), []
    for _ in range(ROUNDS):
        name = r.choice([*FORMATS])
        one, others = value(r)
        before, behind = r.choice([("Baki", "Balance"), ("Butir", "Item"), ("Catatan", "Note")])
        data = FORMATS[name](before, one)
        text = f"{behind} {one}"
        fits, says = written(tmp_path, data, name, text)
        if not fits or " ".join(says.split()) != text:
            wrong.append((name, one, text, fits, says))
        text = f"{behind} {r.choice(others)}"
        if written(tmp_path, data, name, text)[0]:
            wrong.append((name, one, text))
    print(f"{ROUNDS} fields, {len(wrong)} wrong")
    assert not wrong, wrong[:10]


ANSWERS = [("Ya", "Tidak", "Yes", "No"), ("Setuju", "Tidak setuju", "Agree", "Disagree"), ("RM500", "RM600", "RM500", "RM600"), ("Lulus", "Gagal", "Passed", "Failed"),
           ("Perak", "Kedah", "Perak", "Kedah"), ("Ali", "Abu", "Ali", "Abu")]  # fmt: skip


def test_c36_a_sign_stays_at_its_answer(tmp_path):
    r, wrong = random.Random(SEED), []
    for _ in range(ROUNDS):
        a, b, c, d = r.choice(ANSWERS)
        first, second = r.choice([("☑", "☐"), ("☐", "☑")])
        kind = r.choice(["checkbox", "radio"])
        fields = [f"<input type={kind} name={'a' if kind == 'radio' else f'a{n}'}{' checked' if sign == '☑' else ''}>" for n, sign in enumerate((first, second))]
        behind = r.random() < 0.3  # Ya ☑ Tidak ☐
        order = (lambda sign, word: f"{word} {sign}") if behind else (lambda sign, word: f"{sign} {word}")
        fixed = not behind and r.random() < 0.3
        words = [f"<input readonly value='{w}'>" for w in (a, b)] if fixed else [a, b]
        lead = "" if behind else "Keputusan: "
        data = web(f"<p>{lead}{order(fields[0], words[0])} {order(fields[1], words[1])}</p>")
        c, d = (a, b) if fixed else (c, d)
        lead = "" if behind else "Decision: "
        cases = [(f"{lead}{order(first, c)} {order(second, d)}", True), (f"{lead}{order(second, c)} {order(first, d)}", False), (f"{lead}{order(first, d)} {order(second, c)}", False),
                 (f"{lead}{order(first, c)} {order(first, d)}", False), (f"{lead}{c} {d}", False)]  # fmt: skip
        cases += [(f"{lead}{order(second, d)} {order(first, c)}", False)] if not behind else []  # another order, since round 7
        for text, good in cases:
            fits, says = written(tmp_path, data, "a.html", text)
            if fits != good or (good and " ".join(says.split()) != text):
                wrong.append((data[60:], text, good, fits, says))
    print(f"{ROUNDS} choices, {len(wrong)} wrong")
    assert not wrong, wrong[:6]


@pytest.mark.parametrize("name", ["a.html", "a.docx", "b.docx", "a.pptx"])
@pytest.mark.parametrize("text", ["Balance RM500 000", "Balance − RM500", "Balance ( RM500 )", "Balance RM500 -"])
def test_c48_the_audited_corrections_are_quoted_and_not_written(api, run, name, text):
    data = FORMATS[name]("Baki", "RM500")
    segments = segments_of(api, run, data, name)
    ready = [{**by_hand(segments, Baki_RM500=text)[0], "edited": True}]
    made, result = translated(api, run, data, name, segments=segments, translations=ready, target_language="en")
    assert result["not_written"] == [ready[0]["segment_id"]] and "corrections_not_written" in serious(result)
    said_there = " ".join(texts(read(api, run, made, name)))
    assert said_there.count(text) >= (1 if name == "a.html" else 0)


def test_a_machine_that_puts_a_minus_before_a_fixed_part_is_not_written(api, run):
    document = Document()
    import files

    files.field(document.add_paragraph("Baki yang masih ada ialah "), "MERGEFIELD Baki", "RM500")
    document.paragraphs[0].add_run(" sahaja.")
    document.save(out := io.BytesIO())
    api.on["translate"] = lambda data, n: {"segments": [{"id": s["id"], "text": s["text"].replace("⟦1/⟧", "− ⟦1/⟧")} for s in data["segments"]]}
    made, result = translated(api, run, out.getvalue(), "a.docx", target_language="en")
    assert "− RM500" not in " ".join(texts(read(api, run, made, "a.docx")))


def test_two_fixed_amounts_do_not_change_their_places():
    from echoes_worker.documents.markers import repeats

    source, stays = "Baki RM500, denda RM600", ["RM500", "RM600"]
    assert repeats("Balance RM500, fine RM600", stays, source, "en")
    assert not repeats("Balance RM600, fine RM500", stays, source, "en")
    assert not repeats("Balance RM500, fine RM500", stays, source, "en")


# Figures: C-41, C-42, C-33 ------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("source, target, differs", [
    ("8 pagi", "8", True), ("Saya tiba 8 malam.", "I arrived 8.", True), ("9 malam", "nine", True), ("5 petang", "5 people", True), ("8 pagi", "8 am", False),
    ("pukul 8 pagi", "8 in the morning", False), ("8 waktu malam", "8", True), ("3 hari 2 malam", "3 days 2 nights", False), ("3 hari 2 malam", "3 days 2", True),
    ("Satu jam setengah", "One and a half days", True), ("Satu setengah jam", "One and a half days", True), ("Sejam setengah", "An hour and a half", False),
    ("Satu jam setengah", "1.5 hours", False), ("Sejam suku", "An hour and a quarter", False), ("Suku jam", "Half an hour", True), ("Tiga suku jam", "45 minutes", False),
    ("Pukul satu setengah", "Half past one", False), ("Pukul satu setengah", "One o'clock", True), ("Pukul 8 suku", "Quarter to eight", True), ("Satu jam", "One day", True),
    ("Seminggu", "A month", True), ("Sebulan", "1 month", False), ("Akaun 60123456789", "Phone 0123456789", True), ("No kad 60123456789", "Phone 0123456789", True),
    ("Telefon 60123456789", "Account 0123456789", True), ("Rujukan 60123456789", "0123456789", True), ("Telefon 60123456789", "Phone 0123456789", False),
    ("60123456789", "0123456789", False), ("Akaun 60123456789", "Account 0123456789", True), ("Pukul 12:00:00 tengah hari", "Noon", True), ("Pukul 12:00:00 tengah malam", "Midnight", True),
    ("Tiba tengah malam, rekod malam", "Arrived at 12:00 midnight, record", True), ("Tiba tengah malam, rekod malam", "Arrived at 12 am, record", True),
    ("Tiba tengah hari, rekod petang", "Arrived at 12 noon, record", True), ("Bayar pagi, tiba tengah malam", "Paid in the morning, came at 12:00 midnight", False),
    ("Pukul 12:00 tengah hari", "Noon", False), ("12:00:00", "12:00", True), ("8:00:00 pagi", "8 am", True),
])  # fmt: skip
def test_the_audited_figures_and_what_is_like_them(source, target, differs):
    assert numbers_differ(source, target, "en") is differs and numbers_differ(target, source, "ms") is differs
