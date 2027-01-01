"""Translation targets and their output conventions."""

import io
import re
from pathlib import Path

import pytest
from docx import Document
from test_render import export, translation

from echoes_worker.documents.docx import TAGS
from echoes_worker.figures import numbers_differ
from echoes_worker.render.labels import Labels

SAMPLES = {
    "fr": "Échéance à Noël", "de": "Größe der Straße", "es": "El niño llegó", "pt": "Ação amanhã",
    "it": "Città più grande", "nl": "Financiële gegevens", "ru": "Дата платежа", "uk": "Її ім’я Євгенія",
    "pl": "Zażółć gęślą jaźń", "cs": "Příliš žluťoučký", "ro": "Știință și țară", "hu": "Árvíztűrő tükörfúrógép",
    "el": "Ημερομηνία πληρωμής", "tr": "İşlem tutarı", "sv": "Åtta gröna äpplen", "da": "Rødgrød med fløde",
    "no": "Blåbær og snø", "fi": "Hyvää päivää", "zh-Hant": "臺灣銀行總額", "ar": "مبلغ الدفع", "ur": "ادائیگی کی رقم",
}


@pytest.mark.parametrize(("code", "date"), [
    ("fr", "15 décembre 2026"), ("de", "15. Dezember 2026"), ("es", "15 de diciembre de 2026"),
    ("pt", "15 de dezembro de 2026"), ("ru", "15 декабря 2026"), ("tr", "15 Aralık 2026"),
])
def test_local_numbers(code, date):
    for amount in ("1.234,56", "1 234,56", "1234,56"):
        source = "15 December 2026, 2:30 pm, RM 1,234.56"
        target = f"{date}, 14:30, RM {amount}"
        assert not numbers_differ(source, target, code)
        assert numbers_differ(source, target.replace("56", "57"), code)
        assert numbers_differ(source, target.replace("15", "16"), code)
        assert numbers_differ(source.replace("December", "November"), target, code)


@pytest.mark.parametrize("code", SAMPLES)
def test_translation_page(api, run, show, code):
    made = translation() | {"language": code}
    line = SAMPLES[code] + " 1234.56"
    made["segments"][0]["text"] = line
    data = export(api, run, "pdf", rendition=made)
    (show / f"target-{code}.pdf").write_bytes(data)
    assert data.startswith(b"%PDF")
    doc = Document(io.BytesIO(export(api, run, "docx", rendition=made)))
    assert TAGS[code] in doc._element.xml and line in doc._element.xml
    if code in ("ar", "ur"):
        assert "w:bidi" in doc._element.xml and "w:rtl" in doc._element.xml and 'w:val="right"' not in doc._element.xml


def test_all_targets_named():
    root = Path(__file__).resolve().parents[2]
    web = (root / "web/src/lib/format.ts").read_text()
    names = (root / "crates/api/src/reports/names.rs").read_text().split("const LANGUAGE:")[1].split("];")[0]
    broker = (root / "crates/api/src/broker/mod.rs").read_text().split("fn language_name")[1].split("other =>")[0]

    codes = set(re.findall(r"'([a-zA-Z-]+)'", web.split("const OTHER_TARGETS =")[1].split("]")[0]))
    assert codes == {"id", "vi", "th", "tl", "hi", "bn", "ne", "my", "ur", "ar", "ja", "ko"} | SAMPLES.keys()
    for code in codes | {"ms", "en", "zh", "ta", "yue", "fil"}:
        assert f'"{code}"' in broker
        assert f'("{code}",' in names
        assert re.search(rf"\b{code}'?: \['[^']+', '[^']+'\]", web)
        assert all(Labels(locale).language(code) != code for locale in ("ms", "en"))
        assert code in TAGS


@pytest.mark.parametrize("code", ["fr", "pt"])
def test_local_time(code):
    assert not numbers_differ("2:30 pm", "14 h 30", code)
    assert numbers_differ("2:30 pm", "14h31", code)


def test_right_to_left_word_order():
    """Word reads the settings of a paragraph and of a run only in the order of the standard."""
    from docx.enum.text import WD_ALIGN_PARAGRAPH

    from echoes_worker.documents.docx import _language, local, rtl_paragraph

    p = Document().add_paragraph("", style="Heading 1")
    p.alignment, p.paragraph_format.space_after, p.paragraph_format.keep_with_next = WD_ALIGN_PARAGRAPH.CENTER, 0, True
    run = p.add_run("نص.")
    run.bold, run.font.size = True, 254000
    for _ in range(2):
        rtl_paragraph(p._p)
        _language(run._r, "ar")
    assert [local(c) for c in p._p.pPr] == ["pStyle", "keepNext", "bidi", "spacing", "jc"]
    assert [local(c) for c in run._r.rPr] == ["b", "bCs", "sz", "szCs", "rtl", "lang"]


def test_right_to_left_office(api, run):
    import files
    from openpyxl import load_workbook
    from pptx import Presentation
    from test_documents import translate

    data, _ = translate(api, run, files.docx(), "a.docx", "ur")
    xml = Document(io.BytesIO(data)).paragraphs[0]._p.xml
    assert "ur-PK" in xml and "w:bidi" in xml and "w:rtl" in xml and 'w:val="right"' not in xml
    data, _ = translate(api, run, files.pptx(), "a.pptx", "ar")
    xml = Presentation(io.BytesIO(data)).slides[0].shapes.title._element.xml
    assert "ar-SA" in xml and 'rtl="1"' in xml and 'algn="r"' in xml
    data, _ = translate(api, run, files.xlsx(), "a.xlsx", "ur")
    sheet = load_workbook(io.BytesIO(data))["Payments"]
    assert sheet["A2"].alignment.readingOrder == 2 and sheet["A2"].alignment.horizontal == "right"
    assert sheet["B2"].value == 1200.5 and not sheet["B2"].alignment.readingOrder


@pytest.mark.parametrize("kind", ["txt", "srt", "vtt", "json"])
def test_unicode_translation_export(api, run, kind):
    made = translation() | {"language": "uk"}
    made["segments"][0]["text"] = SAMPLES["uk"]
    assert SAMPLES["uk"] in export(api, run, kind, rendition=made).decode()
