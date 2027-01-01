"""Faults found by the fifth round of the independent audit in the worker. What is harmless is a short list; everything else is named.
Most of these cases are made by chance from what the report names: rings, far boxes, transparent words, subtitles without an empty
line, and fields beside a correction (contract section 36)."""

from __future__ import annotations

import io
import os
import random

import files
import pytest
from docx import Document
from openpyxl import Workbook
from openpyxl.formatting.rule import CellIsRule
from openpyxl.styles import Font, PatternFill
from openpyxl.styles.colors import Color
from test_audit import outside_pdf, read, serious, texts, warned
from test_audit2 import translated, written
from test_round1 import by_hand, segments_of, web
from test_round2 import PAYSLIP, REPORT, STATEMENT

from echoes_worker.figures import numbers_differ

R = random.Random(int(os.environ.get("ECHOES_SEED", "5")))
SAY = "<p>Pembukaan.</p><p>Saya <span {}>tidak</span> setuju.</p>"

# HTML: C-29, C-45 -------------------------------------------------------------------------------------------------------

UNSEEN = ["color:rgba(0,0,0,0)", "color:#0000", "color:rgb(0 0 0 / 0%)", "color:hsla(0,0%,0%,0)", "color:white", "opacity:0", "opacity:.1", "font:0px Arial",
          "font-size:0.01em", "font-size:1px", "position:absolute;left:-20em", "margin-left:-999px", "margin-left:9999px", "text-indent:-99em", "visibility:hidden",
          "text-decoration:line-through", "-webkit-text-fill-color:transparent", "filter:opacity(0)", "clip-path:inset(100%)", "transform:scale(0)", "z-index:-1",
          "background:#000", "line-height:0", "font-family:Wingdings", "border:1px solid", "border-radius:50%", "content:'x'", "all:unset", "--x:1", "width:calc(0px)",
          "height:0", "overflow:hidden", "border-right:1px solid", "color:var(--x)", "display:contents", "font:12px/0 Arial"]  # fmt: skip


@pytest.mark.parametrize("style", UNSEEN)
def test_c45_whatever_is_not_on_the_list_is_named_and_the_words_stay(api, run, style):
    for page in (web(SAY.format(f'style="{style}"')), web(SAY.format("class=x"), f".x {{ {style} }}")):
        result = read(api, run, page, "a.html")
        assert "Saya tidak setuju." in texts(result) and "looks_not_decided" in serious(result)
    own = read(api, run, web(SAY.format(f'style="{style}"')), "a.html")
    assert warned(own)["looks_not_decided"] == {"count": 1, "paragraphs": [2]}


@pytest.mark.parametrize("head", [
    "<link rel=stylesheet href=a.css>", "<script>x()</script>", "<style>@import 'a.css';</style>", "<style>@font-face{font-family:Arial;src:url(a)}</style>",
    "<style>@media screen and (min-width:1px){p{color:red}}</style>", "<style>@page{@top-center{content:'BATAL'}}</style>", "<style>p{margin:0;p{color:red}}</style>",
    "<style>@layer a{p{margin:0}}</style>", "<style>@media print{p{display:none}}</style>",
])  # fmt: skip
def test_what_can_change_any_part_of_a_page_is_named(api, run, head):
    assert "looks_not_decided" in serious(read(api, run, f"<html><head>{head}</head><body><p>Bayaran RM500</p></body></html>".encode(), "a.html"))


@pytest.mark.parametrize("tag", [
    "<font color=white>{}</font>", "<bdo dir=rtl>{}</bdo>", "<mark>{}</mark>", "<label>{}</label>", "<button>{}</button>", "<form>{}</form>", "<x-y>{}</x-y>",
    "<span onclick='x()'>{}</span>", "<p bgcolor=black>{}</p>", "<div popover>{}</div>", "<details>{}</details>", "<marquee>{}</marquee>", "<font face=Webdings>{}</font>",
])  # fmt: skip
def test_tags_and_attributes_that_are_not_on_the_list_are_named(api, run, tag):
    result = read(api, run, web("<p>Pembukaan.</p>" + tag.format("Bayaran RM500")), "a.html")
    assert "looks_not_decided" in serious(result) and "Bayaran RM500" in texts(result)


