"""Text that is easy to lose without a word: filled-in form fields, pictures inside documents, recordings of unknown length."""

from __future__ import annotations

import io
import shutil
import struct
import subprocess

import files
import pytest
from docx import Document
from openpyxl import Workbook
from openpyxl.drawing.image import Image as SheetImage
from pptx import Presentation
from pptx.util import Inches
from test_audit import read, refuse_ai, serious, texts, warned
from test_media_jobs import context

PAGE = [f"Application for leave, part {n}: to be filled in by the employee." for n in range(1, 5)]


def raw_pdf(
    widgets: list[str], form: str = "", catalog: str = "", more: dict[int, str] | None = None, scanned: bool = False
) -> bytes:
    """A PDF written by hand. Widgets are objects 10, 11 and so on."""
    lines = " ".join(f"({line}) Tj 0 -20 Td" for line in PAGE)
    content = f"BT /F1 12 Tf 50 780 Td {lines} ET"
    if scanned:
        content = "0 0 0 rg 60 650 300 100 re f"
    ids = [10 + n for n in range(len(widgets))]
    objects = {
        1: f"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{' '.join(f'{i} 0 R' for i in ids)}] {form} >> {catalog} >>",
        2: "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        3: "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> "
        f"/Annots [{' '.join(f'{i} 0 R' for i in ids)}] >>",
        4: f"<< /Length {len(content)} >>\nstream\n{content}\nendstream",
        5: "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        **{i: f"<< /Type /Annot /P 3 0 R {w} >>" for i, w in zip(ids, widgets, strict=True)},
        **(more or {}),
    }
    out, places = bytearray(b"%PDF-1.7\n"), {}
    for number, body in objects.items():
        places[number] = len(out)
        out += f"{number} 0 obj\n{body}\nendobj\n".encode("latin-1")
    start = len(out)
    out += b"xref\n0 1\n0000000000 65535 f \n"
    for number, at in places.items():
        out += f"{number} 1\n{at:010d} 00000 n \n".encode()
    out += f"trailer\n<< /Size {max(objects) + 1} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n".encode()
    return bytes(out)


def widget(row: int, rest: str) -> str:
    return f"/Subtype /Widget /Rect [100 {600 - 30 * row} 300 {620 - 30 * row}] {rest}"


TAMIL = "கோயில்"


def form_pdf(scanned: bool = False) -> bytes:
    return raw_pdf(
        [
            widget(0, "/FT /Tx /T (name) /TU (Full name) /V (Siti Aminah)"),
            widget(1, f"/FT /Tx /T (Text2) /V <FEFF{TAMIL.encode('utf-16-be').hex()}>"),
            widget(2, "/FT /Ch /Ff 131072 /T (State) /Opt [[(SEL) (Selangor)] [(JHR) (Johor)]] /V (SEL)"),
            widget(3, "/FT /Btn /T (agree) /TU (I agree) /V /Yes /AS /Yes"),
            widget(4, "/FT /Btn /T (refuse) /TU (I refuse) /AS /Off"),
            widget(5, "/Parent 50 0 R /AS /Kahwin"),
            widget(6, "/Parent 50 0 R /AS /Off"),
            widget(7, "/FT /Tx /T (empty) /TU (Left empty)"),
            widget(8, "/FT /Tx /T (hidden) /V (kept out of sight) /F 2"),
            widget(9, "/FT /Tx /T (round) /V (goes round) /Parent 51 0 R"),
        ],
        more={
            50: "<< /FT /Btn /Ff 32768 /T (Status) /V /Kahwin /Kids [15 0 R 16 0 R] >>",
            51: "<< /T (loop) /Parent 51 0 R >>",
        },
        scanned=scanned,
    )


def test_filled_form_fields_are_read_with_label_and_place(api, run):
    result = read(api, run, form_pdf(), "a.pdf", "application/pdf")
    fields = {s["text"]: s["locator"] for s in result["segments"] if "/field" in s["locator"]}
    assert list(fields) == [
        "Full name: Siti Aminah", TAMIL, "State: Selangor", "I agree: ☑", "I refuse: ☐", "Status: Kahwin", "round: goes round",
    ]  # fmt: skip
    assert fields["Full name: Siti Aminah"] == "page1/field1@100,222,300,242"
    assert any(PAGE[0] in t for t in texts(result)) and result["warnings"] == []


