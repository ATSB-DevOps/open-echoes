"""Faults found by the second independent audit. Each test failed before its fix. Numbers are those of the findings."""

from __future__ import annotations

import base64
import io
import struct
import subprocess

import files
import numpy as np
import pytest
import xlsxwriter
from conftest import Voice
from docx import Document
from docx.oxml import parse_xml
from docx.shared import Mm
from openpyxl import Workbook, load_workbook
from pptx import Presentation
from pptx.chart.data import CategoryChartData
from pptx.enum.chart import XL_CHART_TYPE
from pptx.util import Inches
from test_audit import outside_pdf, read, refuse_ai, serious, texts, warned
from test_media_jobs import context
from test_unread import raw_pdf, scan, widget

from echoes_worker.documents import xlsx
from echoes_worker.speech import compare
from echoes_worker.speech.chunks import Chunk
from echoes_worker.speech.merge import Speakers, join_chunk
from echoes_worker.speech.words import Word


def blocks(*said: str):
    return lambda data, count: {"blocks": [{"text": t} for t in said], "language": "ms"}


def translated(api, run, data: bytes, name: str, **more) -> tuple[bytes, dict]:
    job = {"item": api.item(data, name), "source_blob_id": api.blob(data), "target_language": "ms", **more}
    result = run("translate_file", job)
    return api.blobs[result["blob_id"]], result


# 1, 9: Excel --------------------------------------------------------------------------------------------------------


def written(fill) -> bytes:
    out = io.BytesIO()
    book = xlsxwriter.Workbook(out)
    fill(book, book.add_worksheet("Data"))
    book.close()
    return out.getvalue()


def test_1_zeros_that_only_hold_the_place_of_a_result_are_reported(api, run):
    def fill(book, sheet):
        sheet.write("A1", "Jumlah")
        sheet.write_formula("B1", "=1500+2500")
        sheet.write_formula("B2", '="Ali"&" bin Abu"')
        sheet.write_formula("B3", "=2+2", None, 4)
        sheet.write_number("B4", 0)

    result = read(api, run, written(fill), "a.xlsx")
    assert warned(result) == {"formula_results_missing": {"cells": 2}} and serious(result)


def test_1_a_result_of_zero_from_excel_is_a_result(api, run):
    book = written(lambda b, s: (s.write_formula("A1", "=1-1", None, 0), s.write_formula("A2", "=1+1", None, 2)))
    main = files.part(book, "xl/workbook.xml").replace(b'calcId="124519"', b'calcId="191029"')
    assert read(api, run, files.replace(book, {"xl/workbook.xml": main}), "a.xlsx")["warnings"] == []


ACCOUNTING = '_("RM"* #,##0.00_);_("RM"* \\(#,##0.00\\);_("RM"* "-"??_);_(@_)'


@pytest.mark.parametrize(
    "value,form,shown",
    [
        (12345678901234.0, "0", "12345678901234"),
        (1234567890123.45, "#,##0.00", "1,234,567,890,123.45"),
        (12345678901234.25, "General", "12345678901234.25"),
        (4111111111111111.0, "General", "4111111111111111"),
        (0.1 + 0.2, "General", "0.3"),
        (0.123456, "0.00%", "12.3456%"),
        (12.5, "0000", "12.5"),
        (1234.5, '"RM" #,##0.00', "RM 1,234.50"),
        (1234.567, "[$RM-43E]#,##0.00", "RM1,234.567"),
        (1234.5, "[$USD] #,##0.00", "USD 1,234.50"),
        (-1234.5, '"RM"#,##0.00;[Red]("RM"#,##0.00)', "-RM1,234.50"),
        (1234.5, ACCOUNTING, "RM 1,234.50"),
        (1500000, '0.0,,"M"', "1.5M"),
        (1500, '0" kg"', "1500 kg"),
        (1, '"Ya";;"Tidak"', "Ya (1)"),
        ("Lim", '"Encik "@', "Encik Lim"),
        (1200.5, "#,##0.00", "1,200.50"),
    ],
)
def test_9_numbers_keep_their_digits_and_their_words(value, form, shown):
    assert xlsx._show(value, form) == shown


# 2, 6, 7, 8: PDF ----------------------------------------------------------------------------------------------------

