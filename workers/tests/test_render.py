"""Exports, statements, certificates and reports. Files are kept in ECHOES_TEST_OUTPUT when it is set."""

from __future__ import annotations

import base64
import hashlib
import io
import json
import math
import re
import time
import zlib

import files
import pypdfium2
import pytest
from docx import Document
from openpyxl import load_workbook
from PIL import Image, ImageDraw

TAMIL = "நான் கோலாலம்பூரில் உள்ள கொள்முதல் நிறுவனத்தில் வேலை செய்கிறேன்."
CHINESE = "我在吉隆坡的会计部门工作，负责审批付款。"
MALAY = "Saya bekerja sebagai akauntan di syarikat itu sejak 2019."


def text_of(data: bytes) -> str:
    document = pypdfium2.PdfDocument(data)
    text = " ".join(page.get_textpage().get_text_range() for page in document)
    return re.sub(r"\s+", " ", text.replace(chr(0xFFFE), "-"))


def picture_of(data: bytes, path, page: int = 0) -> Image.Image:
    image = pypdfium2.PdfDocument(data)[page].render(scale=1.6).to_pil()
    image.save(path)
    return image


def squeezed(text: str) -> str:
    return re.sub(r"\s+", "", text)


def words(text: str, start: int, step: int = 400) -> list[dict]:
    return [{"t": w, "s": start + n * step, "e": start + n * step + 350} for n, w in enumerate(text.split())]


def segment(n: int, text: str, speaker: str, language: str, **more) -> dict:
    start = n * 8_000
    return {
        "id": f"seg-{n}", "idx": n, "start_ms": start, "end_ms": start + 7_000, "speaker": speaker, "language": language,
        "text": text, "words": words(text, start), "locator": None, "revision": 0, "edited": False, "flags": [], **more,
    }  # fmt: skip


def base(api, **more) -> dict:
    data = b"recording"
    tamil = segment(1, TAMIL, "Speaker 2", "ta", flags=["no_timing"])
    differs = segment(2, "Surat itu ditandatangani oleh pengarah.", "Speaker 2", "ms", flags=["disagreement"])
    differs["words"][-1]["d"] = True
    return {
        "item": api.item(
            data, "temubual <01>.mp4", "video/mp4", kind="video", title="Temu bual saksi & rakan <A>", duration_ms=4_321_000,
            certified_at="2026-12-21T04:05:00Z", certified_by="Nurul Aina",
        ),
        "segments": [
            segment(0, MALAY, "Speaker 1", "ms"), tamil, differs,
            segment(3, CHINESE, "Speaker 1", "zh", words=[{"t": c, "s": 24_000, "e": 25_000} for c in CHINESE], edited=True, revision=2),
        ],
        "speakers": [
            {"label": "Speaker 1", "name": "Encik Ahmad", "role": "witness"},
            {"label": "Speaker 2", "name": "Pn. Devi", "role": "officer"},
        ],
        "locale": "en", "timezone": "Asia/Kuala_Lumpur", "organisation": "Suruhanjaya Contoh", "department": "Penguatkuasaan",
        "workspace": "Kes 14", "generated_at": "2026-12-25T03:00:00Z", "generated_by": "Lim Wei", "app_version": "0.1.0",
        **more,
    }  # fmt: skip


def translation() -> dict:
    lines = ["I have worked as an accountant at the company since 2019.", "I work at a procurement company in Kuala Lumpur.",
             "The letter was signed by the director.", "I work in the accounts department in Kuala Lumpur."]  # fmt: skip
    return {
        "id": "r1", "kind": "translation", "language": "en",
        "segments": [{"segment_id": f"seg-{n}", "text": t, "edited": n == 2} for n, t in enumerate(lines)],
    }  # fmt: skip


def export(api, run, form: str, **more) -> bytes:
    result = run("export", base(api, format=form, **more))
    assert api.uploads[result["blob_id"]]["kind"] == "export"
    return api.blobs[result["blob_id"]]


def is_archival(data: bytes) -> bool:
    """The file claims PDF/A-2a. That the claim holds was checked with veraPDF, which is not part of the test run."""
    for found in re.finditer(rb"stream\r?\n", data):
        try:
            stream = zlib.decompressobj().decompress(data[found.end() :])
        except zlib.error:
            continue
        if b"pdfaid" in stream:
            return re.search(rb'conformance(>|=")A', stream) is not None
    return False


