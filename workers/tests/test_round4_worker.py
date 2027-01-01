"""Faults found by the fourth round of the independent audit in the worker, and the rule that came of it: a meaning that only follows
from looks is never stated as a fact. The place is named instead (contract section 36, principle 3)."""

from __future__ import annotations

import base64
import io
import random

import pytest
from PIL import Image, ImageDraw, ImageFont
from test_audit import outside_pdf, read, serious, texts, warned
from test_audit2 import translated, written
from test_round1 import by_hand, segments_of, web
from test_unread import PAGE, raw_pdf

from echoes_worker.speech.words import normal

# HTML: C-29, C-30, C-34, C-37 -------------------------------------------------------------------------------------------

BOXES = ".no::before { content: '☐ ' } @media all { .yes::before { content: '☑ ' } }"


@pytest.mark.parametrize("body, style", [
    ("<p class=x>Bayaran RM500</p>", "@media all { .x::before { content: 'BATAL ' } }"), ("<p class=yes>Saya setuju</p>", BOXES),
    ("<p class=x>Bayaran RM500</p>", "@supports (display: grid) { .x { text-decoration: line-through } }"),
    ("<p class=x>RM500</p>", ".x::before { content: '\\2212' }"), ("<p class=x>Bayaran RM500</p>", ".x::before { content: 'BATAL ' }"),
    ("<div><p class=x>RM500</p></div>", "div { .x { display: none } }"), ("<p class=x>Lulus</p>", ".x { transform: rotate(180deg) }"),
    ("<p><input type=checkbox checked hidden> Saya setuju</p>", ""), ("<p><input type=checkbox checked class=x> Saya setuju</p>", ".x { display: none }"),
    ("<p><input type=checkbox checked class=x> Saya setuju</p>", ".x { appearance: none }"), ("<p><input type=checkbox checked> Saya setuju</p>", ""),
    ("<p>Baki <input type=number value='1,200'></p>", ""), ("<p>Baki <input type=number value=RM500></p>", ""), ("<p>Tarikh <input type=date value=01/12/2026></p>", ""),
    ("<p>Kadar <input type=range max=100 value=120></p>", ""), ("<p><input type=radio name=a checked> Ya <input type=radio name=a checked> Tidak</p>", ""),
    ("<p>Keputusan <select size=01><option>Ditolak<option>Lulus</select></p>", ""),
])  # fmt: skip
def test_what_the_looks_of_a_page_mean_is_named_and_not_decided(api, run, body, style):
    result = read(api, run, web(f"<p>Pembukaan</p>{body}<p>Tamat.</p>", style), "a.html")
    assert "looks_not_decided" in serious(result)
    flagged = [s["text"] for s in result["segments"] if "compare_with_original" in s.get("flags", [])]
    # What a style sheet says holds for the whole file; what stands in a tag, for its paragraph.
    assert bool(flagged) is bool(warned(result)["looks_not_decided"].get("paragraphs")) is ("input" in body or "select" in body)
    assert not {"Pembukaan", "Tamat."} & set(flagged)


def test_c37_a_padded_size_is_a_number(api, run):
    page = "<p>Keputusan</p><select size={}><option>Ditolak<option>Lulus</select>"
    for size, shown in (("01", True), ("001", True), ("1", True), ("0", True), ("02", False)):
        assert ("Ditolak" in texts(read(api, run, web(page.format(size)), "a.html"))) is shown, size


@pytest.mark.parametrize("body, style", [
    ("<h1>Surat</h1><p>Bayaran <b>RM500</b></p><ul><li>satu<li>dua</ul><table><tr><td>a<td>b</table>", "p { line-height: 1.4; margin: 1em } td { border: 1px solid #333 }"),
    ("<p>Teks biasa</p>", "@media print { p { font-size: 12pt } }"),
    ("<blockquote>Katanya begitu</blockquote>", "blockquote { border-left: 2px solid }"),
    ("<p>RM500 <del>RM400</del></p>", ""),
])  # fmt: skip
def test_an_ordinary_page_carries_no_such_warning(api, run, body, style):
    assert "looks_not_decided" not in warned(read(api, run, web(body, style), "a.html"))


