"""Faults found by the third round of the independent audit in the worker. Each test failed before its fix. The kinds behind them are
tried on made lines and files in test_made_figures.py and test_made_documents.py."""

from __future__ import annotations

import base64
import io
import random

import files
import pytest
from docx import Document
from PIL import Image, ImageDraw
from test_audit import outside_pdf, read, serious, texts, warned
from test_audit2 import names, translated
from test_round1 import by_hand, segments_of, web


def picture(back: str, front: str, text: str = "BATAL RM500", size: tuple[int, int] = (500, 110), mode: str = "RGB") -> bytes:
    image = Image.new(mode, size, back)
    ImageDraw.Draw(image).text((size[0] // 25, 0), text, fill=front, font_size=size[1] // 2)
    out = io.BytesIO()
    image.save(out, "PNG")
    return out.getvalue()


def letter(data: bytes) -> bytes:
    doc, out = Document(), io.BytesIO()
    doc.add_paragraph("Invois RM500")
    doc.add_picture(io.BytesIO(data))
    doc.save(out)
    return out.getvalue()


# C-7 ---------------------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("data", [
    picture("#007f00", "#ff0000"), picture("#fefefe", "#ffffff"), picture("#00000000", "#ffffffff", mode="RGBA"),
    picture("#808080", "#7f7f7f", size=(40, 12)),
], ids=["red on green", "white on nearly white", "white on nothing", "small"])  # fmt: skip
def test_c7_only_a_picture_of_a_single_colour_is_passed_over(api, run, data):
    api.on["ocr"] = lambda *_: {"blocks": [{"text": "BATAL RM500"}], "language": "ms"}
    for made, name in ((letter(data), "a.docx"), (web(f"<p>Invois RM500</p><img src='data:image/png;base64,{base64.b64encode(data).decode()}'>"), "a.html")):
        assert texts(read(api, run, made, name)) == ["Invois RM500", "BATAL RM500"]


def test_c7_a_picture_of_a_single_colour_is_nothing_to_mention(api, run):
    result = read(api, run, letter(picture("#336699", "#336699")), "a.docx")
    assert texts(result) == ["Invois RM500"] and not result["warnings"]


def test_c7_the_further_pictures_of_a_moving_one_are_named(api, run):
    out = io.BytesIO()
    frames = [Image.new("RGB", (90, 40), colour) for colour in ("white", "red", "blue")]
    ImageDraw.Draw(frames[0]).text((5, 5), "A", fill="black")
    frames[0].save(out, "GIF", save_all=True, append_images=frames[1:])
    assert serious(read(api, run, out.getvalue(), "a.gif")) == {"pictures_not_read"}


# C-16, C-26, C-21: forms on pages ----------------------------------------------------------------------------------------


@pytest.mark.parametrize("body, found", [
    ("<p>Negeri</p><select><option value=1>x<option label=Johor selected value=2>01</select>", ["Negeri", "Johor"]),
    ("<p>Status</p><select><option value=1>x<option label=Lulus selected></option></select>", ["Status", "Lulus"]),
    ("<p>Status</p><select><optgroup label=A><option>x</optgroup><optgroup label=B><option selected>Gagal</optgroup></select>", ["Status", "Gagal"]),
    ("<label>Negeri <select><option>Johor<option selected>Kedah</select></label>", ["Negeri Kedah"]),
    ("<label>Nota <textarea>Tidak membayar\nRM500</textarea></label>", ["Nota Tidak membayar RM500"]),
    ("<label>Nama <input value=Siti><button>Padam</button></label>", ["Nama Siti", "Padam"]),
    ("<p>Nama <input value=Siti> <button>Padam</button></p>", ["Nama Siti", "Padam"]),
    ("<p>Tekan <button>Hantar</button> sekarang</p>", ["Tekan Hantar sekarang"]),
])  # fmt: skip
def test_c16_c26_an_answer_is_what_the_browser_shows_beside_its_label(api, run, body, found):
    result = read(api, run, web(body), "a.html")
    # What a field shows depends on the browser, so a page with fields always says that it has to be compared.
    assert texts(result) == found and serious(result) == {"looks_not_decided"}