def test_transcript_pdf_in_four_languages(api, run, show):
    data = export(api, run, "pdf")
    (show / "transcript.pdf").write_bytes(data)
    text = text_of(data)
    assert MALAY in text and TAMIL in text
    assert squeezed(CHINESE) in squeezed(text)
    assert "Encik Ahmad" in text and "Temu bual saksi & rakan <A>" in text
    assert is_archival(data)
    image = picture_of(data, show / "transcript.png")
    assert min(image.convert("L").getextrema()) < 80


def test_translation_pdf_sets_both_languages_side_by_side(api, run, show):
    data = export(api, run, "pdf", rendition=translation())
    (show / "translation.pdf").write_bytes(data)
    picture_of(data, show / "translation.png")
    text = text_of(data)
    assert TAMIL in text and "I work at a procurement company in Kuala Lumpur." in text
    page = pypdfium2.PdfDocument(data)[0]
    assert page.get_width() > page.get_height()


def test_summary_and_facts_name_their_sources(api, run, show):
    summary = {
        "id": "r",
        "kind": "summary",
        "language": "en",
        "points": [{"text": "He is an accountant.", "segment_ids": ["seg-0", "seg-3"]}],
    }
    text = text_of(export(api, run, "pdf", rendition=summary))
    assert "He is an accountant." in text and "00:00:24" in text
    facts = {
        "id": "r", "kind": "extraction", "language": "en", "gaps": [{"question": "Who signed?", "why": "No name."}],
        "entities": [{"type": "person", "text": "Pengarah", "segment_ids": ["seg-2"]}],
    }  # fmt: skip
    data = export(api, run, "pdf", rendition=facts)
    picture_of(data, show / "facts.png")
    assert "Who signed?" in text_of(data) and "00:00:16" in text_of(data)
    assert "Pengarah" in export(api, run, "txt", rendition=facts).decode()
    for rendition in (summary, facts):
        export(api, run, "docx", rendition=rendition)
        export(api, run, "json", rendition=rendition)


def test_word_text_and_json_exports(api, run, show):
    data = export(api, run, "docx")
    (show / "transcript.docx").write_bytes(data)
    doc = Document(io.BytesIO(data))
    everything = "\n".join(p.text for p in doc.paragraphs) + "\n".join(
        c.text for t in doc.tables for r in t.rows for c in r.cells
    )
    assert all(t in everything for t in (MALAY, TAMIL, CHINESE, "Encik Ahmad"))
    assert TAMIL in export(api, run, "txt").decode()
    out = json.loads(export(api, run, "json"))
    assert out["schema"] == "echoes.export/1" and [s["text"] for s in out["segments"]][1] == TAMIL
    both = Document(io.BytesIO(export(api, run, "docx", rendition=translation())))
    assert "The letter was signed by the director." in [c.text for t in both.tables for r in t.rows for c in r.cells][
        -20:
    ] or any("The letter was signed by the director." in c.text for t in both.tables for r in t.rows for c in r.cells)


def cues(text: str) -> list[tuple[float, float, str]]:
    out = []
    for block in text.strip().split("\n\n"):
        lines = block.split("\n")
        at = next((n for n, line in enumerate(lines) if " --> " in line), None)
        if at is None:
            continue
        start, end = (
            sum(float(p) * 60**n for n, p in enumerate(reversed(x.replace(",", ".").split(":"))))
            for x in lines[at].split(" --> ")
        )
        out.append((start, end, "\n".join(lines[at + 1 :])))
    return out


def test_subtitles_are_short_timed_and_safe(api, run):
    srt = export(api, run, "srt").decode()
    found = cues(srt)
    assert srt.startswith("1\n00:00:00,000 --> ")
    first = found[0][2].replace("\n", " ")
    # Words in dispute without another reading have no sign here, so the notice says that there are some.
    assert first.startswith("Passages with a mark that these subtitles do not show: 1.") and "[Encik Ahmad] Saya bekerja" in first
    assert all(0 < end - start <= 7.01 for start, end, _ in found)
    assert all(b[0] >= a[0] for a, b in zip(found, found[1:], strict=False))
    assert TAMIL in " ".join(c[2].replace("\n", " ") for c in found)
    vtt = export(api, run, "vtt", rendition=translation()).decode()
    assert vtt.startswith("WEBVTT\n\n") and "<v Encik Ahmad>" in vtt and "The letter was signed" in vtt.replace("\n", " ")