# PDF: C-31, C-40 ---------------------------------------------------------------------------------------------------------

BOX = "<span style='display:inline-block;width:11px;height:11px;border:1px solid #555'>{}</span>"
DOT = "<span style='display:block;width:5px;height:5px;margin:3px;background:#06f'></span>"


def test_c31_a_drawn_box_is_named_and_its_page_is_shown_to_ocr(api, run):
    seen = []
    api.on["ocr"] = lambda data, n: seen.append(n) or {"blocks": [{"text": "Bukan ini"}], "language": "ms"}
    rows = "".join(f"<p>{BOX.format(inside)} {word}</p>" for word, inside in (("Setuju", DOT), ("Bantah", ""), ("Batal", "")))
    result = read(api, run, outside_pdf(f"<p>Borang aduan</p>{rows}"), "a.pdf")
    said = " ".join(texts(result))
    assert seen and warned(result)["marks_not_decided"]["pages"] == [1] and "marks_not_decided" in serious(result)
    assert all(word in said for word in ("Setuju", "Bantah", "Batal")) and not set(said) & set("☑☐☒✓✔✗✘")


def test_c31_a_handle_or_a_square_beside_a_word_is_no_tick(api, run):
    square = "<span style='display:inline-block;width:7px;height:7px;background:#777'></span>"
    result = read(api, run, outside_pdf(f"<p>Nama: Siti {square}</p><p>{BOX.format('')} Padam</p>"), "a.pdf")
    assert not set(" ".join(texts(result))) & set("☑☐☒✓✔✗✘") and "marks_not_decided" in serious(result)


@pytest.mark.parametrize("body", [
    "<table border=1 style='border-collapse:collapse'>" + "<tr><td>Tarikh<td>Baki RM500</tr>" * 8 + "</table>",
    "<ul><li>satu<li>dua<li>tiga</ul><hr><p style='text-decoration:underline'>Tajuk</p>",
    "<div style='border:1px solid;padding:1em'><p>Kepada: Siti</p><p>Jumlah RM500</p></div>",
    "<div style='width:120px;height:50px;background:#036;color:white'>SYARIKAT</div><p>Surat rasmi</p>",
], ids=["table", "list", "frame", "logo"])  # fmt: skip
def test_ordinary_drawings_are_no_marks(api, run, body):
    assert "marks_not_decided" not in warned(read(api, run, outside_pdf(body), "a.pdf"))


def test_c40_a_field_without_a_name_takes_the_label_beside_it_or_is_named(api, run):
    def boxes(left: int, chosen: int) -> bytes:
        rows = range(len(PAGE))
        looks = "<< /N << /Yes 90 0 R /Off 91 0 R >> >>"
        empty = "<< /Type /XObject /Subtype /Form /BBox [0 0 12 12] /Length 0 >>\nstream\n\nendstream"
        fields = [
            f"/Subtype /Widget /Rect [{left} {778 - 20 * n} {left + 12} {790 - 20 * n}] /FT /Btn /T (unknown-5-{n}) /AP {looks} "
            f"/V /{'Yes' if n == chosen else 'Off'} /AS /{'Yes' if n == chosen else 'Off'}"
            for n in rows
        ]
        return raw_pdf(fields, more={90: empty, 91: empty})

    for chosen in range(len(PAGE)):
        result = read(api, run, boxes(34, chosen), "a.pdf")
        said = "\n".join(texts(result))
        assert "marks_not_decided" not in warned(result) and "unknown" not in said
        for n, label in enumerate(PAGE):
            assert f"{label}: {'☑' if n == chosen else '☐'}" in said
        far = read(api, run, boxes(500, chosen), "a.pdf")
        assert "marks_not_decided" in serious(far)