BAKI = "<p>Baki <input value='RM500' readonly></p><p><input value='RM700' readonly> dibayar</p><label><input type=checkbox checked> Setuju</label>"


@pytest.mark.parametrize("edited", [False, True], ids=["machine", "person"])
def test_c21_a_reused_translation_does_not_repeat_what_a_field_shows(api, run, edited):
    segments = segments_of(api, run, web(BAKI), "a.html")
    ready = ["Balance RM500", "RM700 paid", "☑ I agree"]
    lines = [{"segment_id": s["id"], "text": t, "edited": edited} for s, t in zip(segments, ready, strict=True)]
    made, result = translated(api, run, web(BAKI), "a.html", segments=segments, translations=lines)
    again = texts(read(api, run, made, "b.html"))
    assert again[-3:] == ready and serious(result) == {"looks_not_decided"}


def test_c21_a_correction_that_a_field_contradicts_is_reported(api, run):
    segments = segments_of(api, run, web(BAKI), "a.html")
    lines = by_hand(segments, Baki_RM500="Balance RM600")
    made, result = translated(api, run, web(BAKI), "a.html", segments=segments, translations=lines)
    assert "corrections_not_written" in serious(result) and result["not_written"] == [lines[0]["segment_id"]]
    page = made.decode()
    assert "Balance RM600" in page.split("BAKI")[0] and page.count('value="RM500"') == 1


# C-20: subtitles ---------------------------------------------------------------------------------------------------------

CUES = "1\n00:00:01,000 --> 00:00:02,000\nSaya bayar RM500.\n\n2\n00:00:03,000 --> 00:00:05,000\nBukan saya.\n\n3\n00:00:06,000 --> 00:00:07,000\nTamat.\n"


@pytest.mark.parametrize("kind", ["srt", "vtt"])
@pytest.mark.parametrize("old, new, times, kept", [
    ("00:00:03,000 --> 00:00:05,000", "00:00:03,000 -> 00:00:05,000", (2000, 6000), "2 00:00:03,000 -> 00:00:05,000 Bukan saya."),
    ("00:00:03,000 --> 00:00:05,000", "00:00:03,000 --> 00:00:0", (2000, 6000), "2 00:00:03,000 --> 00:00:0 Bukan saya."),
    ("00:00:03,000 --> 00:00:05,000", "00:00:05,000 --> 00:00:03,000", (3000, 5000), "2 Bukan saya."),
    ("2\n00:00:03,000 --> 00:00:05,000\n", "", (2000, 6000), "Bukan saya."),
    ("00:00:05,000\nBukan saya.", "00:00:05,000 Bukan saya.", (3000, 5000), "2 Bukan saya."),
    ("2\n00:00:03,000 --> 00:00:05,000\nBukan saya.", "Bukan saya.\n2\n00:00:03,000 --> 00:00:05,000", (3000, 5000), "Bukan saya. 2"),
], ids=["arrow", "cut", "reversed", "no times", "same line", "above"])  # fmt: skip
def test_c20_a_damaged_subtitle_is_read_and_reported(api, run, kind, old, new, times, kept):
    assert old in CUES
    text = CUES.replace(old, new)
    data = text if kind == "srt" else "WEBVTT\n\n" + text.replace(",", ".")
    result = read(api, run, data.encode(), f"a.{kind}")
    # The 2 can be an answer as well, and a line that is not quite a time line can be something that was said.
    kept = kept if kind == "srt" else kept.replace(",", ".")
    assert texts(result) == ["Saya bayar RM500.", kept, "Tamat."] and serious(result) == {"cues_damaged"}
    assert (result["segments"][1]["start_ms"], result["segments"][1]["end_ms"]) == times


def test_c20_what_is_no_subtitle_is_no_damage(api, run):
    text = "WEBVTT - Temu bual\n\nNOTE dibuat oleh Ali\n\nSTYLE\n::cue { color: red }\n\nREGION\nid:a\n\nnama satu\n" + CUES[2:].replace(",", ".")
    result = read(api, run, text.encode(), "a.vtt")
    assert texts(result) == ["Saya bayar RM500.", "Bukan saya.", "Tamat."] and not result["warnings"]