def signature(seed: int) -> str:
    image = Image.new("RGBA", (600, 220), (0, 0, 0, 0))
    points = [(30 + x, 110 + 70 * math.sin(x / (18 + seed * 5)) * math.cos(x / 90)) for x in range(0, 540, 3)]
    ImageDraw.Draw(image).line(points, fill=(16, 24, 80, 255), width=6)
    out = io.BytesIO()
    image.save(out, "PNG")
    return base64.b64encode(out.getvalue()).decode()


def statement(**more) -> dict:
    return {
        "id": "5c1f", "item_id": "i", "version": 3, "status": "locked", "language": "ms", "supplementary_to": None,
        "locked_at": "2026-12-22T06:00:00Z", "lock_valid": True, "content_sha256": "ab" * 32,
        "template": {
            "name": "Pernyataan saksi", "language": "ms", "style": "qa",
            "header_fields": [{"key": "name", "label": "Nama"}, {"key": "nric", "label": "No. K/P"}],
            "opening": "Saya memberi pernyataan ini dengan sukarela.", "closing": "Pernyataan ini benar sepanjang pengetahuan saya.",
        },
        "header": {"name": "Ahmad bin Ali", "nric": "800101-14-0000"},
        "blocks": [
            {"id": "b1", "type": "qa", "question": "Apakah pekerjaan anda?", "answer": MALAY, "segment_ids": ["seg-0"], "origin": "ai"},
            {"id": "b2", "type": "qa", "question": "நீங்கள் எங்கே வேலை செய்கிறீர்கள்?", "answer": TAMIL, "segment_ids": ["seg-1"], "origin": "human"},
            {"id": "b3", "type": "para", "text": CHINESE, "segment_ids": ["seg-3"], "origin": "human"},
        ],
        "readback": {
            "language": "ta", "method": "interpreter", "interpreter_name": "Pn. Kavitha", "at": "2026-12-22T05:40:00Z", "by": "Lim Wei",
            "corrections": [{"block_id": "b1", "before": "sejak 2018", "after": "sejak 2019"}],
        },
        "signatures": [
            {"signer_name": name, "signer_role": role, "method": "drawn", "consent_text": "Saya bersetuju menandatangani secara elektronik.",
             "signed_at": "2026-12-22T05:55:00Z", "image_png_base64": signature(n)}
            for n, (name, role) in enumerate((("Ahmad bin Ali", "witness"), ("Lim Wei", "officer"), ("Pn. Kavitha", "interpreter")))
        ],
        **more,
    }  # fmt: skip


def test_statement_pdf_with_signatures(api, run, show):
    data = export(api, run, "statement_pdf", statement=statement())
    (show / "statement.pdf").write_bytes(data)
    for page in range(len(pypdfium2.PdfDocument(data))):
        picture_of(data, show / f"statement-{page + 1}.png", page)
    text = text_of(data)
    for wanted in ("Pernyataan saksi", "Ahmad bin Ali", "800101-14-0000", MALAY, TAMIL, "Pn. Kavitha", "sejak 2018", "00:00:08"):
        assert wanted in text, wanted
    assert squeezed(CHINESE) in squeezed(text) and "ab" * 32 in squeezed(text)
    assert is_archival(data)
    document = pypdfium2.PdfDocument(data)
    images = [o for page in document for o in page.get_objects() if o.type == pypdfium2.raw.FPDF_PAGEOBJ_IMAGE]
    assert len(images) == 3
    assert b"/Interpolate true" not in data  # not allowed in PDF/A


def test_draft_statement_says_that_it_is_not_final(api, run):
    draft = statement(status="draft", locked_at=None, signatures=[], readback=None, language="en")
    text = text_of(export(api, run, "statement_pdf", statement=draft))
    assert "draft" in text.lower() and "signature" in text.lower()


def test_a_broken_signature_picture_is_named_with_its_hash(api, run):
    broken = statement(language="en")
    broken["signatures"][0]["image_png_base64"] = base64.b64encode(b"<svg onload=x>").decode()
    text = text_of(export(api, run, "statement_pdf", statement=broken))
    assert "Signature picture cannot be shown" in text and hashlib.sha256(b"<svg onload=x>").hexdigest() in squeezed(text)