# Excel: C-28 -------------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("look", [{"font_strikeout": True}, {"num_format": '"DITOLAK "0'}], ids=["strike", "words"])
@pytest.mark.parametrize("rule", [{"type": "formula", "criteria": "=TRUE"}, {"type": "cell", "criteria": "==", "value": 500}], ids=["formula", "value"])
def test_c28_a_rule_that_can_strike_out_or_reword_a_cell_is_named(api, run, look, rule):
    def fill(book, sheet):
        sheet.write_column("A1", ["Baki", 500, 700])
        sheet.conditional_format("A2:A3", {**rule, "format": book.add_format(look)})

    result = read(api, run, written(fill), "a.xlsx")
    assert "cells_not_decided" in serious(result) and warned(result)["cells_not_decided"] == {"count": 2, "places": ["sheet1/rows2-3"]}
    assert {s["text"] for s in result["segments"]} >= {"500", "700"}


def test_c28_a_rule_that_colours_is_named_too(api, run):
    def fill(book, sheet):
        sheet.write_column("A1", ["Baki", 500, 700])
        sheet.conditional_format("A2:A3", {"type": "cell", "criteria": ">", "value": 1, "format": book.add_format({"bg_color": "#ffc7ce", "bold": True})})

    assert warned(read(api, run, written(fill), "a.xlsx")) == {"cells_not_decided": {"count": 2, "places": ["sheet1/rows2-3"]}}


# Subtitles: C-20 ---------------------------------------------------------------------------------------------------------

CUES = "1\n00:00:01,000 --> 00:00:02,000\nSaya bayar.\n\n2\n{}\n\n3\n00:00:06,000 --> 00:00:07,000\nTamat.\n"


@pytest.mark.parametrize("kind", ["srt", "vtt"])
@pytest.mark.parametrize("payload", ["500.00", "500", "123456", "RM500", "12:30"])
@pytest.mark.parametrize("form", ["{}", "00:00:03,000 -> 00:00:05,000\n{}", "00:00:03\n{}"], ids=["no time", "arrow", "cut"])
def test_c20_figures_behind_the_number_of_a_cue_are_kept(api, run, kind, payload, form):
    text = CUES.format(form.format(payload))
    result = read(api, run, (text if kind == "srt" else "WEBVTT\n\n" + text.replace(",", ".")).encode(), f"a.{kind}")
    assert payload in " ".join(texts(result)).split() and serious(result) == {"cues_damaged"}


# Pictures: C-35 ----------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("page, shown, both", [("☐", "☑", True), ("☑", "☐", True), ("☐", "☐", False), ("☑", "☒", True)])
def test_c35_opposite_answers_of_page_and_picture_are_both_kept(api, run, page, shown, both):
    words = "Saya setuju dengan bayaran"
    image = Image.new("RGB", (670, 80), "white")
    ImageDraw.Draw(image).text((5, 5), f"{shown} {words}", fill="black", font=ImageFont.truetype("DejaVuSans.ttf", 38))
    image.save(out := io.BytesIO(), "PNG")
    source = f"data:image/png;base64,{base64.b64encode(out.getvalue()).decode()}"
    api.on["ocr"] = lambda *_: {"blocks": [{"text": f"{shown} {words}"}], "language": "ms"}
    result = read(api, run, outside_pdf(f"<p>{page} {words}</p><img width=400 src='{source}'>"), "a.pdf")
    assert texts(result) == [f"{page} {words}", *([f"{shown} {words}"] if both else [])]
    assert all(("disagreement" in s.get("flags", [])) is both for s in result["segments"])


def test_c35_signs_of_choice_are_part_of_what_a_text_says():
    assert len({normal(f"{sign} Setuju") for sign in ("☐", "☑", "☒", "")}) == 4 and normal("✓ Setuju") == normal("☑ Setuju")


# Translated forms: C-36, C-21 --------------------------------------------------------------------------------------------