LETTER = "Saya telah membayar RM 1,500 kepada Encik Lim pada 3 Mac 2025."
REST = "Baki hutang ialah RM 8,000 sahaja."


def picture(width: str, height: str = "auto", text: str = "GAMBAR TEMPAT KEJADIAN") -> str:
    data = base64.b64encode(files.picture(text)).decode()
    return f"<img src='data:image/png;base64,{data}' style='width:{width};height:{height}'>"


def test_2_typed_text_beside_a_large_picture_stays_as_it_is(api, run):
    api.on["ocr"] = blocks(LETTER.replace("1,500", "7,500"), "GAMBAR TEMPAT KEJADIAN", REST)
    result = read(api, run, outside_pdf(f"<p>{LETTER}</p>{picture('170mm', '110mm')}<p>{REST}</p>"), "a.pdf")
    typed = [s["text"] for s in result["segments"] if not s.get("model_call_id")]
    assert typed == [LETTER, REST]
    assert texts(result).count(REST) == 1 and texts(result)[0] == LETTER and texts(result)[-1] == REST
    # The reading that differs from the file is kept too, and marked.
    assert [s["text"] for s in result["segments"] if "disagreement" in s["flags"]] == [LETTER.replace("1,500", "7,500")]


def test_2_the_model_sees_the_picture_and_not_the_typed_text(api, run):
    from PIL import Image

    read(api, run, outside_pdf(f"<p>{LETTER}</p>{picture('170mm', '110mm')}<p>{REST}</p>"), "a.pdf")
    (sent,) = api.purpose_calls("ocr")
    with Image.open(io.BytesIO(base64.b64decode(sent["image_base64"]))) as image:
        assert image.height < 0.45 * 2339  # of the height of the page


def test_2_a_stamp_that_shares_words_with_the_scan_is_kept(api, run):
    stamp = "Diterima oleh Ali pada 15/03/2025"
    page = "Surat ini diterima oleh pejabat pada 12/03/2025 dan ditandatangani oleh Ali."
    api.on["ocr"] = blocks(page)
    result = read(api, run, outside_pdf(f"{picture('170mm', '220mm')}<p style='font-size:8pt'>{stamp}</p>"), "a.pdf")
    assert texts(result) == [page, stamp]


def test_2_a_scan_that_was_made_searchable_is_not_read_twice(api, run):
    lines = "".join(f"<p>Baris nombor {n} dalam surat yang diimbas ini.</p>" for n in range(24))
    page = f"<div style='position:relative'><div style='position:absolute'>{picture('170mm', '230mm', ' ')}</div>"
    result = read(api, run, outside_pdf(f"{page}<div style='position:relative'>{lines}</div></div>"), "a.pdf")
    assert api.purpose_calls("ocr") == [] and result["warnings"] == []


def test_6_a_page_with_a_few_typed_words_is_no_scan(api, run):
    api.on["ocr"] = refuse_ai
    result = read(api, run, outside_pdf("<h1>Lampiran A</h1>"), "a.pdf")
    assert texts(result) == ["Lampiran A"] and result["warnings"] == []


def annotation(kind: str, row: int, rest: str) -> str:
    return widget(row, rest).replace("/Subtype /Widget", f"/Subtype /{kind}")


def test_7_stamps_and_remarks_are_read_as_notes(api, run):
    data = raw_pdf(
        [
            annotation("Stamp", 0, "/Contents (DITERIMA - TIDAK LENGKAP) /F 4"),
            annotation("Square", 1, "/Contents (Perenggan ini dibatalkan) /F 4"),
            annotation("Highlight", 2, "/Contents (Semak semula)"),
            annotation("Popup", 3, "/Contents (Semak semula)"),
            annotation("Text", 4, "/Contents (Tidak dilihat sesiapa) /F 2"),
        ]
    )
    result = read(api, run, data, "a.pdf", "application/pdf")
    notes = [s for s in result["segments"] if "/note" in s["locator"]]
    assert [s["text"] for s in notes] == ["DITERIMA - TIDAK LENGKAP", "Perenggan ini dibatalkan", "Semak semula"]
    assert result["warnings"] == []