@pytest.mark.parametrize("body, style", [
    (STATEMENT, ""), (PAYSLIP, "table{border-collapse:collapse;width:100%} td,th{border:1px solid #888;padding:4px 8px;text-align:right}"),
    (REPORT, "@page{size:A4;margin:2cm} body{font-family:'Times New Roman',serif;font-size:12pt;line-height:1.5} h1{font:bold 16pt Arial;margin:0 0 1em}"),
    ("<h1 class=a>Surat</h1><blockquote>Petikan saksi.</blockquote>", ".a{border-bottom:2px solid #036} blockquote{border-left:4px solid #ccc;padding-left:1em}"),
    ("<p style='text-align:center;margin:0 auto;width:80%'>Surat rasmi</p><p>RM500 <s>RM400</s> <ins>baki</ins></p>", "@media print{p{margin:0}}"),
])  # fmt: skip
def test_a_plain_page_carries_no_warning_for_its_looks(api, run, body, style):
    assert "looks_not_decided" not in warned(read(api, run, web(body, style), "a.html"))


def test_a_hidden_word_is_still_told_apart(api, run):
    for own in ('style="display:none"', "hidden"):
        result = read(api, run, web(SAY.format(own)), "a.html")
        assert texts(result) == ["Pembukaan.", "Saya setuju.", "tidak"] and serious(result) == {"hidden_content"}


def test_no_style_outside_the_list_passes_as_harmless():
    import tinycss2

    from echoes_worker.documents.looks import _harmless, _harmless_sheet

    names = ["color", "opacity", "visibility", "position", "float", "clear", "content", "text-transform", "letter-spacing", "word-spacing", "direction", "writing-mode",
             "text-shadow", "outline", "quotes", "counter-reset", "list-style", "height", "max-height", "left", "inset", "mask", "columns", "zoom", "cursor", "user-select"]  # fmt: skip
    for name in names:
        for value in ("0", "1px", "none", "auto", "inherit"):
            assert not _harmless(f"{name}:{value}", True), name
            assert not _harmless_sheet(tinycss2.parse_stylesheet(f"td {{ margin: 0; {name}: {value} }}"))


def test_a_picture_that_cannot_be_unpacked_is_named_and_not_taken_for_the_next(api, run):
    import base64

    seen = []
    api.on["ocr"] = lambda data, n: seen.append(n) or {"blocks": [{"text": "LULUS"}], "language": "ms"}
    whole = "data:image/png;base64," + base64.b64encode(files.picture()).decode()
    broken = whole[: 22 + 4 * 200 + 1]  # one sign more than whole groups of four
    result = read(api, run, web(f"<p>Satu</p><p><img src='{broken}'></p><p>Dua</p><p><img src='{whole}'></p>"), "a.html")
    assert warned(result)["pictures_not_read"]["count"] == 1 and "pictures_not_read" in serious(result) and len(seen) == 1
    assert texts(result) == ["Satu", "Dua", "LULUS"]


def test_a_picture_in_a_hidden_part_is_named(api, run):
    import base64

    whole = "data:image/png;base64," + base64.b64encode(files.picture()).decode()
    result = read(api, run, web(f"<p>Satu</p><p hidden>Dua <img src='{whole}'><img src='https://example.test/a.png'></p>"), "a.html")
    assert warned(result)["pictures_not_read"]["count"] == 1 and texts(result) == ["Satu", "Dua"]


# PDF: C-44, C-49 ---------------------------------------------------------------------------------------------------------


def ring(r: random.Random) -> str:
    wide, high = r.randrange(16, 160), r.randrange(14, 50)
    words = r.choice(["Ya", "Tidak", "RM500", "", "Lulus"])
    line = f"{r.choice(['1px', '2px', '3px'])} {r.choice(['solid', 'dashed', 'dotted'])} {r.choice(['black', 'red', '#0000ff'])}"
    shape = f"display:inline-block;width:{wide}px;height:{high}px;border:{line};border-radius:{r.choice(['50%', '50%', '12px', '0'])}"
    return f"<p>Wang diterima? <span style='{shape};margin-left:{r.randrange(0, 380)}px'>{words}</span></p>"


@pytest.mark.parametrize("number", range(12))
def test_c44_c49_a_ring_or_box_of_any_size_at_any_distance_is_named_and_shown_to_ocr(api, run, number):
    seen = []
    api.on["ocr"] = lambda data, n: seen.append(n) or {"blocks": [{"text": "Ya"}], "language": "ms"}
    body = ring(R)
    result = read(api, run, outside_pdf(f"<h3>Pejabat Daerah</h3>{body}<p>Rujukan: JB/2026/150</p>"), "a.pdf")
    assert warned(result)["marks_not_decided"]["pages"] == [1] and seen, body