@pytest.mark.parametrize("body, source, text", [
    ("<p><input type=checkbox checked> Setuju</p>", "☑ Setuju", "☐ Agree"), ("<p><input type=checkbox> Setuju</p>", "☐ Setuju", "☑ Agree"),
    ("<p>Baki <input value=RM500></p>", "Baki RM500", "Balance RM500.50"), ("<p>Baki <input value=RM500></p>", "Baki RM500", "Balance -RM500"),
    ("<p>Baki <input value=RM500></p>", "Baki RM500", "Balance RM5000"),
])  # fmt: skip
def test_c36_a_correction_that_contradicts_a_fixed_answer_is_quoted_and_not_written(api, run, body, source, text):
    segments = segments_of(api, run, web(body), "a.html")
    lines = [{"segment_id": s["id"], "text": text, "edited": True} for s in segments if s["text"] == source]
    made, result = translated(api, run, web(body), "a.html", segments=segments, translations=lines, target_language="en")
    assert result["not_written"] == [lines[0]["segment_id"]] and "corrections_not_written" in serious(result)
    notice, page = made.decode().split("</small>")
    assert text in notice and text not in page


@pytest.mark.parametrize("body, source, text", [
    ("<p>Dari <input value=Johor> ke <input value=Kedah></p>", "Dari Johor ke Kedah", "To Kedah from Johor"),
    ("<p>Bayaran <input value=RM500> dari <input value=Siti></p>", "Bayaran RM500 dari Siti", "Siti paid RM500"),
])  # fmt: skip
def test_c21_no_field_stands_twice_when_a_correction_has_them_in_another_order(api, run, body, source, text):
    segments = segments_of(api, run, web(body), "a.html")
    lines = by_hand(segments, **{source.replace(" ", "_"): text})
    made, result = translated(api, run, web(body), "a.html", segments=segments, translations=lines, target_language="en")
    if result.get("not_written"):
        assert "corrections_not_written" in serious(result) and text in made.decode().split("</small>")[0]
        assert text not in made.decode().split("</small>")[1]
    else:
        assert texts(read(api, run, made, "b.html"))[-1] == text


def test_c36_a_machine_line_with_another_answer_leaves_the_source(api, run):
    api.on["translate"] = lambda data, n: {"segments": [{"id": s["id"], "text": "☑ Agree"} for s in data["segments"]]}
    body = web("<p><input type=checkbox> Saya setuju</p>")
    segments = segments_of(api, run, body, "a.html")
    lines = [{"segment_id": s["id"], "text": "☑ Agree", "edited": False} for s in segments]
    made, result = translated(api, run, body, "a.html", segments=segments, translations=lines, target_language="en")
    assert "Agree" not in made.decode() and "Saya setuju" in made.decode() and "lines_not_translated" in serious(result)


# Found by the made files, once their words were numbers too ---------------------------------------------------------------


@pytest.mark.parametrize("damaged", [
    "<p>Satu <a href='/x'>dua</a0 758174427</p>", "<header>Satu</header><p0758174427</p>", "<p><a href='/x''758174427</a> satu</p>",
    "<p>Satu</p><select><optgroup label=x>758174427</optgroup></select>", "<p>Satu</p><iframe src='x'>a<footer>758174427</footer>",
    "<p>Satu</p><selecx><option selected label=758174427></option></selecx>",
    "<p>Satu</p><input placeholder=\"Nama><button>758174427</button><input type=\"submit\" value=\"Hantar\">",
])  # fmt: skip
def test_words_that_a_damaged_tag_takes_in_are_named(api, run, damaged):
    assert "text_not_read" in serious(read(api, run, web(damaged), "a.html"))


@pytest.mark.parametrize("sound", [
    '<p title="a < b">Satu</p>', '<p title="<b>x</b>" class="y">Satu</p>', '<p id="a"class="b">Satu</p>',
    '<p><a href="?q=">Satu</a> <b class="x">dua</b></p>', "<p title='<i>'>Satu</p>",
])  # fmt: skip
def test_a_sound_tag_with_signs_in_its_values_is_no_damage(api, run, sound):
    assert "text_not_read" not in serious(read(api, run, web(sound), "a.html"))