@pytest.mark.parametrize("locale", ["en", "ms"])
def test_section_90a_sheet_makes_no_declaration(api, run, show, locale):
    evidence = {"model_calls": 12, "revisions": 4, "checkpoint_at": "2026-12-25T00:00:00Z",
                "model_names": ["gemini-transcribe-1"], "hosts": ["first.example.test", None], "engine_host": "set-today.example.test"}  # fmt: skip
    data = export(api, run, "section90a_pdf", locale=locale, evidence=evidence)
    (show / f"90a-{locale}.pdf").write_bytes(data)
    picture_of(data, show / f"90a-{locale}.png")
    text = text_of(data)
    assert ("not a certificate" if locale == "en" else "bukan perakuan") in text
    # Where the calls went, not what is set today (B-22).
    unknown = "not recorded" if locale == "en" else "tidak direkodkan"
    assert f"first.example.test, {unknown}" in " ".join(text.split()) and "set-today" not in text
    assert "gemini-transcribe-1" in text and base(api)["item"]["sha256"] in squeezed(text)


def test_disposal_certificate_does_not_repeat_the_title(api, run, show):
    disposal = {"reason": "Retention ended", "disposed_at": "2026-12-25T03:00:00Z", "disposed_by": "Admin", "segments": 40, "blobs": 3,
                "renditions": 2, "statements": 1, "key_destroyed": True, "audit_seq": 991, "audit_hash": "cd" * 32}  # fmt: skip
    data = export(api, run, "disposal_certificate", disposal=disposal, segments=[])
    picture_of(data, show / "disposal.png")
    text = text_of(data)
    assert "Retention ended" in text and "Temu bual" not in text and "temubual" not in text


def test_evidence_pack_members(api, run):
    evidence = {"model_calls": 1, "revisions": 0, "model_names": [], "hosts": ["x"]}
    result = run("export", base(api, format="evidence_pack", evidence=evidence, statements=[statement(), statement(version=4)]))
    assert [m["path"] for m in result["members"]] == [
        "transcript.pdf", "transcript.docx", "transcript.json", "section-90a-particulars.pdf", "statement-1.pdf", "statement-2.pdf",
    ]  # fmt: skip
    import hashlib

    assert all(hashlib.sha256(api.blobs[m["blob_id"]]).hexdigest() == m["sha256"] for m in result["members"])


def test_an_export_without_its_data_is_refused(api, run):
    assert run.fails("export", base(api, format="statement_pdf"))["code"] == "bad_request"
    assert run.fails("export", base(api, format="exe"))["code"] == "unknown_format"


def test_full_stop_after_a_tamil_word_is_not_drawn_on_top_of_it(tmp_path):
    # The reader in Chrome skips a move at the end of a piece of text. The stop then sat on the last letter.
    from echoes_worker.render.common import SANS, SERIF
    from echoes_worker.render.pdf import write_pdf

    for family in (SANS, SERIF):
        write_pdf(
            f"<html lang=ta><title>x</title><p style='font:30px {family.replace(chr(39), chr(34))}'>செய்கிறேன். x</p>",
            tmp_path / "x.pdf",
        )
        page = pypdfium2.PdfDocument(tmp_path / "x.pdf")[0].get_textpage()
        boxes = {page.get_text_range(n, 1): page.get_charbox(n) for n in range(page.count_chars())}
        assert boxes["."][0] >= boxes["ன"][2], family


def test_nothing_outside_the_document_is_ever_fetched(tmp_path):
    from weasyprint.urls import FatalURLFetchingError

    from echoes_worker.render.pdf import write_pdf

    for url in ("file:///etc/hostname", "http://127.0.0.1:9/x.png"):
        with pytest.raises(FatalURLFetchingError):
            write_pdf(f"<img src='{url}'>", tmp_path / "x.pdf")


def test_bilingual_pdf_of_a_pdf_and_of_a_picture(api, run, show, tmp_path):
    from echoes_worker.render.pdf import write_pdf

    lines = "".join(
        f"<p style='margin:9mm;font-family:Noto Sans,Noto Sans Tamil,Noto Sans CJK SC'>{x}</p>" for x in (MALAY, TAMIL, CHINESE)
    )
    scan = base64.b64encode(files.picture()).decode()
    write_pdf(
        f"<html lang=ms><title>x</title>{lines}<div style='break-before:page'><img style='width:150mm' src='data:image/png;base64,{scan}' alt=x></div>",
        tmp_path / "s.pdf",
    )
    source = (tmp_path / "s.pdf").read_bytes()
    api.on["translate"] = lambda data, count: {
        "segments": [{"id": s["id"], "text": "English: line " + s["id"]} for s in data["segments"]]
    }
    context = {"item": api.item(source, "surat.pdf"), "source_blob_id": api.blob(source), "target_language": "en"}
    result = run("translate_file", context)
    data = api.blobs[result["blob_id"]]
    assert api.uploads[result["blob_id"]]["mime"] == "application/pdf"
    (show / "bilingual.pdf").write_bytes(data)
    picture_of(data, show / "bilingual.png")
    text = text_of(data)
    assert MALAY in text and TAMIL in text and squeezed(CHINESE) in squeezed(text)
    assert "English: line s1" in text and "Read from picture" in text
    assert is_archival(data)