@pytest.mark.parametrize("drawing", ["M10 10 L20 20 L40 0", "M0 0 L30 30 M30 0 L0 30", "M5 20 C10 0 30 0 40 20 S70 40 80 20", "M0 0 L60 9", "M10 20 C10 0 50 0 50 20 C50 40 10 40 10 20",
                                     "M5 20 C20 5 60 5 80 20", "M2 5 C2 1 7 1 7 5 S2 9 2 5"], ids=["tick", "cross", "hand", "slanted", "ring of two curves", "arc", "small ring"])  # fmt: skip
def test_drawn_strokes_are_named_wherever_they_are(api, run, drawing):
    api.on["ocr"] = lambda *_: {"blocks": [{"text": "x"}], "language": "ms"}
    svg = f"<svg style='margin-left:300px' width=90 height=40><path d='{drawing}' stroke='black' stroke-width='2' fill='none'/></svg>"
    assert "marks_not_decided" in serious(read(api, run, outside_pdf(f"<p>Saya setuju.</p>{svg}"), "a.pdf"))


ROWS = "<tr><td>Bil<td>Perkara<td>Jumlah</tr><tr><td>1<td>Kertas<td>RM10</tr>"


@pytest.mark.parametrize("body", [
    STATEMENT, PAYSLIP, REPORT, f"<table border=1>{ROWS}</table>", f"<table border=1 style='border-collapse:collapse'>{ROWS}</table>",
    "<style>td{border:1px solid;width:16px}</style><table style='border-collapse:collapse'><tr><td>9<td>0<td>0<td>1</tr></table>",
    "<table border=1 style='border-collapse:collapse'><tr><td>Debit RM500</tr><tr><td>Baki RM300</tr></table>",
    "<h1 style='border-bottom:2px solid'>Surat</h1><hr><ul><li>satu<li>dua</ul><p style='border-top:1px solid;width:150px'>Tandatangan</p>",
    "<p>Nama: <span style='display:inline-block;width:150px;border-bottom:1px solid'></span></p>", "<p style='background:#ff0;width:120px'>Penting</p>",
])  # fmt: skip
def test_ordinary_prints_are_not_named(api, run, body):
    assert "marks_not_decided" not in warned(read(api, run, outside_pdf(body), "a.pdf"))


# Excel: C-47, C-28 -------------------------------------------------------------------------------------------------------


def coloured(front, back, rule: bool, theme: bool = False) -> bytes:
    book = Workbook()
    sheet = book.active
    for row in (["Status", "Jumlah"], ["Bayaran", 500], ["Batal", -500]):
        sheet.append(row)
    font = Font(color=Color(theme=front) if theme else front)
    fill = PatternFill("solid", fgColor=back, bgColor=back) if back else None
    if rule:
        sheet.conditional_formatting.add("B2:B3", CellIsRule(operator="lessThan", formula=["0"], font=font, fill=fill))
    else:
        sheet["B3"].font = font
        sheet["B3"].fill = fill or PatternFill()
    book.save(out := io.BytesIO())
    return out.getvalue()


@pytest.mark.parametrize("front, back, theme", [
    ("FFFFFF", None, False), ("FFFFFFFF", None, False), ("FFFF0000", "FFFF0000", False), ("FF000000", "FF000000", False), ("00FFFFFF", "FFFFFFFF", False),
    ("FFFAFAFA", None, False), (0, None, True), (1, "FF000000", True),
])  # fmt: skip
def test_c47_letters_in_the_colour_behind_them_are_named(api, run, front, back, theme):
    by_rule = read(api, run, coloured(front, back, True, theme), "a.xlsx")
    assert "cells_not_decided" in serious(by_rule) and warned(by_rule)["cells_not_decided"] == {"count": 2, "places": ["sheet1/rows2-3"]}
    fixed = read(api, run, coloured(front, back, False, theme), "a.xlsx")
    assert "cells_not_decided" in serious(fixed) and warned(fixed)["cells_not_decided"] == {"count": 1, "places": ["sheet1/rows3"]}
    assert next(s for s in fixed["segments"] if s["text"] == "-500")["flags"] == ["compare_with_original"]