@pytest.mark.parametrize("text, kept", [
    ("1\n00:00:01,000 --> 00:00:02,000\nSatu.\n\n758174427\n", "758174427"),
    ("1\n00:00:01,000 --> 00:00:02,000\nSatu.\n\n2\n09:00 - 10:00\n", "2 09:00 - 10:00"),
])  # fmt: skip
def test_figures_without_a_time_are_no_number_of_a_cue(api, run, text, kept):
    result = read(api, run, text.encode(), "a.srt")
    assert texts(result) == ["Satu.", kept] and serious(result) == {"cues_damaged"}


def test_a_picture_with_a_wrong_checksum_is_read_and_named(api, run):
    image = Image.new("RGB", (400, 90), "white")
    ImageDraw.Draw(image).text((20, 10), "BATAL", fill="red", font_size=60)
    image.save(out := io.BytesIO(), "PNG")
    data = bytearray(out.getvalue())
    data[data.index(b"IEND") - 6] ^= 1  # in the checksum of the picture itself
    api.on["ocr"] = lambda *_: {"blocks": [{"text": "BATAL"}], "language": "ms"}
    page = web(f"<p>Satu</p><img src='data:image/png;base64,{base64.b64encode(data).decode()}'>")
    result = read(api, run, page, "a.html")
    assert texts(result) == ["Satu", "BATAL"] and "pictures_not_read" in serious(result)


@pytest.mark.parametrize("old, new", [(b"/Subtype /Image", b"/Subtype /Imag0"), (b"/Predictor", b"/Predi0tor"), (b"stream\nx", b"st\xffeam\nx")])
def test_a_picture_of_a_pdf_that_nobody_draws_any_more_is_named(api, run, old, new):
    image = Image.new("RGB", (400, 90), "white")
    ImageDraw.Draw(image).text((20, 10), "BATAL", fill="red", font_size=60)
    image.save(out := io.BytesIO(), "PNG")
    api.on["ocr"] = lambda *_: {"blocks": [{"text": "BATAL"}], "language": "ms"}
    whole = outside_pdf(f"<p>Bayaran telah dibuat</p><img src='data:image/png;base64,{base64.b64encode(out.getvalue()).decode()}'>")
    at = whole.index(old, whole.index(b"/Subtype /Image") - 200 if new.startswith(b"/") else whole.index(b"/Subtype /Image"))
    assert not read(api, run, whole, "a.pdf")["warnings"]
    assert "file_repaired" in serious(read(api, run, whole[:at] + new + whole[at + len(old) :], "a.pdf"))


# The three kinds that the made files of before did not try ---------------------------------------------------------------


@pytest.mark.parametrize("seed", range(6))
def test_labels_that_are_the_same_with_other_states_are_told_apart_or_named(api, run, seed):
    """Two files that differ in one state only: the text differs, or both carry a serious warning."""
    r = random.Random(seed)
    label = r.choice(["Setuju", "Ya", "Saya mengaku"])
    states = [r.random() < 0.5 for _ in range(r.randrange(2, 6))]
    turned = states[:]
    turned[r.randrange(len(states))] ^= True

    def html(some: list[bool]) -> bytes:
        return web("".join(f"<p><input type=checkbox{' checked' * on}> {label}</p>" for on in some))

    def pdf(some: list[bool]) -> bytes:
        return outside_pdf("".join(f"<p>{BOX.format(DOT if on else '')} {label}</p>" for on in some))

    def styled(some: list[bool]) -> bytes:
        return web("".join(f"<p class={'yes' if on else 'no'}>{label}</p>" for on in some), BOXES)

    api.on["ocr"] = lambda *_: {"blocks": [{"text": label}], "language": "ms"}
    for make, name in ((html, "a.html"), (pdf, "a.pdf"), (styled, "a.html")):
        one, two = (read(api, run, make(some), name) for some in (states, turned))
        named = {"looks_not_decided", "marks_not_decided"}
        assert texts(one) != texts(two) or (named & serious(one) and named & serious(two)), name