def test_7_a_stamp_without_words_is_read_from_its_picture(api, run):
    look = "0.2 0.2 0.8 rg 0 0 100 20 re f"
    form = f"<< /Type /XObject /Subtype /Form /BBox [0 0 200 20] /Length {len(look)} >>\nstream\n{look}\nendstream"
    data = raw_pdf([annotation("Stamp", 0, "/AP << /N 60 0 R >> /F 4")], more={60: form})
    api.on["ocr"] = blocks("LULUS")
    assert "LULUS" in texts(read(api, run, data, "a.pdf", "application/pdf"))
    api.on["ocr"] = refuse_ai
    assert warned(read(api, run, data, "a.pdf", "application/pdf")) == {"page_images_not_read": {"pages": [1]}}


def test_7_attached_files_are_reported(api, run):
    file_ = {60: "<< /Type /Filespec /F (a.txt) /EF << /F 61 0 R >> >>", 61: "<< /Length 5 >>\nstream\nHello\nendstream"}
    names = "/Names << /EmbeddedFiles << /Kids [62 0 R] >> >>"
    tree = {62: "<< /Names [(a.txt) 60 0 R (b.txt) 63 0 R] >>", 63: file_[60]}
    data = raw_pdf([annotation("FileAttachment", 0, "/FS 60 0 R")], catalog=names, more=file_ | tree)
    result = read(api, run, data, "a.pdf", "application/pdf")
    assert warned(result) == {"embedded_content_skipped": {"count": 2}} and serious(result)


def test_7_a_field_that_only_shows_on_paper_is_read(api, run):
    widgets = [widget(0, "/FT /Tx /T (Catatan) /V (saksi menarik balik) /F 36"), widget(1, "/FT /Tx /T (x) /V (tiada) /F 32")]
    result = read(api, run, raw_pdf(widgets), "a.pdf", "application/pdf")
    assert "Catatan: saksi menarik balik" in texts(result) and "tiada" not in str(texts(result))


def test_8_hyphens_of_real_compounds_stay(api, run):
    lines = [
        "Saksi enggan re-", "sign kontrak itu kerana anti-", "rasuah. Ibu-", "bapa mangsa hadir untuk jual-", "beli itu, tetapi maklu-",
        "mat itu tidak betul.",
    ]  # fmt: skip
    data = outside_pdf(f"<p>{'<br>'.join(lines)}</p><p style='break-before:page'>Semua maklumat disahkan benar.</p>")
    assert texts(read(api, run, data, "a.pdf"))[0] == (
        "Saksi enggan re-sign kontrak itu kerana anti-rasuah. Ibu-bapa mangsa hadir untuk jual-beli itu, tetapi maklumat itu "
        "tidak betul."
    )


# 3, 10, 14: speech --------------------------------------------------------------------------------------------------

CUT = 480_000
FIRST, SECOND = Chunk(0, 0, CUT, 0), Chunk(1, CUT - 15_000, 960_000, CUT)


def say(text: str, start: int, step: int = 500) -> list[Word]:
    return [Word(w, start + n * step, start + n * step + 400, "A") for n, w in enumerate(text.split())]


def joined(old: list[Word], new: list[Word]) -> tuple[list[Word], list[int]]:
    speakers, doubts = Speakers(), []
    done = join_chunk([], old, FIRST, speakers, doubts)
    return join_chunk(done, new, SECOND, speakers, doubts), doubts


def test_3_one_common_word_does_not_cost_the_words_behind_it():
    old = say("awal sekali", 450_000) + say("yang saksi nampak dia ambil wang itu", 467_000)
    out, doubts = joined(old, say("yang", 467_100) + say("kemudian dia pergi", 481_000))
    assert " ".join(w.text for w in out) == "awal sekali yang saksi nampak dia ambil wang itu kemudian dia pergi"
    assert doubts == [467_500]


def test_3_words_before_the_common_word_that_only_the_new_part_heard_stay_in_their_place():
    old = say("awal sekali", 464_000) + say("wang itu hilang semuanya", 474_000)
    new = say("saya memang nampak dia ambil", 468_000) + say("wang itu hilang semuanya", 474_000) + say("habis", 481_000)
    out, doubts = joined(old, new)
    assert " ".join(w.text for w in out) == "awal sekali saya memang nampak dia ambil wang itu hilang semuanya habis"
    assert doubts == [468_000]