def test_form_fields_survive_the_reading_of_a_scanned_page(api, run):
    data = form_pdf(scanned=True)
    api.on["ocr"] = lambda d, n: {"blocks": [{"text": "Printed form"}], "language": "en"}
    assert {"Printed form", "Full name: Siti Aminah"} <= set(texts(read(api, run, data, "a.pdf", "application/pdf")))


def test_form_fields_are_in_the_translated_file(api, run):
    data = form_pdf()
    item = api.item(data, "a.pdf", "application/pdf")
    run("translate_file", {"item": item, "source_blob_id": api.blob(data), "target_language": "ms"})
    assert "Siti Aminah" in str(api.purpose_calls("translate"))


@pytest.mark.parametrize("catalog", ["", "/NeedsRendering true"])
def test_a_form_that_only_adobe_can_draw_is_reported(api, run, catalog):
    widgets = [widget(0, "/FT /Tx /T (a) /V (b)")] if catalog else []
    result = read(api, run, raw_pdf(widgets, "/XFA (<xdp/>)", catalog), "a.pdf", "application/pdf")
    assert "form_not_read" in warned(result) and "form_not_read" in serious(result)


def test_an_xfa_form_with_ordinary_fields_is_read(api, run):
    data = raw_pdf([widget(0, "/FT /Tx /T (a) /TU (Name) /V (Siti)")], "/XFA (<xdp/>)")
    result = read(api, run, data, "a.pdf", "application/pdf")
    assert "Name: Siti" in texts(result) and result["warnings"] == []


# Pictures inside Office files -----------------------------------------------------------------------------------------


def small() -> io.BytesIO:
    from PIL import Image

    out = io.BytesIO()
    Image.radial_gradient("L").resize((5, 5)).save(out, "PNG")
    out.seek(0)
    return out


def scan(text: str = "SCANNED LETTER") -> io.BytesIO:
    return io.BytesIO(files.picture(text))


def word(*pictures: io.BytesIO) -> bytes:
    doc, out = Document(), io.BytesIO()
    doc.add_paragraph("Before the picture")
    for picture in pictures:
        doc.add_picture(picture)
    doc.add_paragraph("After the picture")
    doc.save(out)
    return out.getvalue()


def slides(*pages: list[io.BytesIO]) -> bytes:
    deck, out = Presentation(), io.BytesIO()
    for number, pictures in enumerate(pages, 1):
        slide = deck.slides.add_slide(deck.slide_layouts[5])
        slide.shapes.title.text = f"Title number {number}"
        for picture in pictures:
            slide.shapes.add_picture(picture, Inches(1), Inches(2))
    deck.save(out)
    return out.getvalue()


def workbook(*sheets: list[io.BytesIO]) -> bytes:
    book, out = Workbook(), io.BytesIO()
    book.remove(book.active)
    for number, pictures in enumerate(sheets, 1):
        sheet = book.create_sheet(f"Sheet {number}")
        sheet["A1"] = f"Words on sheet {number}"
        for picture in pictures:
            sheet.add_image(SheetImage(picture), "C3")
    book.save(out)
    return out.getvalue()


OFFICE = {
    "docx": (lambda: word(scan(), small(), scan("SECOND")), {"count": 2}),
    "pptx": (lambda: slides([], [scan(), small()], [scan("SECOND")]), {"count": 2, "slides": [2, 3]}),
    "xlsx": (lambda: workbook([small()], [scan(), scan("SECOND")]), {"count": 2, "sheets": [2]}),
}


