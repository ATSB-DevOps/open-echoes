"""Reading documents, refusing dangerous ones, and translating Office files in place."""

from __future__ import annotations

import io
import zipfile

import files
import pytest
from docx import Document
from docx.oxml.ns import qn
from fake_api import shout
from openpyxl import load_workbook
from pptx import Presentation

from echoes_worker.documents.markers import intact
from echoes_worker.documents.pdf import reading_order
from echoes_worker.documents.rules import translatable
from echoes_worker.render.labels import Labels


def ingest(api, data: bytes, name: str, mime: str = "application/octet-stream") -> dict:
    return {"item": api.item(data, name, mime), "source_blob_id": api.blob(data)}


def translate(api, run, data: bytes, name: str, language: str = "ms", **more) -> tuple[bytes, dict]:
    result = run("translate_file", {**ingest(api, data, name), "target_language": language, **more})
    assert api.uploads[result["blob_id"]]["kind"] == "translated_file"
    return api.blobs[result["blob_id"]], result


def codes(result: dict) -> list[str]:
    return [w["code"] for w in result["warnings"]]


def by_place(result: dict) -> dict[str, str]:
    return {s["locator"]: s["text"] for s in result["segments"]}


# Reading ------------------------------------------------------------------------------------------------------------


def test_word_paragraphs_have_stable_places(api, run):
    data = files.docx()
    found = by_place(run("ingest_document", ingest(api, data, "a.docx")))
    assert found["body/p1"] == "Interview notes"
    assert found["body/p2"] == "The witness did not sign the second letter that day."
    assert found["body/p3"] == "See the policy page and page 7 of the file."
    assert found["body/p4"] == "First line\nafter the break"
    assert found["body/t1/r2/c1/p1"] == "Total paid"
    assert found["header1/p1"] == "Strictly confidential"
    assert by_place(run("ingest_document", ingest(api, data, "a.docx"))) == found


def test_slides_tables_groups_and_notes(api, run):
    found = by_place(run("ingest_document", ingest(api, files.pptx(), "a.pptx")))
    assert found["slide1/shape1/p1"] == "Case overview"
    assert found["slide1/shape2/p1"] == "Money moved twice"
    assert found["slide1/shape3/r2/c1/p1"] == "Savings"
    assert "Inside a group" in found.values()
    assert found["slide1/notes/p1"] == "Ask about the director"


def test_workbook_cells_show_what_a_reader_sees(api, run):
    found = by_place(run("ingest_document", ingest(api, files.xlsx(), "a.xlsx")))
    assert found["Payments!A2"] == "Office rent" and found["Payments!B2"] == "1,200.50"
    assert found["Notes!B3"] == "Checked by the auditor"


def test_pdf_paragraphs_have_page_and_box_and_scans_are_read_by_a_model(api, run):
    text = ["The first paragraph of the letter is here.", "The second paragraph follows after a gap."]
    result = run("ingest_document", ingest(api, files.pdf(text, None, ["The last page has text as well."]), "a.pdf"))
    places = [s["locator"] for s in result["segments"]]
    assert places[0].startswith("page1/p1@") and len(places[0].split("@")[1].split(",")) == 4
    assert places[2:4] == ["page2/p1", "page2/p2"] and places[4].startswith("page3/p1@")
    assert [s["text"] for s in result["segments"][:2]] == text
    assert result["segments"][2]["model_call_id"] == "ocr-1" and "model_call_id" not in result["segments"][0]
    assert len(api.purpose_calls("ocr")) == 1 and api.purpose_calls("ocr")[0]["mime"] == "image/png"


def test_tamil_pdf_that_lost_vowel_signs_is_read_from_the_picture(api, run):
    # This writer does not record the signs drawn before a consonant. The text would look fine and be wrong.
    data = files.pdf(["நான் கோலாலம்பூரில் உள்ள கொள்முதல் நிறுவனத்தில் வேலை செய்கிறேன்."])
    result = run("ingest_document", ingest(api, data, "a.pdf"))
    assert result["segments"][0]["model_call_id"] == "ocr-1"