def usage_report(form: str) -> dict:
    return {
        "format": form,
        "report": {
            "kind": "usage_by_department", "title": "Usage by department", "period": {"from": "2026-11-01", "to": "2026-11-30"},
            "scope": "All departments", "run_by": "Lim Wei", "run_at": "2026-12-01T01:00:00Z", "organisation": "Suruhanjaya Contoh",
            "locale": "en", "timezone": "Asia/Kuala_Lumpur",
            "definitions": [{"term": "Audio hours", "meaning": "Length of recordings processed, counted once per item."}],
            "summary": [{"label": "Items", "value": 1234, "type": "int"}, {"label": "Cost", "value": 41.5, "type": "usd"},
                        {"label": "Edited", "value": 0.183, "type": "percent"}],
            "sections": [
                {
                    "title": "Departments",
                    "columns": [
                        {"key": "d", "label": "Department", "type": "text"}, {"key": "n", "label": "Items", "type": "int"},
                        {"key": "t", "label": "Audio", "type": "duration_ms"}, {"key": "p", "label": "Edited", "type": "percent"},
                        {"key": "l", "label": "Last used", "type": "datetime"},
                    ],
                    "rows": [
                        {"d": "=HYPERLINK(\"http://evil.test\")", "n": 5, "t": 90_061_000, "p": 0.5, "l": "2026-11-30T18:00:00Z"},
                        *({"d": f"Jabatan {n} சட்டம் 法务", "n": n * 37, "t": n * 3_600_000, "p": n / 60, "l": None} for n in range(1, 45)),
                    ],
                },
                {"title": "Failures", "columns": [{"key": "c", "label": "Code", "type": "text"}], "rows": []},
            ],
        },
    }  # fmt: skip


def test_report_pdf(api, run, show):
    data = api.blobs[run("report", usage_report("pdf"))["blob_id"]]
    (show / "report.pdf").write_bytes(data)
    picture_of(data, show / "report.png")
    text = text_of(data)
    assert "Usage by department" in text and "18.3%" in text and "1,628" in text and "Audio hours" in text
    assert len(pypdfium2.PdfDocument(data)) >= 2 and is_archival(data)


def test_long_report_is_quick_and_fits(api, run, show):
    long = usage_report("pdf")
    rows = long["report"]["sections"][0]["rows"]
    long["report"]["sections"][0]["rows"] = rows * 40
    began = time.monotonic()
    data = api.blobs[run("report", long)["blob_id"]]
    assert time.monotonic() - began < 60
    picture_of(data, show / "long-report.png", 1)


def test_report_workbook_has_typed_cells_and_no_formulas(api, run, show):
    data = api.blobs[run("report", usage_report("xlsx"))["blob_id"]]
    (show / "report.xlsx").write_bytes(data)
    book = load_workbook(io.BytesIO(data))
    cells = [c for sheet in book for row in sheet.iter_rows() for c in row if c.value is not None]
    evil = next(c for c in cells if "HYPERLINK" in str(c.value))
    assert evil.data_type == "s"
    assert not [c for c in cells if c.data_type == "f"]
    row = evil.row
    assert evil.parent.cell(row, 2).value == 5 and evil.parent.cell(row, 4).number_format == "0.0%"
    last = evil.parent.cell(row, 5).value
    assert (last.day, last.hour) == (1, 2)  # local time


# Round 6 on evidence ---------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("lines", [True, False])
def test_b33_a_notice_never_says_that_the_words_were_changed(api, run, lines):
    made = translation() | {"stale": True}
    made["segments"] = [{**s, "stale": lines} for s in made["segments"]]
    text = " ".join(export(api, run, "txt", rendition=made).decode().split())
    assert "NOT UP TO DATE" in text and "source text was changed" not in text and "wording" not in text
    assert ("who speaks" in text) == lines and ("never translated" in text) == (not lines)


@pytest.mark.parametrize("form,name", [("section90a_pdf", "section-90a-particulars.pdf"), ("txt", "translation.txt")])
def test_b36_only_a_paper_of_the_translation_bears_its_name(api, run, form, name):
    result = run("export", base(api, format=form, rendition=translation()))
    assert api.uploads[result["blob_id"]]["name"] == name