@pytest.mark.parametrize("front, back, theme", [("FFFF0000", None, False), ("FFFFFFFF", "FF1F4E78", False), ("FF000000", "FFFFFF00", False), (1, None, True), (0, "FF000000", True)])
def test_letters_that_can_be_read_are_not_named(api, run, front, back, theme):
    assert not read(api, run, coloured(front, back, False, theme), "a.xlsx")["warnings"]


def test_bars_signs_and_scales_are_only_mentioned(api, run):
    def fill(kind):
        def of(book, sheet):
            sheet.write_column("A1", ["Baki", 500, 700])
            sheet.conditional_format("A2:A3", kind)

        return of

    for kind in ({"type": "2_color_scale"}, {"type": "data_bar"}, {"type": "icon_set", "icon_style": "3_arrows"}):
        result = read(api, run, written(fill(kind)), "a.xlsx")
        assert warned(result) == {"cell_colours_not_read": {"count": 2, "places": ["sheet1/rows2-3"]}} and not serious(result)
    assert "cells_not_decided" in serious(read(api, run, written(fill({"type": "data_bar", "bar_only": True})), "a.xlsx"))


# Subtitles: C-46 ---------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("kind", ["srt", "vtt"])
@pytest.mark.parametrize("answer", ["2", "3", "0", "500", "2 orang", "2\n2", "2\n3", "Ya"])
def test_c46_no_line_of_a_subtitle_without_an_empty_one_behind_it_is_taken_for_a_number(api, run, kind, answer):
    text = f"1\n00:00:01,000 --> 00:00:02,000\n{answer}\n00:00:03,000 --> 00:00:04,000\nSaksi hadir.\n"
    result = read(api, run, (text if kind == "srt" else "WEBVTT\n\n" + text.replace(",", ".")).encode(), f"a.{kind}")
    assert "cues_damaged" in serious(result) and texts(result)[0].split()[-len(answer.split()) :] == answer.split() and texts(result)[-1] == "Saksi hadir."


@pytest.mark.parametrize("number", range(20))
def test_no_word_of_a_subtitle_file_goes_when_lines_between_are_lost(api, run, number):
    said, lines = [], []
    for n in range(1, 6):
        said.append(R.choice([str(R.randrange(1, 9)), str(n + 1), f"RM{R.randrange(100, 999)}", "Ya"]))
        lines += [str(n), f"00:00:0{n},000 --> 00:00:0{n},900", said[-1], ""]
    del lines[R.choice([n for n, line in enumerate(lines[:-1]) if not line])]
    result = read(api, run, "\n".join(lines).encode(), "a.srt")
    words = " ".join(texts(result)).split()
    assert all(words.count(one) >= said.count(one) for one in said) and "cues_damaged" in serious(result), lines


# Fields beside a correction, in every format: C-48, C-36 ----------------------------------------------------------------


def _word(kind: str):
    def make(before: str, value: str) -> bytes:
        document = Document()
        files.field(document.add_paragraph(before + " "), f"{kind} Baki", value)
        document.save(out := io.BytesIO())
        return out.getvalue()

    return make


def _slides(before: str, value: str) -> bytes:
    from lxml import etree
    from pptx import Presentation

    deck = Presentation()
    paragraph = deck.slides.add_slide(deck.slide_layouts[1]).placeholders[1].text_frame.paragraphs[0]
    paragraph.add_run().text = before + " "
    space = "http://schemas.openxmlformats.org/drawingml/2006/main"
    paragraph._p.append(etree.fromstring(f'<a:fld xmlns:a="{space}" id="{{00000000-0000-0000-0000-000000000001}}" type="datetime1"><a:t>{value}</a:t></a:fld>'))
    deck.save(out := io.BytesIO())
    return out.getvalue()


FORMATS = {
    "a.html": lambda before, value: web(f"<p>{before} <input value='{value}'></p>"), "a.docx": _word("MERGEFIELD"), "b.docx": _word("FORMTEXT"), "c.docx": _word("REF"),
    "a.pptx": _slides,
}  # fmt: skip