def test_tamil_in_the_order_of_drawing_is_put_right():
    drawn = "\N{TAMIL VOWEL SIGN E}\N{TAMIL LETTER KA}\N{TAMIL VOWEL SIGN AA}ள் \N{TAMIL VOWEL SIGN EE}\N{TAMIL LETTER VA}லை"
    assert reading_order(drawn) == "கொள் வேலை"
    assert reading_order("\N{TAMIL VOWEL SIGN EE}வ\N{TAMIL VOWEL SIGN AI}ல") == "வேலை"
    for right in ("கொள்முதல் வேலை செய்கிறேன்", "கை", "Total 5"):
        assert reading_order(right) == right


@pytest.mark.parametrize("kind", ["PNG", "JPEG", "WEBP", "TIFF", "BMP"])
def test_pictures_are_read_by_a_model(api, run, kind):
    result = run("ingest_document", ingest(api, files.picture(kind=kind), "a.bin"))
    assert by_place(result) == {"page1/p1": "Read from picture", "page1/p2": "Second block"}
    assert result["segments"][0]["language"] == "en"


def test_text_markdown_html_and_subtitles(api, run):
    def read(text: str, name: str) -> dict[str, str]:
        return by_place(run("ingest_document", ingest(api, text.encode(), name)))

    assert read("Satu.\nmasih satu\n\nDua.\n", "a.txt") == {"p1": "Satu.\nmasih satu", "p2": "Dua."}
    md = "# Title\n\nA line\nwrapped here.\n\n- item one\n\n```\ncode = 1\n```\n"
    assert read(md, "a.md") == {"p1": "Title", "p2": "A line wrapped here.", "p3": "item one", "code1": "code = 1"}
    html = "<html><script>alert(1)</script><body><h1>Head</h1><div>Loose <b>bold</b> text<p>Para</p></div></body></html>"
    assert read(html, "a.html") == {"p1": "Head", "p2": "Loose bold text", "p3": "Para"}
    result = run("ingest_document", ingest(api, b"1\n00:00:01,500 --> 00:00:03,000\n<i>Hello</i>\nthere\n", "a.srt"))
    assert result["segments"] == [{"flags": [], "text": "Hello there", "locator": "cue1", "start_ms": 1500, "end_ms": 3000}]


def test_old_encodings_are_understood(api, run):
    text = "மலேசியா 会计部门 café"
    result = run("ingest_document", ingest(api, text.encode("utf-16"), "a.txt"))
    assert result["segments"][0]["text"] == text


def test_web_page_keeps_the_article_and_drops_the_menu(api, run):
    article = "".join(f"<p>Perenggan nombor {n} menerangkan kes ini dengan panjang lebar dan jelas.</p>" for n in range(6))
    page = f"""<html><head><title>Kenyataan media</title><script>fetch('http://evil.test')</script></head><body>
      <nav><ul><li><a href=/a>Menu satu</a></li><li><a href=/b>Menu dua</a></li></ul></nav>
      <article><h1>Kenyataan media</h1>{article}</article><footer>Hak cipta</footer></body></html>"""
    data = page.encode()
    context = {**ingest(api, data, "page"), "url": "https://www.sc.example/kenyataan", "content_type": "text/html"}
    result = run("ingest_web", context)
    texts = [s["text"] for s in result["segments"]]
    assert result["title"] == "Kenyataan media"
    assert sum(t.startswith("Perenggan") for t in texts) == 6
    assert not any("Menu" in t or "evil" in t or "Hak cipta" in t for t in texts)
    assert result["segments"][0]["locator"] == "p1"


def test_web_address_that_leads_to_a_pdf(api, run):
    data = files.pdf(["A public notice with enough text to read."])
    context = {**ingest(api, data, "x"), "url": "https://a.test/n.pdf?x=1", "content_type": "application/pdf"}
    assert run("ingest_web", context)["segments"][0]["text"].startswith("A public notice")