@pytest.mark.parametrize("kind", OFFICE)
def test_pictures_in_office_files_are_read(api, run, kind):
    api.on["ocr"] = lambda d, n: {"blocks": [{"text": f"Words in picture {n}"}], "language": "en"}
    result = read(api, run, OFFICE[kind][0](), f"a.{kind}")
    found = [s for s in result["segments"] if s["text"].startswith("Words in picture")]
    assert len(found) == len(api.purpose_calls("ocr")) == 2 and result["warnings"] == []
    assert all("picture" in s["locator"] and s["model_call_id"] for s in found)
    assert len({s["locator"] for s in result["segments"]}) == len(result["segments"])
    assert [s["text"] for s in found] == ["Words in picture 1", "Words in picture 2"]
    if kind == "docx":
        assert texts(result)[0] == "Before the picture" and texts(result)[-1] == "After the picture"


@pytest.mark.parametrize("kind", OFFICE)
def test_pictures_are_reported_when_ai_is_off(api, run, kind):
    api.on["ocr"] = refuse_ai
    make, expected = OFFICE[kind]
    result = read(api, run, make(), f"a.{kind}")
    assert result["segments"] and warned(result) == {"pictures_not_read": expected}
    assert serious(result) == {"pictures_not_read"} and len(api.purpose_calls("ocr")) == 1


@pytest.mark.parametrize("kind", OFFICE)
def test_translated_files_say_that_pictures_stay_as_they_are(api, run, kind):
    make, expected = OFFICE[kind]
    data = make()
    job = {"item": api.item(data, f"a.{kind}", ""), "source_blob_id": api.blob(data), "target_language": "ms"}
    result = run("translate_file", job)
    assert warned(result)["pictures_not_read"] == expected and "pictures_not_read" in serious(result)


def test_small_or_repeated_pictures_are_not_sent_again(api, run):
    api.on["ocr"] = lambda d, n: {"blocks": [{"text": "Once"}], "language": "en"}
    result = read(api, run, slides([scan(), small()], [scan()]), "a.pptx")
    assert texts(result).count("Once") == 1 and len(api.purpose_calls("ocr")) == 1


@pytest.mark.parametrize("size,reported", [((4000, 3000), True), ((60, 5), False)])
def test_drawings_that_cannot_be_opened_are_reported(api, run, size, reported):
    drawing = struct.pack("<II4i4i4s", 1, 108, 0, 0, *size, 0, 0, 0, 0, b" EMF") + bytes(60)
    data = word(scan())
    data = files.replace(data, {"word/media/image1.png": drawing})
    result = read(api, run, data, "a.docx")
    assert warned(result) == ({"pictures_not_read": {"count": 1}} if reported else {})
    assert api.purpose_calls("ocr") == []


def test_a_receipt_inside_a_pdf_page_is_read(api, run):
    import base64

    from test_audit import outside_pdf

    receipt = base64.b64encode(files.picture("RECEIPT 42")).decode()
    lines = "".join(f"<p>Paragraph {n} of a letter with quite some words in it.</p>" for n in range(12))
    data = outside_pdf(f"{lines}<img style='width:70mm' src='data:image/png;base64,{receipt}'>{lines}")
    api.on["ocr"] = lambda d, n: {"blocks": [{"text": "RECEIPT 42"}], "language": "en"}
    result = read(api, run, data, "a.pdf", "application/pdf")
    assert [s["locator"] for s in result["segments"] if s["text"] == "RECEIPT 42"] == ["page1/picture1/p1"]
    api.on["ocr"] = refuse_ai
    assert warned(read(api, run, data, "a.pdf", "application/pdf")) == {"page_images_not_read": {"pages": [1]}}


# Recordings that do not say how long they are -------------------------------------------------------------------------


@pytest.mark.parametrize("header", [True, False])
def test_an_mp3_without_a_length_is_pointed_out(api, run, tmp_path, header):
    if not shutil.which("ffmpeg"):
        pytest.skip("ffmpeg is missing")
    path = tmp_path / "a.mp3"
    sound = ["-f", "lavfi", "-i", "sine=frequency=300:duration=6"]
    subprocess.run(["ffmpeg", "-v", "error", *sound, "-write_xing", str(int(header)), path], check=True)
    result = run("ingest_media", context(api, path.read_bytes(), "a.mp3"))
    assert warned(result) == ({} if header else {"length_not_stated": {}}) and not serious(result)