def test_3_without_a_common_word_both_sides_stay():
    out, doubts = joined(say("awal sekali", 440_000), say("satu dua tiga empat", 466_000) + say("lima", 481_000))
    assert " ".join(w.text for w in out) == "awal sekali satu dua tiga empat lima" and doubts == [CUT]
    out, doubts = joined(say("a b c", 470_000), say("x y z", 470_000))
    assert sorted(w.text for w in out) == list("abcxyz") and doubts == [CUT]


def test_3_one_word_heard_differently_is_marked_and_a_word_only_one_side_heard_stays():
    old = say("saya bayar RM1,500 kepada dia semalam", 472_000)
    new = say("saya bayar RM7,500 kepada dia semalam", 472_000)
    out, doubts = joined(old, new)
    assert len(out) == 6 and [w.text for w in out if w.differs] in (["RM7,500"], ["RM1,500"]) and doubts == []
    out, doubts = joined(
        say("saya tidak bayar dia semalam", 472_000),
        [w for w in say("saya tidak bayar dia semalam", 472_000) if w.text != "tidak"],
    )
    assert [w.text for w in out] == ["saya", "tidak", "bayar", "dia", "semalam"] and doubts == []


def test_3_two_parts_that_agree_raise_no_doubt():
    text = "saya tidak tahu apa yang dia buat pada malam itu tuan"
    out, doubts = joined(say(text, 468_000), say(text, 468_100) + say("terima kasih", 481_000))
    assert " ".join(w.text for w in out) == f"{text} terima kasih" and doubts == [] and not any(w.differs for w in out)


def test_10_a_sentence_against_one_word_is_reported():
    first = say("baik", 1000) + say("ya", 5000) + say("terima kasih", 9000)
    second = say("baik", 1000) + say("saya tidak pernah tandatangan dokumen itu", 5000) + say("terima kasih", 9000)
    more: list[list[int]] = []
    compare.mark(first, second, more)
    assert more == [[5500, 7900]] and [w.text for w in first if w.differs] == ["ya"]


def test_10_a_number_against_its_words_is_not():
    second = [Word(w, 5000 + n * 200, 5180 + n * 200) for n, w in enumerate(["lima", "ribu", "lima", "ratus", "ringgit"])]
    more: list[list[int]] = []
    compare.mark([Word("RM5,500", 5000, 6000)], second, more)
    assert more == []


def test_14_a_very_quiet_part_that_is_skipped_is_mentioned(api, run):
    voice = Voice(1).pause(0.5)
    for _ in range(10):
        voice.sentence(0).pause(0.6)
    voice.pause(20 * 60 - voice.seconds)
    result = run("ingest_media", context(api, voice.wav()))
    (span,) = warned(result)["quiet_part_skipped"]["ranges"]
    assert span[1] == 20 * 60_000 and 5 * 60_000 < span[0] < 12 * 60_000 and not serious(result)


def test_14_digital_silence_is_nothing_to_mention(api, run):
    from conftest import wav

    assert run("ingest_media", context(api, wav(np.zeros(16_000 * 20, dtype=np.int16))))["warnings"] == []


# 4, 5: containers ---------------------------------------------------------------------------------------------------


@pytest.fixture(scope="module")
def media(tmp_path_factory):
    folder = tmp_path_factory.mktemp("media2")
    voice = Voice(1).pause(0.5)
    while voice.seconds < 40:
        voice.sentence(0).pause(0.6)
    (folder / "a.wav").write_bytes(voice.wav())
    still = ["-f", "lavfi", "-i", "color=c=gray:s=64x48:r=10"]
    kinds = {
        "a.w64": [], "a.caf": [], "a.avi": [*still, "-shortest", "-c:v", "mpeg4", "-c:a", "mp3"],
        "frag.mp4": ["-c:a", "aac", "-movflags", "frag_keyframe+empty_moov", "-frag_duration", "1000000"],
        "xing.mp3": ["-b:a", "64k"], "bare.mp3": ["-b:a", "64k", "-write_xing", "0", "-id3v2_version", "0"],
        "a.webm": ["-c:a", "libopus"], "a.ogg": ["-c:a", "libopus"], "a.flac": [], "a.m4a": ["-c:a", "aac"], "a.aiff": [],
    }  # fmt: skip
    for name, args in kinds.items():
        subprocess.run(["ffmpeg", "-v", "error", "-i", folder / "a.wav", *args, folder / name], check=True)
    return {p.name: p.read_bytes() for p in folder.iterdir()}