# C-27: boxes that are only drawn -----------------------------------------------------------------------------------------

BOX = "<span style='display:inline-block;width:11px;height:11px;border:1px solid #555;border-radius:{}px;background:{}'>{}</span>"
INSIDE = "<span style='display:block;width:5px;height:5px;margin:3px;background:#06f'></span>"


def drawn(state: str, r: random.Random) -> str:
    if state == "☐":
        return BOX.format(r.choice([0, 2, 6]), "white", "")
    return BOX.format(r.choice([0, 2, 6]), "white", INSIDE)


def test_c27_a_drawn_box_is_named_and_no_state_is_stated(api, run):
    r = random.Random(20261227)
    api.on["ocr"] = lambda *_: {"blocks": [], "language": "ms"}
    for _ in range(4):
        wanted = [f"Saya mengaku perkara {n}" for n in range(8)]
        rows = [f"<p>{drawn(r.choice('☐☑'), r)} {label}</p>" for label in wanted]
        result = read(api, run, outside_pdf("".join(rows)), "a.pdf")
        assert " ".join(texts(result)) == " ".join(wanted) and serious(result) == {"marks_not_decided"}


def test_c27_lines_and_tables_are_no_boxes(api, run):
    page = "<ul><li>Satu</ul><table border=1><tr><td>1<td>2</table><p><u>digaris</u></p><p>" + 3 * "<span style='display:inline-block;width:12px;border:1px solid'>9</span>"
    result = read(api, run, outside_pdf(page + "</p>"), "a.pdf")
    assert not result["warnings"] and not any(sign in " ".join(texts(result)) for sign in "☐☑")


def test_c27_a_ring_around_an_answer_is_named(api, run):
    ring = "<svg width=90 height=40><ellipse cx=45 cy=20 rx=40 ry=17 fill=none stroke=red /></svg>"
    page = f"<p>Jawapan: Ya / Tidak</p><div style='position:relative'><p>Tidak</p><div style='position:absolute;left:-20px;top:-12px'>{ring}</div></div>"
    api.on["ocr"] = lambda *_: {"blocks": [], "language": "ms"}
    assert warned(read(api, run, outside_pdf(page), "a.pdf"))["marks_not_decided"]["pages"] == [1]


def test_form_boxes_that_nobody_ticked_are_told_apart_from_ticked_ones(api, run):
    from test_unread import raw_pdf, widget

    data = raw_pdf([widget(0, "/FT /Btn /T (a) /TU (Setuju) /V /Off /AS /Off"), widget(1, "/FT /Btn /T (b) /TU (Hadir) /V /Yes /AS /Yes")])
    assert {"Setuju: ☐", "Hadir: ☑"} <= set(texts(read(api, run, data, "a.pdf")))


def test_a_tick_from_a_font_of_signs_is_a_tick(api, run):
    from test_unread import raw_pdf

    def packed(text: str) -> str:
        return f"<< /Length {len(text)} >>\nstream\n{text}\nendstream"

    table = "begincmap 1 begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <53> <F0FC> endbfchar endcmap"
    fonts = "/Resources << /Font << /F1 5 0 R /F2 6 0 R >> >>"
    about = "<< /Type /FontDescriptor /FontName /ABCDEF+Wingdings-Regular /Flags 4 /FontBBox [0 0 1000 1000] >>"
    signs = f"/BaseFont /ABCDEF+Wingdings-Regular /ToUnicode 60 0 R /FontDescriptor {about}"
    data = raw_pdf([], more={
        3: f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R {fonts} >>",
        4: packed("BT /F2 12 Tf 50 780 Td (S) Tj /F1 12 Tf 20 0 Td (Saya mengaku menerima wang itu) Tj ET"),
        6: f"<< /Type /Font /Subtype /TrueType {signs} >>", 60: packed(table),
    })  # fmt: skip
    assert sorted(texts(read(api, run, data, "a.pdf"))) == ["Saya mengaku menerima wang itu", "✓"]  # the font names no widths


# Damage to a PDF ---------------------------------------------------------------------------------------------------------