@pytest.mark.parametrize("name", FORMATS)
@pytest.mark.parametrize("value, text, fits", [
    ("RM500", "Balance RM500", True), ("RM500", "Balance RM500.50", False), ("RM500", "Balance RM600", False), ("RM500", "Balance -RM500", False),
    ("RM500", "Balance (RM500)", False), ("RM500", "Balance", False), ("Kedah", "To Perak", False), ("Kedah", "To Kedah", True), ("01", "Number 01", True), ("01", "Number 1", False),
])  # fmt: skip
def test_c48_a_correction_has_to_repeat_what_stands_fixed_in_every_format(api, run, name, value, text, fits):
    before = {"RM500": "Baki", "Kedah": "Ke", "01": "Nombor"}[value]
    data = FORMATS[name](before, value)
    segments = segments_of(api, run, data, name)
    lines = by_hand(segments, **{f"{before}_{value}": text})
    assert len(lines) == 1
    for edited in (True, False):
        ready = [{**lines[0], "edited": edited}]
        made, result = translated(api, run, data, name, segments=segments, translations=ready, target_language="en")
        # The notice repeats what could not be written.
        again = " ".join(t for t in texts(read(api, run, made, name)) if not t.startswith("Machine translation."))
        assert again.count(value) == 1, again
        if fits:
            assert text in again and not result.get("not_written")
        elif edited:
            assert result["not_written"] == [lines[0]["segment_id"]] and "corrections_not_written" in serious(result)


@pytest.mark.parametrize("name", FORMATS)
def test_made_corrections_beside_a_field(api, run, name):
    for _ in range(4):
        value = R.choice([f"RM{R.randrange(100, 99_999)}", f"{R.randrange(10, 28)}/12/2026", f"WXY{R.randrange(100, 9_999)}", R.choice(["Perak", "Kedah", "Johor"])])
        wrong = R.choice([f"{value}.50" if value[-1].isdigit() else f"{value}x", value[:-1], f"{value}0", "", f"{value[:-1]}x"])
        data = FORMATS[name]("Butir", value)
        segments = segments_of(api, run, data, name)
        for said, fits in ((value, True), (wrong, False)):
            ready = [{"segment_id": s["id"], "text": f"Item {said}".strip(), "edited": True} for s in segments if s["text"].startswith("Butir")]
            assert len(ready) == 1
            result = translated(api, run, data, name, segments=segments, translations=ready, target_language="en")[1]
            assert bool(result.get("not_written")) is not fits, (value, said)


# Figures: C-41, C-42, C-43 -----------------------------------------------------------------------------------------------


@pytest.mark.parametrize("source, other", [
    ("Saya menunggu setengah jam.", "I waited half a day."), ("Saya menunggu setengah jam.", "I waited half."), ("Saya menunggu setengah hari.", "I waited half an hour."),
    ("Saya tiba pada pukul 8 pagi.", "I arrived at 8."), ("Saya tiba pada pukul 10 pagi.", "I arrived at 10."), ("Kami bertemu jam 9 pagi.", "We met at nine."),
    ("Saya tiba pada pukul 8:15 pagi.", "I arrived at 8:15."), ("Tarikh akhir 12", "Deadline 12 May"), ("Tarikh akhir 12", "Deadline 12 March"), ("Tarikh akhir 12", "Deadline May 12"),
    ("Debit RM500 dan debit RM600.", "Debit RM500 and RM600."), ("Kredit RM500 dan kredit RM600.", "Credit RM500 and RM600."), ("Debit RM500 dan RM600.", "RM500 and debit RM600."),
    ("Debit RM500, debit RM600, kredit RM700.", "Debit RM500, credit RM600, credit RM700."), ("RM500 didebit dan RM600 dikredit.", "RM500 was credited and RM600 was debited."),
])  # fmt: skip
def test_c41_c42_c43_a_word_that_belongs_to_a_figure_is_used_once(source, other):
    assert numbers_differ(source, other, "en") and numbers_differ(other, source, "ms")


@pytest.mark.parametrize("source, other", [
    ("Saya menunggu setengah jam.", "I waited half an hour."), ("Saya menunggu setengah jam.", "I waited 30 minutes."), ("Cuti setengah hari.", "Half a day of leave."),
    ("Saya tiba pada pukul 8 pagi.", "I arrived at 08:00."), ("Saya tiba pada pukul 10:15 pagi.", "I arrived at 10:15."), ("Tarikh akhir 12 Mei", "Deadline 12 May"),
    ("RM500 didebit dan RM600 dikredit.", "RM500 was debited and RM600 was credited."), ("Debit RM500 dan kredit RM600.", "Debited RM500 and credited RM600."),
])  # fmt: skip
def test_the_same_in_other_words_gets_no_hint(source, other):
    assert not numbers_differ(source, other, "en") and not numbers_differ(other, source, "ms")