@pytest.mark.parametrize("name", ["a.w64", "a.caf", "a.avi", "frag.mp4"])
def test_4_a_cut_recording_is_reported(api, run, media, name):
    data = media[name]
    result = run("ingest_media", context(api, data[: int(len(data) * 0.6)], name))
    assert "media_incomplete" in serious(result)


def test_4_a_recording_in_fragments_without_its_end_is_not_called_whole(api, run, media):
    data, at, starts = media["frag.mp4"], 0, []
    while at + 8 <= len(data):
        size, kind = struct.unpack(">I4s", data[at : at + 8])
        starts += [at] if kind == b"moof" else []
        at += size
    result = run("ingest_media", context(api, data[: starts[len(starts) // 2]], "a.mp4"))
    assert warned(result) == {"length_not_stated": {}}


def test_4_sound_behind_the_length_in_the_header_is_reported(api, run, media):
    data = bytearray(media["a.wav"])
    size = len(data) - 44
    data[40:44] = struct.pack("<I", size // 2)
    warning = warned(run("ingest_media", context(api, bytes(data))))["media_incomplete"]
    assert warning["expected_ms"] == size // 32 and warning["decoded_ms"] == size // 64


APE = b"APETAGEX" + struct.pack("<4I", 2000, 32, 1, 0) + bytes(8)


@pytest.mark.parametrize(
    "behind",
    [bytes(2048), b"LYRICSBEGIN" + b"baris lirik " * 90 + b"001091LYRICS200", APE + b"TAG" + b"Lagu".ljust(125, b"\0"), None],
    ids=["filling", "lyrics", "title", "joined"],
)
@pytest.mark.parametrize("name", ["xing.mp3", "bare.mp3"])
def test_5_an_mp3_with_something_behind_its_sound_is_healthy(api, run, media, name, behind):
    data = media[name] + (media["xing.mp3"] if behind is None else behind)
    assert serious(run("ingest_media", context(api, data, "a.mp3"))) == set()


def test_5_a_wiped_end_is_still_damage(api, run, media):
    for name in ("xing.mp3", "bare.mp3"):
        data = media[name]
        result = run("ingest_media", context(api, data[: len(data) // 2] + bytes(len(data) // 2), "a.mp3"))
        assert serious(result), name


# 11, 12: subtitles and web pages ------------------------------------------------------------------------------------

VTT = """WEBVTT

00:00:01.000 --> 00:00:03.000
Harga itu &lt; RM5 &amp; untung &gt; RM2

00:00:04.000 --> 00:00:06.000
Jika a <b dan c> d maka benar

00:00:07.000 --> 00:00:09.000
<v Ali><i.loud>Betul</i> <c.yellow>sekali</c><00:00:08.000> tuan
"""


def test_11_vtt_signs_are_decoded_and_encoded_and_words_in_brackets_stay(api, run):
    result = read(api, run, VTT.encode(), "a.vtt", "text/vtt")
    assert texts(result) == ["Harga itu < RM5 & untung > RM2", "Jika a <b dan c> d maka benar", "Ali: Betul sekali tuan"]
    known = [{"id": f"i{n}", **s} for n, s in enumerate(result["segments"])]
    done = [{"segment_id": s["id"], "text": s["text"]} for s in known]
    made, _ = translated(api, run, VTT.encode(), "a.vtt", segments=known, translations=done)
    assert b"Harga itu &lt; RM5 &amp; untung &gt; RM2" in made and b"a &lt;b dan c&gt; d" in made
    assert texts(read(api, run, made, "a.vtt", "text/vtt")) == texts(result)


STORY = "<p>Syarikat itu mengumumkan keputusan kewangan suku ketiga pada hari Isnin dengan keuntungan yang lebih tinggi.</p>"


def test_12_text_outside_the_main_text_is_mentioned(api, run):
    def web(body: str) -> dict:
        page = f"<html><head><title>Berita</title></head><body>{body}</body></html>".encode()
        job = {"item": api.item(page, "", "text/html", kind="web"), "source_blob_id": api.blob(page)}
        return run("ingest_web", {**job, "url": "https://contoh.my/berita/1", "content_type": "text/html"})

    article = f"<article><h1>Keputusan</h1>{STORY * 4}</article>"
    result = web(f"<nav><a href='/'>Laman utama</a></nav>{article}<aside><p>Artikel ini telah dipinda.</p></aside>")
    assert warned(result) == {"main_text_only": {}} and not serious(result)
    assert web(article)["warnings"] == []


# 13: charts, diagrams and boxes -------------------------------------------------------------------------------------


def deck_with_chart() -> bytes:
    deck, out = Presentation(), io.BytesIO()
    slide = deck.slides.add_slide(deck.slide_layouts[5])
    slide.shapes.title.text = "Jualan tahunan"
    data = CategoryChartData()
    data.categories = ["Januari", "Februari"]
    data.add_series("Wilayah Utara", (1200.5, 900))
    chart = slide.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, Inches(1), Inches(2), Inches(5), Inches(3), data).chart
    chart.has_title = True
    chart.chart_title.text_frame.text = "Wang masuk"
    deck.save(out)
    return out.getvalue()


def test_13_charts_are_read(api, run):
    result = read(api, run, deck_with_chart(), "a.pptx")
    assert texts(result) == ["Jualan tahunan", "Wang masuk", "Wilayah Utara: Januari 1200.5; Februari 900"]
    assert result["segments"][1]["locator"] == "slide1/chart1/p1" and result["warnings"] == []
    _, out = translated(api, run, deck_with_chart(), "a.pptx")
    assert warned(out) == {"chart_text_skipped": {}} and not serious(out)


def test_13_a_chart_that_cannot_be_read_is_reported(api, run):
    data = deck_with_chart()
    name = next(n for n in names(data) if "/charts/chart" in n and n.endswith(".xml"))
    result = read(api, run, files.replace(data, {name: b"<broken"}), "a.pptx")
    assert warned(result) == {"embedded_content_skipped": {"count": 1}} and serious(result)


def names(data: bytes) -> list[str]:
    import zipfile

    with zipfile.ZipFile(io.BytesIO(data)) as source:
        return source.namelist()


REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
DRAW = "http://schemas.openxmlformats.org/drawingml/2006"


def with_diagram(data: bytes, part: str, before: str, wrap: str) -> bytes:
    folder, name = part.rsplit("/", 1)
    rels = f"{folder}/_rels/{name}.rels"
    top = folder.split("/")[0]
    points = "".join(
        f'<dgm:pt modelId="{n}"><dgm:t><a:bodyPr/><a:p><a:r><a:t>{t}</a:t></a:r></a:p></dgm:t></dgm:pt>'
        for n, t in enumerate(("Pengarah", "Kerani"), 1)
    )
    diagram = f'<dgm:dataModel xmlns:dgm="{DRAW}/diagram" xmlns:a="{DRAW}/main"><dgm:ptLst>{points}</dgm:ptLst></dgm:dataModel>'
    frame = wrap.format(f'<dgm:relIds xmlns:dgm="{DRAW}/diagram" xmlns:r="{REL}" r:dm="rId90"/>')
    link = f'<Relationship Id="rId90" Type="{REL}/diagramData" Target="/{top}/diagrams/data1.xml"/></Relationships>'
    types = files.part(data, "[Content_Types].xml").decode()
    kind = f'<Override PartName="/{top}/diagrams/data1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.diagramData+xml"/></Types>'
    return files.replace(
        data,
        {
            part: files.part(data, part).decode().replace(before, frame + before, 1).encode(),
            rels: files.part(data, rels).decode().replace("</Relationships>", link).encode(),
            f"{top}/diagrams/data1.xml": diagram.encode(),
            "[Content_Types].xml": types.replace("</Types>", kind).encode(),
        },
    )


def test_13_diagrams_are_read(api, run):
    data = with_diagram(files.docx(), "word/document.xml", "<w:sectPr", "<w:p><w:r><w:drawing>{}</w:drawing></w:r></w:p>")
    result = read(api, run, data, "a.docx")
    found = {s["text"]: s["locator"] for s in result["segments"] if "/diagram1/" in s["locator"]}
    assert list(found) == ["Pengarah", "Kerani"] and result["warnings"] == []
    wrap = '<p:graphicFrame><a:graphic><a:graphicData uri="x">{}</a:graphicData></a:graphic></p:graphicFrame>'
    data = with_diagram(files.pptx(), "ppt/slides/slide1.xml", "</p:spTree>", wrap)
    assert {"Pengarah", "Kerani"} <= set(texts(read(api, run, data, "a.pptx")))


def test_13_boxes_and_charts_on_a_sheet_are_read(api, run):
    def fill(book, sheet):
        sheet.write_column("A1", ["Januari", "Februari"])
        sheet.write_column("B1", [5, 7])
        sheet.insert_textbox("D2", "Nota: angka belum disahkan")
        chart = book.add_chart({"type": "column"})
        chart.add_series({"name": "Jualan", "categories": "=Data!$A$1:$A$2", "values": "=Data!$B$1:$B$2"})
        chart.set_title({"name": "Jualan bulanan"})
        sheet.insert_chart("D9", chart)
        book.add_worksheet("Akhir").write("A1", "Tamat")

    result = read(api, run, written(fill), "a.xlsx")
    assert {"Nota: angka belum disahkan", "Jualan bulanan", "Jualan: Januari 5; Februari 7"} <= set(texts(result))
    assert texts(result)[-1] == "Tamat" and result["warnings"] == []
    assert next(s["locator"] for s in result["segments"] if s["text"].startswith("Nota")) == "Data!box1/p1"
    _, out = translated(api, run, written(fill), "a.xlsx")
    assert {"chart_text_skipped", "drawing_text_skipped"} <= set(warned(out)) and not serious(out)


# 15: logos ----------------------------------------------------------------------------------------------------------


def letter(*body: io.BytesIO) -> bytes:
    doc, out = Document(), io.BytesIO()
    doc.sections[0].header.paragraphs[0].add_run().add_picture(scan("LOGO"), width=Mm(60))
    doc.add_paragraph("Surat biasa yang ditaip sepenuhnya.")
    for one in body:
        doc.add_picture(one)
    doc.save(out)
    return out.getvalue()


def test_15_a_logo_in_the_header_is_only_mentioned(api, run):
    api.on["ocr"] = refuse_ai
    result = read(api, run, letter(), "a.docx")
    assert warned(result) == {"repeated_pictures_not_read": {"count": 1}} and not serious(result)
    _, out = translated(api, run, letter(), "a.docx")
    assert warned(out) == {"repeated_pictures_not_read": {"count": 1}} and not serious(out)
    result = read(api, run, letter(scan("RESIT")), "a.docx")
    assert warned(result)["pictures_not_read"] == {"count": 1} and serious(result) == {"pictures_not_read"}


def test_15_a_picture_on_every_slide_or_page_is_only_mentioned(api, run):
    api.on["ocr"] = refuse_ai
    deck, out = Presentation(), io.BytesIO()
    for number in range(3):
        slide = deck.slides.add_slide(deck.slide_layouts[5])
        slide.shapes.title.text = f"Slaid {number}"
        slide.shapes.add_picture(scan("LOGO"), Inches(1), Inches(5))
    deck.save(out)
    assert warned(read(api, run, out.getvalue(), "a.pptx")) == {"repeated_pictures_not_read": {"count": 1}}
    page = f"<div>{picture('90mm', text='LOGO')}<p>Perenggan ini ditaip dan boleh dibaca seperti biasa.</p></div>"
    data = outside_pdf("<style>body { margin: 0 }</style>" + page + page.replace("<div>", "<div style='break-before:page'>"))
    assert warned(read(api, run, data, "a.pdf")) == {"repeated_pictures_not_read": {"count": 1}}


# 16: page numbers ---------------------------------------------------------------------------------------------------


def footer(wrap: bool = False) -> bytes:
    doc, out = Document(), io.BytesIO()
    doc.add_paragraph("Isi")
    line = doc.sections[0].footer.paragraphs[0]
    line.add_run("Page ")
    files.field(line, "PAGE", "1")
    line.add_run(" of ")
    files.field(line, "NUMPAGES", "11")
    line.add_run(" of the report")
    if wrap:
        holder = parse_xml(f'<w:ins xmlns:w="{files.W}" w:id="1" w:author="x"/>')
        for run in list(line._p.findall(f"{{{files.W}}}r")):
            holder.append(run)
        line._p.append(holder)
    doc.save(out)
    return out.getvalue()


def around(data: bytes) -> str:
    """The footer with its fields as {CODE}."""
    root = Document(io.BytesIO(data)).sections[0].footer._element
    out, depth = "", 0
    for node in root.iter(f"{{{files.W}}}fldChar", f"{{{files.W}}}instrText", f"{{{files.W}}}t"):
        name = node.tag.rsplit("}", 1)[1]
        if name == "fldChar":
            depth += {"begin": 1, "end": -1}.get(node.get(f"{{{files.W}}}fldCharType"), 0)
        elif name == "instrText":
            out += "{" + node.text.strip() + "}"
        elif not depth:
            out += node.text or ""
    return out


@pytest.mark.parametrize("wrap", [False, True])
def test_16_a_ready_translation_goes_around_the_page_number(api, run, wrap):
    data = footer(wrap)
    known = [{"id": f"i{n}", **s} for n, s in enumerate(read(api, run, data, "a.docx")["segments"])]
    said = {"Page 1 of 11 of the report": "Muka 1 daripada 11 dalam laporan"}
    done = [{"segment_id": s["id"], "text": said.get(s["text"], "Isi")} for s in known]
    made, _ = translated(api, run, data, "a.docx", segments=known, translations=done)
    assert around(made) == "Muka {PAGE} daripada {NUMPAGES} dalam laporan"


def test_16_text_stays_on_its_side_when_the_model_loses_the_place(api, run):
    def lose(data, count):
        said = {"Page": "Muka", "of": "daripada", "of the report": "dalam laporan"}
        return {"segments": [{"id": s["id"], "text": said.get(s["text"], "Semua sekali")} for s in data["segments"]]}

    api.on["translate"] = lose
    made, result = translated(api, run, footer(), "a.docx")
    assert around(made) == "Muka {PAGE} daripada {NUMPAGES} dalam laporan" and "formatting_simplified" in warned(result)


def test_16_a_paragraph_that_is_only_a_link_keeps_the_link(api, run):
    doc, out = Document(), io.BytesIO()
    files.link(doc.add_paragraph(), "policy page")
    doc.save(out)
    made, _ = translated(api, run, out.getvalue(), "a.docx")
    (link,) = Document(io.BytesIO(made)).paragraphs[0]._p.iter(f"{{{files.W}}}hyperlink")
    assert "".join(t.text for t in link.iter(f"{{{files.W}}}t")) == "»POLICY PAGE"


# No false alarms ----------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("ai", [True, False])
def test_healthy_documents_raise_nothing_serious(api, run, ai):
    if not ai:
        api.on["ocr"] = refuse_ai
    srt = b"1\n00:00:01,000 --> 00:00:03,000\nSaya < dia\n"
    healthy = {
        "a.docx": files.docx(), "a.pptx": files.pptx(), "b.pptx": deck_with_chart(), "logo.docx": letter(), "footer.docx": footer(),
        "a.pdf": files.pdf(["Saya bekerja di Kuala Lumpur sejak tahun 2019."], ["Lampiran A"]), "form.pdf": raw_pdf([widget(0, "/FT /Tx /T (Nama) /V (Ali)")]),
        "a.vtt": VTT.encode(), "a.srt": srt, "a.txt": "Teks biasa — nota".encode(), "a.md": b"# Tajuk\n\nTeks", "a.html": b"<p>Teks biasa</p>",
        "made.xlsx": written(lambda b, s: s.write("A1", "Teks")),
    }  # fmt: skip
    for name, data in healthy.items():
        assert serious(read(api, run, data, name)) == set(), name
        if not name.endswith(".pdf"):
            made, result = translated(api, run, data, name)
            assert serious(result) == set(), name
            assert serious(read(api, run, made, name)) == set(), f"{name}, translated"
    book = load_workbook(io.BytesIO(files.xlsx()))
    assert isinstance(book, Workbook) and serious(read(api, run, files.xlsx(), "a.xlsx")) == {"formula_results_missing"}


def test_healthy_recordings_raise_nothing_serious(api, run, media):
    for name, data in media.items():
        assert serious(run("ingest_media", context(api, data, name, second_opinion=True))) == set(), name