# Refusing -----------------------------------------------------------------------------------------------------------


def _with_type(data: bytes, old: str, new: str) -> bytes:
    types = files.part(data, "[Content_Types].xml").replace(old.encode(), new.encode())
    return files.replace(data, {"[Content_Types].xml": types})


def dangerous() -> dict[str, tuple[bytes, str]]:
    word = files.docx()
    main = files.part(word, "word/document.xml")
    entity = b'<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a SYSTEM "file:///etc/passwd">]>' + main.split(b"?>", 1)[1]
    bomb = io.BytesIO()
    with zipfile.ZipFile(bomb, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("[Content_Types].xml", files.part(word, "[Content_Types].xml"))
        z.writestr("word/document.xml", b"0" * (80 * 1024 * 1024))
    many = io.BytesIO()
    with zipfile.ZipFile(many, "w") as z:
        for n in range(7000):
            z.writestr(f"a{n}.xml", b"")
    macro_type = "application/vnd.ms-word.document.macroEnabled.main+xml"
    plain_type = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
    return {
        "zip bomb": (bomb.getvalue(), "archive_refused"),
        "thousands of parts": (many.getvalue(), "archive_refused"),
        "macro part": (files.replace(word, {"word/vbaProject.bin": b"x"}), "macros_refused"),
        "macro type renamed to docx": (_with_type(word, plain_type, macro_type), "macros_refused"),
        "activex": (files.replace(word, {"word/activeX/activeX1.xml": b"<a/>"}), "macros_refused"),
        "excel 4 macros": (files.replace(files.xlsx(), {"xl/macrosheets/sheet1.xml": b"<a/>"}), "macros_refused"),
        "xml entities": (files.replace(word, {"word/document.xml": entity}), "xml_refused"),
        "xml entities in utf-16": (
            files.replace(
                word, {"word/document.xml": entity.decode().replace('"1.0"', '"1.0" encoding="utf-16"').encode("utf-16")}
            ),
            "xml_refused",
        ),
        "plain zip": (files.replace(many.getvalue()[:0] or _zip({"a.txt": b"x"}), {}), "unsupported_file"),
        "old or encrypted office": (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + bytes(600), "legacy_office"),
        "program": (b"MZ" + bytes(500), "unsupported_file"),
        "rtf": (b"{\\rtf1 hello}", "unsupported_file"),
        "empty": (b"", "file_empty"),
        "cut-off word file": (word[: len(word) // 2], "file_damaged"),
        "cut-off pdf": (b"%PDF-1.7\n1 0 obj <<", "file_damaged"),
        "cut-off picture": (files.picture()[:400], "file_damaged"),
        "nothing but blanks": (b"   \n \n", "no_text"),
    }


def _zip(parts: dict[str, bytes]) -> bytes:
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        for name, data in parts.items():
            z.writestr(name, data)
    return out.getvalue()


@pytest.mark.parametrize("name", list(dangerous()))
def test_dangerous_and_damaged_files_are_refused(api, run, name):
    data, code = dangerous()[name]
    failure = run.fails("ingest_document", ingest(api, data, "report.docx"))
    assert failure["code"] == code and not failure["retryable"]
    assert failure["message"].endswith(".") and "report" not in failure["message"]


def test_a_huge_picture_is_refused_before_it_is_unpacked(api, run):
    from PIL import Image

    out = io.BytesIO()
    Image.new("1", (20_000, 20_000)).save(out, "PNG")
    assert run.fails("ingest_document", ingest(api, out.getvalue(), "a.png"))["code"] == "image_too_large"


def test_a_password_protected_pdf_is_named_as_such(api, run):
    # Standard security handler with a user password; the key material does not have to be right to be refused.
    body = (
        b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n"
        b"3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj\n"
        b"4 0 obj<</Filter/Standard/V 1/R 2/O<" + b"41" * 32 + b">/U<" + b"42" * 32 + b">/P -4>>endobj\n"
    )
    offsets = [body.index(b"%d 0 obj" % n) for n in range(1, 5)]
    xref = b"xref\n0 5\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % o for o in offsets)
    tail = b"trailer<</Size 5/Root 1 0 R/Encrypt 4 0 R/ID[<00><00>]>>\nstartxref\n%d\n%%%%EOF" % len(body)
    assert run.fails("ingest_document", ingest(api, body + xref + tail, "a.pdf"))["code"] == "password_protected"


# Translating in place -----------------------------------------------------------------------------------------------


def runs(paragraph) -> list[tuple[str, bool, bool, str | None]]:
    out = []
    for r in paragraph.runs:
        if r.text:
            color = str(r.font.color.rgb) if r.font.color and r.font.color.rgb else None
            out.append((r.text, bool(r.bold), bool(r.italic), color))
    return out


def test_word_translation_keeps_formatting_tables_headers_and_fields(api, run, show):
    source = files.docx()
    data, result = translate(api, run, source, "a.docx")
    (show / "translated.docx").write_bytes(data)
    doc = Document(io.BytesIO(data))
    p = doc.paragraphs
    assert p[0].text == "»INTERVIEW NOTES" and p[0].style.name == "Heading 1"
    assert runs(p[1]) == [
        ("»THE WITNESS ", False, False, None),
        ("DID NOT", True, False, None),
        (" SIGN THE ", False, False, None),
        ("SECOND LETTER", False, True, "C00000"),
        (" THAT DAY.", False, False, None),
    ]
    link = p[2]._p.find(qn("w:hyperlink"))
    assert "".join(t.text for t in link.iter(qn("w:t"))) == "POLICY PAGE"
    codes = [n.text for n in p[2]._p.iter(qn("w:instrText"))]
    kinds = [n.get(qn("w:fldCharType")) for n in p[2]._p.iter(qn("w:fldChar"))]
    assert codes == ["PAGE"] and kinds == ["begin", "separate", "end"]
    assert p[3].text == "»FIRST LINE\nAFTER THE BREAK"
    assert [p[4].text, p[5].text] == ["2,450.00", "INV-2024-001"]
    table = doc.tables[0]
    assert table.style.name == "Table Grid"
    assert [[c.text for c in row.cells] for row in table.rows] == [["»NAME", "»AMOUNT"], ["»TOTAL PAID", "1,200"]]
    assert table.cell(1, 0).paragraphs[0].runs[0].bold
    assert doc.sections[0].header.paragraphs[0].text == "»STRICTLY CONFIDENTIAL"
    assert files.part(data, "word/styles.xml") == files.part(source, "word/styles.xml")
    sent = [s["text"] for call in api.purpose_calls("translate") for s in call["segments"]]
    assert "INV-2024-001" not in sent and "2,450.00" not in sent
    assert result["warnings"] == []


def test_reordered_markers_move_the_formatting(api, run):
    def swap(data, count):
        out = []
        for s in data["segments"]:
            text = s["text"]
            if "second letter" in text:
                text = "Surat ⟦2⟧kedua⟦/2⟧ itu ⟦1⟧tidak⟦/1⟧ ditandatangani."
            out.append({"id": s["id"], "text": text})
        return {"segments": out}

    api.on["translate"] = swap
    data, _ = translate(api, run, files.docx(), "a.docx")
    assert [(t.strip(), b, i) for t, b, i, _ in runs(Document(io.BytesIO(data)).paragraphs[1])] == [
        ("Surat", False, False),
        ("kedua", False, True),
        ("itu", False, False),
        ("tidak", True, False),
        ("ditandatangani.", False, False),
    ]


def test_lost_markers_are_asked_for_again_then_simplified_but_never_lose_text(api, run):
    api.on["translate"] = lambda data, count: {
        "segments": [{"id": s["id"], "text": "Teks tanpa tanda"} for s in data["segments"]]
    }
    data, result = translate(api, run, files.docx(), "a.docx")
    doc = Document(io.BytesIO(data))
    assert result["warnings"] == [{"code": "formatting_simplified", "serious": False}]
    assert doc.paragraphs[1].text == "Teks tanpa tanda"
    assert len(list(doc.paragraphs[2]._p.iter(qn("w:fldChar")))) == 3  # the page number is still there
    assert len(api.purpose_calls("translate")) > 1


def test_human_corrections_of_source_and_translation_win(api, run):
    source = files.docx()
    segments = run("ingest_document", ingest(api, source, "a.docx"))["segments"]
    for n, s in enumerate(segments):
        s["id"] = f"seg{n}"
    places = {s["locator"]: s for s in segments}
    places["body/t1/r1/c1/p1"]["text"] = "Full name"
    chosen = [{"segment_id": places["body/p1"]["id"], "text": "Nota temu bual (disemak)"}]
    data, _ = translate(api, run, source, "a.docx", segments=segments, translations=chosen)
    doc = Document(io.BytesIO(data))
    assert doc.paragraphs[0].text == "Nota temu bual (disemak)"
    assert doc.tables[0].cell(0, 0).text == "»FULL NAME"
    sent = [s["text"] for call in api.purpose_calls("translate") for s in call["segments"]]
    assert "Interview notes" not in sent


def test_slides_keep_formatting_tables_and_notes(api, run, show):
    data, _ = translate(api, run, files.pptx(), "a.pptx")
    (show / "translated.pptx").write_bytes(data)
    slide = Presentation(io.BytesIO(data)).slides[0]
    assert slide.shapes.title.text == "»CASE OVERVIEW"
    parts = slide.placeholders[1].text_frame.paragraphs[0].runs
    assert [(r.text, bool(r.font.bold)) for r in parts] == [("»MONEY MOVED ", False), ("TWICE", True)]
    table = next(s for s in slide.shapes if s.has_table).table
    assert [c.text for row in table.rows for c in row.cells] == ["»ACCOUNT", "»BALANCE", "»SAVINGS", "900"]
    assert slide.notes_slide.notes_text_frame.text == "»ASK ABOUT THE DIRECTOR"
    group = next(s for s in slide.shapes if s.shape_type == 6)
    assert group.shapes[0].text_frame.text == "»INSIDE A GROUP"


def test_workbook_keeps_formulas_numbers_and_table_headings_in_step(api, run, show):
    data, result = translate(api, run, files.xlsx(), "a.xlsx")
    (show / "translated.xlsx").write_bytes(data)
    sheet = load_workbook(io.BytesIO(data))["Payments"]
    assert [sheet[c].value for c in ("A1", "A2", "A5", "A7")] == ["»DESCRIPTION", "»OFFICE RENT", "»TOTAL", "INV-2024-001"]
    assert [sheet[c].value for c in ("B5", "B6", "C5")] == ["=SUM(B2:B3)", '=COUNTIF(C2:C3,"Yes")', "=A2"]
    assert sheet["B2"].value == 1200.5 and sheet["B2"].number_format == "#,##0.00"
    assert sheet["A1"].font.bold and sheet["A1"].font.color.rgb == "00FF0000"
    assert sheet.column_dimensions["A"].width == 33
    # "Yes" is compared inside a formula, so changing it would change the result.
    assert sheet["C2"].value == "Yes" and "values_used_by_formulas_kept" in codes(result)
    names = [c.name for c in sheet.tables["Data"].tableColumns]
    assert names == [sheet[c].value for c in ("A1", "B1", "C1")]
    notes = load_workbook(io.BytesIO(data))["Notes"]
    assert notes["B2"].value == "»OFFICE RENT"
    sent = [s["text"] for call in api.purpose_calls("translate") for s in call["segments"]]
    assert sent.count("Office rent") == 1


def test_table_headings_named_in_formulas_are_kept(api, run):
    data, result = translate(api, run, files.xlsx(structured=True), "a.xlsx")
    sheet = load_workbook(io.BytesIO(data))["Payments"]
    assert [sheet[c].value for c in ("A1", "B1", "C1")] == ["Description", "Amount", "Status"]
    assert sheet["C5"].value == "=SUM(Data[Amount])"
    assert "table_headers_kept" in codes(result)


def test_outside_template_is_removed_from_the_copy(api, run):
    source = files.docx()
    rel = (
        b'<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        b'<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/attachedTemplate" '
        b'Target="http://evil.test/t.dotm" TargetMode="External"/></Relationships>'
    )
    settings = files.part(source, "word/settings.xml")
    at = settings.index(b">", settings.index(b"<w:settings")) + 1
    tag = b'<w:attachedTemplate xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rId1"/>'
    source = files.replace(
        source, {"word/_rels/settings.xml.rels": rel, "word/settings.xml": settings[:at] + tag + settings[at:]}
    )
    data, result = translate(api, run, source, "a.docx")
    assert b"evil.test" not in files.part(data, "word/_rels/settings.xml.rels")
    assert b"attachedTemplate" not in files.part(data, "word/settings.xml")
    assert codes(result) == ["external_template_removed"]


def test_text_formats_are_translated_in_place(api, run):
    def go(text: str, name: str) -> str:
        return translate(api, run, text.encode(), name)[0].decode()

    notice = " / ".join(Labels(locale)("machine_translation") for locale in ("en", "ms"))
    assert go("One two.\n\n12345\n\nThree four.\n", "a.txt") == f"[{notice}]\n\n»ONE TWO.\n\n12345\n\n»THREE FOUR.\n"
    assert go("## Head\n\n- item\n\n```\ncode here\n```\n| a col | 5 |\n", "a.md") == (
        f"*{notice}*\n\n## »HEAD\n\n- »ITEM\n\n```\ncode here\n```\n| »A COL | 5 |\n"
    )
    assert go("WEBVTT\n\n00:01.000 --> 00:02.000 align:start\nHello there\n", "a.vtt") == (
        f"WEBVTT\n\nNOTE\n{notice}\n\n00:01.000 --> 00:02.000 align:start\n»HELLO THERE\n"
    )
    html = go(
        '<html><body onload="x()"><p>Read <a href="https://a.test/">this page</a> now.</p><script>1</script></body></html>',
        "a.html",
    )
    assert '<p>»READ <a href="https://a.test/">THIS PAGE</a> NOW.</p>' in html
    assert "script" not in html and "onload" not in html and 'lang="ms"' in html


# Rules --------------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize(
    "text",
    ["", "123.45", "RM 5,000", "INV-2024-001", "=SUM(A1)", "https://a.test/x", "ali@a.test", "customer_id", "camelCase", "$x"],
)
def test_codes_and_numbers_are_not_translated(text):
    assert not translatable(text)


@pytest.mark.parametrize("text", ["Total", "YES", "是", "第1章", "நீ", "Bayaran RM 5,000", "Paid on 5 May"])
def test_words_are_translated(text):
    assert translatable(text)


def test_marker_check():
    source = "a ⟦1⟧b⟦/1⟧ c ⟦2/⟧"
    assert intact(source, "⟦2/⟧ x ⟦1⟧y⟦/1⟧")
    for bad in ("x ⟦1⟧y⟦/1⟧", "⟦/1⟧y⟦1⟧ ⟦2/⟧", "⟦1⟧y⟦2/⟧⟦/1⟧", "⟦1⟧y⟦/1⟧ ⟦2/⟧ ⟦3/⟧", "⟦1⟧y⟦/1⟧⟦1⟧z⟦/1⟧⟦2/⟧"):
        assert not intact(source, bad)
    assert shout(source) == "»A ⟦1⟧B⟦/1⟧ C ⟦2/⟧"