def test_a_repaired_pdf_says_so(api, run):
    data = outside_pdf("<p>Invois RM500</p><p style='page-break-before:always'>Bukan saya</p>")
    assert not read(api, run, data, "a.pdf")["warnings"]
    at = data.index(b"stream\n") + 60
    broken = data[:at] + bytes([data[at] ^ 1]) + data[at + 1 :]
    assert "file_repaired" in serious(read(api, run, broken, "a.pdf"))


# Places that no reader looked at -------------------------------------------------------------------------------------------


def test_numbers_and_boxes_of_a_markdown_list_are_read_and_written_once(api, run):
    data = b"3. Bayar RM500\n- [x] Setuju\n- [ ] Hadir\n"
    segments = segments_of(api, run, data, "a.md")
    assert [s["text"] for s in segments] == ["3. Bayar RM500", "☑ Setuju", "☐ Hadir"]
    lines = [{"segment_id": s["id"], "text": t, "edited": False} for s, t in zip(segments, ("3. Pay RM500", "☑ Agreed", "☐ Present"), strict=True)]
    made = translated(api, run, data, "a.md", segments=segments, translations=lines)[0].decode()
    assert made.endswith("3. Pay RM500\n- [x] Agreed\n- [ ] Present\n")


def test_a_paragraph_in_an_unknown_part_of_word_is_named(api, run):
    data = files.docx()
    main = files.part(data, "word/document.xml").decode().replace("<w:t>2,450.00</w:t>", "<w:strange>Bukan saya</w:strange>", 1)
    assert "Bukan saya" in main
    assert "text_not_read" in serious(read(api, run, files.replace(data, {"word/document.xml": main.encode()}), "a.docx"))


@pytest.mark.parametrize("old, new", [(b"<v>", b"<vx>"), (b"<c ", b"<cx "), (b"<row ", b"<rowx ")])
def test_a_value_that_is_in_no_cell_is_named(api, run, old, new):
    from test_audit2 import written

    data = written(lambda book, sheet: sheet.write_column("A1", ["Bukan saya", "Tamat"]))
    page = files.part(data, "xl/worksheets/sheet1.xml")
    ends = (old.strip().replace(b"<", b"</").rstrip(b">") + b">", new.strip().replace(b"<", b"</").rstrip(b">") + b">")
    broken = page.replace(old, new, 1).replace(*ends, 1)
    assert broken != page and "text_not_read" in serious(read(api, run, files.replace(data, {"xl/worksheets/sheet1.xml": broken}), "a.xlsx"))


def test_a_header_of_a_sheet_in_an_unknown_element_is_named(api, run):
    from test_audit2 import written

    data = written(lambda book, sheet: (sheet.write("A1", "Tamat"), sheet.set_header("&CSulit")))
    assert "Sulit" in texts(read(api, run, data, "a.xlsx"))
    broken = files.part(data, "xl/worksheets/sheet1.xml").replace(b"headerFooter>", b"headerFooterx>")
    assert "text_not_read" in serious(read(api, run, files.replace(data, {"xl/worksheets/sheet1.xml": broken}), "a.xlsx"))


def test_a_text_in_a_damaged_chart_is_named(api, run):
    from test_audit2 import deck_with_chart

    data = deck_with_chart()
    (name,) = [n for n in names(data) if n.startswith("ppt/charts/chart")]
    chart = files.part(data, name)
    assert not serious(read(api, run, data, "a.pptx"))
    gone = files.part(data, "ppt/slides/_rels/slide1.xml.rels").replace(b"/chart", b"/chort")
    found = read(api, run, files.replace(data, {"ppt/slides/_rels/slide1.xml.rels": gone}), "a.pptx")
    assert "text_not_read" in serious(found)
    broken = chart.replace(b"<c:tx>", b"<c:tz>").replace(b"</c:tx>", b"</c:tz>")
    assert broken != chart and "text_not_read" in serious(read(api, run, files.replace(data, {name: broken}), "a.pptx"))


def test_a_form_on_a_sheet_is_named(api, run):
    control = b'<formControlPr xmlns="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" objectType="CheckBox" checked="Checked"/>'
    data = files.replace(files.xlsx(), {"xl/ctrlProps/ctrlProp1.xml": control})
    assert "form_not_read" in serious(read(api, run, data, "a.xlsx"))
