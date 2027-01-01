"""Faults found by the third independent audit, and by a look at what no audit had covered. Each test failed before its fix."""

from __future__ import annotations

import io
import json
import os
import re
import signal
import subprocess
import sys
import time
import zipfile
import zlib
from collections import Counter

import files
import pytest
from conftest import Voice
from docx import Document
from docx.shared import Mm
from fake_api import SECRET, Reply, hear
from lxml import etree
from openpyxl import load_workbook
from pptx import Presentation
from pptx.util import Inches
from test_audit import outside_pdf, read, refuse_ai, serious, texts, warned
from test_audit2 import blocks, joined, say, translated
from test_media_jobs import context
from test_render import base, export, statement, text_of, translation, usage_report

from echoes_worker.documents import ops as documents
from echoes_worker.speech import audio

NOTE = "Dua perkataan tidak dapat didengar walaupun selepas tiga kali semakan."


def shown(data: bytes, form: str) -> str:
    """What a reader sees of an export."""
    if form == "docx":
        parts = zipfile.ZipFile(io.BytesIO(data))
        lines = etree.fromstring(parts.read("word/document.xml")).iter(f"{{{files.W}}}p")
        return " ".join(" ".join("".join(t.text or "" for t in p.iter(f"{{{files.W}}}t")).split()) for p in lines)
    return text_of(data) if form.endswith("pdf") else data.decode()


# F1: certified with open marks --------------------------------------------------------------------------------------

FORMS = ["pdf", "docx", "txt", "json", "section90a_pdf"]


@pytest.mark.parametrize("form", FORMS)
@pytest.mark.parametrize("locale,count,why", [("en", "7 words were still in dispute", "Reason given: "),
                                              ("ms", "7 perkataan masih dipertikaikan", "Sebab yang diberikan: ")])  # fmt: skip
def test_f1_open_marks_stand_beside_the_certificate(api, run, form, locale, count, why):
    text = shown(export(api, run, form, locale=locale, certification={"open_marks": 7, "note": NOTE}), form)
    place = text.index("Certified by" if locale == "en" else "Disahkan oleh")
    assert count in text[place : place + 400] and f"{why}“{NOTE}”" in text[place : place + 400]


@pytest.mark.parametrize("form", ["pdf", "txt"])
def test_f1_a_certificate_without_open_marks_says_nothing_more(api, run, form):
    text = shown(export(api, run, form, certification={"open_marks": 0, "note": None}), form)
    assert "Certified by" in text and "in dispute" not in text and "Reason given" not in text


def test_f1_an_old_certificate_does_not_hide_the_marks_in_the_text(api, run):
    text = shown(export(api, run, "txt", certification={"open_marks": None, "note": None}), "txt")
    assert "1 word was still in dispute" in text


def test_f1_json_carries_the_certificate(api, run):
    made = json.loads(export(api, run, "json", certification={"open_marks": 7, "note": NOTE}))["certification"]
    assert (made["open_marks"], made["note"], made["certified_by"]) == (7, NOTE, "Nurul Aina")


# F2: scans with a hidden text layer ---------------------------------------------------------------------------------


def copied(layer: list[str], mode: int = 3) -> bytes:
    """A page as copiers make it: one picture, and what the copier read as text over it. Mode 3 is invisible."""
    pixels = zlib.compress(bytes(255 if x % 40 else 0 for _ in range(400) for x in range(300)))
    lines = " ".join(f"1 0 0 1 60 {760 - 40 * n} Tm ({line}) Tj" for n, line in enumerate(layer))
    content = f"q 595 0 0 842 0 0 cm /Im1 Do Q BT {mode} Tr /F1 12 Tf {lines} ET".encode()
    image = (
        b"/Type /XObject /Subtype /Image /Width 300 /Height 400 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode"
    )
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> "
        b"/XObject << /Im1 6 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n%s\nendstream" % (len(content), content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        b"<< %s /Length %d >>\nstream\n%s\nendstream" % (image, len(pixels), pixels),
    ]  # fmt: skip
    out, places = b"%PDF-1.7\n", []
    for number, body in enumerate(objects, 1):
        places.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (number, body)
    start = len(out)
    out += b"xref\n0 7\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % at for at in places)
    return out + b"trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % start


STAMP = "DITERIMA 12 MAC 2025"
HANDWRITTEN = "Tidak diluluskan. Tuntutan melebihi had."
OPENING = "Dengan segala hormatnya saya merujuk kepada perkara di atas."
CLAIM = "Saya memohon bayaran balik sebanyak RM 8,000 bagi tuntutan perjalanan."
COPY = "Salinan kepada ketua jabatan kewangan negeri."


def test_f2_a_searchable_scan_is_read_and_compared(api, run):
    api.on["ocr"] = blocks(STAMP, OPENING, CLAIM, HANDWRITTEN)
    result = read(api, run, copied([OPENING, CLAIM.replace("8,000", "3,000"), COPY]), "a.pdf")
    said = {s["text"]: s for s in result["segments"]}
    assert len(api.purpose_calls("ocr")) == 1 and [t for t in texts(result) if t in (STAMP, OPENING, CLAIM, HANDWRITTEN)] == [
        STAMP, OPENING, CLAIM, HANDWRITTEN,
    ]  # fmt: skip
    assert "disagreement" not in said[OPENING]["flags"]
    assert "disagreement" in said[CLAIM]["flags"] and [w["t"] for w in said[CLAIM]["words"] if w.get("d")] == ["8,000"]
    assert [w["alt"] for w in said[CLAIM]["words"] if "alt" in w] == ["3,000"]  # what the copier read is kept
    for alone in (STAMP, HANDWRITTEN, COPY):
        assert "disagreement" in said[alone]["flags"], alone
    assert "text_layer_from_scan" not in warned(result)


def test_f2_without_ai_the_layer_is_used_with_a_warning(api, run):
    api.on["ocr"] = refuse_ai
    result = read(api, run, copied([OPENING, CLAIM]), "a.pdf")
    assert " ".join(texts(result)) == f"{OPENING} {CLAIM}"
    assert warned(result)["text_layer_from_scan"] == {"pages": [1]} and "text_layer_from_scan" in serious(result)


def test_f2_text_that_can_be_seen_over_a_background_is_typed(api, run):
    api.on["ocr"] = blocks("Something else")
    result = read(api, run, copied([OPENING, CLAIM], mode=0), "a.pdf")
    typed = [s for s in result["segments"] if not s.get("model_call_id")]
    assert " ".join(s["text"] for s in typed) == f"{OPENING} {CLAIM}" and not any(s["flags"] for s in typed)
    assert "text_layer_from_scan" not in warned(result)


# F3: speech without words -------------------------------------------------------------------------------------------


def some_talk(seconds: float, glide: bool = False) -> Voice:
    voice = Voice(1, glide).pause(0.5)
    while voice.seconds < seconds:
        voice.sentence(0).pause(0.6)
    return voice


def test_f3_a_hole_in_the_middle_is_sent_again_once_and_filled(api, run):
    data = some_talk(120)

    def first_time_deaf(meta, words, count):
        return hear([w for w in words if count > 1 or not 40 < w.start < 80], False, meta["diarize"], f"call-{count}")

    api.on_transcribe = first_time_deaf
    result = run("ingest_media", context(api, data.wav()))
    said = [w["t"] for s in result["segments"] for w in s["words"]]
    assert said == [t for t, _, _ in data.words] and len(api.heard) == 2 and result["warnings"] == []


def test_f3_what_stays_empty_is_reported(api, run):
    api.on_transcribe = lambda meta, words, count: hear(
        [w for w in words if meta["start_ms"] == 0 and not 40 < w.start < 80], False, meta["diarize"], f"call-{count}"
    )
    result = run("ingest_media", context(api, some_talk(120, glide=True).wav()))
    ((start, end),) = warned(result)["speech_without_words"]["ranges"]
    assert 36_000 < start < 43_000 and 77_000 < end < 83_000 and "speech_without_words" in serious(result)
    assert len(api.heard) == 3


def test_f3_an_empty_answer_for_a_recording_of_one_part_is_reported(api, run):
    api.on_transcribe = lambda meta, words, count: hear([], False, meta["diarize"], f"call-{count}")
    result = run("ingest_media", context(api, some_talk(10, glide=True).wav()))
    assert result["segments"] == [] and "speech_without_words" in serious(result) and len(api.heard) == 2


# F4: playback files -------------------------------------------------------------------------------------------------


def test_f4_a_stub_of_a_playback_file_is_made_again_with_fewer_threads(api, run, monkeypatch):
    real, tries = audio.run_tool, []

    def runs_out_of_memory(argv, **more):
        code, out = real(argv, **more)
        if argv[0] == "ffmpeg" and argv[-1].endswith("playback.m4a"):
            tries.append(argv[argv.index("-threads") + 1] if "-threads" in argv else None)
            if len(tries) == 1:
                with open(argv[-1], "r+b") as fh:
                    fh.truncate(48)
        return code, out

    monkeypatch.setattr(audio, "run_tool", runs_out_of_memory)
    result = run("ingest_media", context(api, some_talk(10).wav()))
    assert tries == ["2", "1"] and len(api.blobs[result["playback_blob_id"]]) > 10_000 and result["warnings"] == []


def test_f4_without_a_playback_file_the_transcript_goes_ahead(api, run, monkeypatch):
    real = audio.run_tool
    monkeypatch.setattr(audio, "run_tool", lambda argv, **m: (1, b"") if argv[-1].endswith("playback.m4a") else real(argv, **m))
    result = run("ingest_media", context(api, some_talk(10).wav()))
    assert result["segments"] and result["playback_blob_id"] is None and warned(result) == {"playback_missing": {}}
    assert not serious(result)


# F5, F6, F11: what exports say --------------------------------------------------------------------------------------

WARNINGS = [
    {"code": "media_incomplete", "serious": True, "params": {"decoded_ms": 1_380_000, "expected_ms": 3_600_000},
     "acknowledged_by": {"name": "Nurul"}, "acknowledged_at": "2026-12-21T03:00:00Z", "note": "Fail kedua diminta."},
    {"code": "speech_without_words", "serious": True, "params": {"ranges": [[60_000, 90_000]]}},
    {"code": "playback_missing", "serious": False, "params": {}},
]  # fmt: skip


def test_f5_the_section_90a_sheet_lists_the_warnings(api, run):
    text = text_of(export(api, run, "section90a_pdf", warnings=WARNINGS))
    assert (
        "23 min 00 s of 1 h 00 min could be read. Acknowledged by Nurul on 21 Dec 2026, 11:00:00 (UTC+08:00). “Fail kedua" in text
    )
    assert (
        re.search(r"00:01:00.00:01:30\. Listen to the recording there\. Not acknowledged yet", text)
        and "No copy for playing could be made" in text
    )
    assert "No warnings were recorded" in text_of(export(api, run, "section90a_pdf"))


def test_f6_txt_translations_carry_source_and_notice(api, run):
    made = translation()
    text = export(api, run, "txt", rendition=made).decode()
    lines = text.splitlines()
    for source, line in zip(base(api)["segments"], made["segments"], strict=True):
        at = next(n for n, x in enumerate(lines) if source["text"] in x)
        assert lines[at + 1].strip().startswith(f"[English] {line['text']}") and ("[edited]" in lines[at + 1]) == line["edited"]
    assert 'Machine translation, except the lines marked "edited"' in text and "models disagree: pengarah." in text


@pytest.mark.parametrize("form", ["pdf", "docx", "txt", "srt", "vtt", "json"])
def test_f6_every_format_says_that_a_machine_translated_it(api, run, form):
    made = translation()
    made["segments"] = [{**s, "edited": False} for s in made["segments"]]
    assert "Machine translation. The source text prevails." in " ".join(
        shown(export(api, run, form, rendition=made), form).split()
    )
    made["segments"] = [{**s, "edited": True} for s in made["segments"]]
    text = " ".join(shown(export(api, run, form, rendition=made), form).split())
    assert "Machine translation" not in text and "corrected by a person" in text


@pytest.mark.parametrize("form", ["pdf", "docx", "txt", "json"])
def test_f6_a_line_without_translation_says_so(api, run, form):
    made = translation()
    made["segments"] = made["segments"][1:]
    if form != "json":
        assert "No translation of this line" in shown(export(api, run, form, rendition=made), form)


@pytest.mark.parametrize("form", ["txt", "json"])
def test_f6_a_summary_says_that_a_machine_made_it(api, run, form):
    summary = {
        "id": "r2",
        "kind": "summary",
        "language": "en",
        "points": [{"text": "He is an accountant.", "segment_ids": ["seg-0"]}],
    }
    from echoes_worker.render.labels import Labels

    assert Labels("en")("machine_made") in shown(export(api, run, form, rendition=summary), form)


def test_f11_the_bilingual_document(api, run):
    api.on["ocr"] = blocks(CLAIM, STAMP)
    data = copied([CLAIM.replace("8,000", "3,000")])
    segments = [
        {**s, "id": f"s{n}", "revision": 0, "edited": False} for n, s in enumerate(read(api, run, data, "a.pdf")["segments"])
    ]
    segments.append({**segments[0], "id": "blank", "locator": "page1/p99", "text": "", "words": [], "flags": []})
    done = [{"segment_id": "s0", "text": "I ask for RM 8,000.", "edited": True, "revision": 0, "stale": False}]
    made, _ = translated(
        api, run, data, "a.pdf", segments=segments, translations=done, certification={"open_marks": 2, "note": NOTE}, locale="en"
    )
    text = text_of(made)
    assert "Bilingual document" in text and "Malay" in text and 'except the lines marked "edited"' in text
    assert "I ask for RM 8,000. edited" in text and "readings differ" in text and "speech models" not in text


def test_marks_survive_a_line_break_in_the_text(api, run):
    made = base(api)
    differs = made["segments"][2]
    differs["text"] = differs["text"].replace(" oleh ", "\noleh ")
    assert "models disagree: pengarah." in shown(export(api, run, "txt", segments=made["segments"]), "txt")


# Level names --------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("form", ["pdf", "docx"])
@pytest.mark.parametrize("label", [{"en": "Eyes only", "ms": "Mata sahaja"}, None])
def test_the_level_has_its_name(api, run, form, label):
    item = {**base(api)["item"], "classification": "restricted", **({"classification_label": label} if label else {})}
    data = export(api, run, form, item=item)
    text = shown(data, form)
    if form == "docx":
        parts = zipfile.ZipFile(io.BytesIO(data))
        text += " ".join(parts.read(n).decode() for n in parts.namelist() if "header" in n)
    assert (label["en"].upper() if label else "HIGHLY CONFIDENTIAL") in text and "restricted" not in text.lower()


# F7: clocks that drift apart ----------------------------------------------------------------------------------------

TALK = "saya nampak dia masuk ke pejabat itu lalu mengambil dua fail dari almari besi di tepi tingkap"


@pytest.mark.parametrize("shift", [-1900, 700, 1900, 3500])
def test_f7_a_part_whose_clock_runs_differently_repeats_nothing(shift):
    out, doubts = joined(
        say("awal sekali", 460_000) + say(TALK, 468_000, 600), say(TALK, 468_000 + shift, 600) + say("tamat", 484_000 + shift)
    )
    assert " ".join(w.text for w in out) == f"awal sekali {TALK} tamat" and doubts == []


# F8: downloads ------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("status", [429, 503])
def test_f8_a_busy_store_is_asked_again(api, run, status):
    class Busy(dict):
        asked = 0

        def get(self, *key):
            self.asked += 1
            if self.asked <= 4:
                raise Reply(status, "busy", "Busy.", {"Retry-After": "0"})
            return super().get(*key)

    data = b"Teks biasa."
    job = {"item": api.item(data, "a.txt", "text/plain"), "source_blob_id": api.blob(data)}
    api.blobs = Busy(api.blobs)
    assert texts(run("ingest_document", job)) == ["Teks biasa."] and api.blobs.asked == 5


# F9: where the damage is --------------------------------------------------------------------------------------------


@pytest.fixture(scope="module")
def broken(tmp_path_factory) -> dict[str, bytes]:
    folder = tmp_path_factory.mktemp("media3")
    (folder / "a.wav").write_bytes(some_talk(40).wav())
    still = ["-f", "lavfi", "-i", "color=c=gray:s=64x48:r=10", "-shortest", "-c:v", "mpeg4", "-c:a", "mp3"]
    pieces = ["-c:a", "aac", "-movflags", "frag_keyframe+empty_moov", "-frag_duration", "1000000"]
    for name, args in {"a.avi": still, "a.mp4": pieces}.items():
        subprocess.run(["ffmpeg", "-v", "error", "-i", folder / "a.wav", *args, folder / name], check=True)
    return {n: (folder / n).read_bytes() for n in ("a.avi", "a.mp4")}


def test_f9_a_hole_in_a_recording_made_of_fragments(api, run, broken):
    data = bytearray(broken["a.mp4"])
    middle = data.index(b"moof", len(data) // 2) - 4
    data[middle : middle + 3000] = bytes(3000)
    found = warned(run("ingest_media", context(api, bytes(data), "a.mp4")))
    ((start, end),) = found["media_damaged"]["gaps"]
    assert 17_000 < start < 23_000 and 38_000 < end < 42_000


def test_f9_a_hole_in_an_avi(api, run, broken):
    data = broken["a.avi"]
    half = len(data) // 2
    found = warned(run("ingest_media", context(api, data[:half] + data[half + 20_000 :], "a.avi")))
    assert any(12_000 < a < 28_000 for a, _ in found["media_damaged"]["gaps"])


def test_f9_whole_files_have_no_gaps(api, run, broken):
    for name, data in broken.items():
        assert run("ingest_media", context(api, data, name))["warnings"] == [], name


# F10: hyphens -------------------------------------------------------------------------------------------------------


def test_f10_hyphens_after_prefixes_stay(api, run):
    """Also where the word without the hyphen, which means something else, stands in the same file."""
    lines = ["Saksi enggan re-", "sign kontrak syarikat co-", "op itu, dan doku-", "men lain."]
    others = "Dia mahu resign daripada coop ayam. Semua dokumen disahkan benar."
    data = outside_pdf(f"<p>{'<br>'.join(lines)}</p><p style='break-before:page'>{others}</p>")
    assert texts(read(api, run, data, "a.pdf"))[0] == "Saksi enggan re-sign kontrak syarikat co-op itu, dan dokumen lain."


# In place translation -----------------------------------------------------------------------------------------------


def test_words_on_slide_layouts_are_mentioned(api, run):
    deck = Presentation()
    slide = deck.slides.add_slide(deck.slide_layouts[5])
    slide.shapes.title.text = "Tajuk slaid"

    def saved() -> bytes:
        out = io.BytesIO()
        deck.save(out)
        return out.getvalue()

    assert read(api, run, saved(), "a.pptx")["warnings"] == []  # sample text of placeholders shows on no slide
    box = etree.fromstring(etree.tostring(slide.shapes.add_textbox(0, 0, Inches(3), Inches(1))._element))
    slide.shapes._spTree.remove(slide.shapes[-1]._element)
    box.find(".//{http://schemas.openxmlformats.org/drawingml/2006/main}p").append(
        etree.fromstring(
            '<a:r xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:t>SULIT: untuk SPRM sahaja</a:t></a:r>'
        )
    )
    deck.slide_layouts[5].shapes._spTree.append(box)
    found = read(api, run, saved(), "a.pptx")
    assert "SULIT: untuk SPRM sahaja" in texts(found) and not found["warnings"]
    assert "layout_text_not_read" in warned(translated(api, run, saved(), "a.pptx")[1])


def test_a_picture_inside_a_sentence_survives_lost_markers(api, run):
    letter = Document()
    line = letter.add_paragraph()
    line.add_run("Lihat gambar ")
    line.add_run().add_picture(io.BytesIO(files.picture("BUKTI")), width=Mm(20))
    line.add_run(" di atas dengan teliti.")
    out = io.BytesIO()
    letter.save(out)
    # The translation that people reviewed holds no markers.
    segments = [{"id": "s", "locator": "body/p1", "text": "Lihat gambar  di atas dengan teliti."}]
    ready = [{"segment_id": "s", "text": "Look closely at it.", "edited": False}]
    made, _ = translated(api, run, out.getvalue(), "a.docx", segments=segments, translations=ready)
    line = Document(io.BytesIO(made)).paragraphs[0]
    assert line.text == "Look closely at it." and len(line._p.findall(f".//{{{files.W}}}drawing")) == 1


@pytest.mark.parametrize("kind", ["docx", "pptx", "xlsx"])
def test_translating_with_the_same_words_changes_no_word(kind, tmp_path):
    """Every text of every part, in the same order, when each translation repeats its source."""
    source = getattr(files, kind)()
    (tmp_path / "a").write_bytes(source)
    units = documents.marked(str(tmp_path / "a"), kind)["units"]
    same = {u["locator"]: u["marked"] for u in units}
    documents.rewrite(str(tmp_path / "a"), kind, same, "ms", str(tmp_path / "b"), [])
    made = (tmp_path / "b").read_bytes()
    if kind == "xlsx":
        old, new = (load_workbook(io.BytesIO(d)) for d in (source, made))
        for sheet in old:
            for row in sheet.iter_rows():
                assert [c.value for c in row] == [new[sheet.title][c.coordinate].value for c in row]
        return
    old, new = zipfile.ZipFile(io.BytesIO(source)), zipfile.ZipFile(io.BytesIO(made))
    for name in (n for n in old.namelist() if n.endswith(".xml") and not n.startswith("docProps")):
        said = ["".join(t.text or "" for t in etree.fromstring(z.read(name)).iter("{*}t", "{*}instrText")) for z in (old, new)]
        assert said[0] == said[1], name


@pytest.mark.parametrize("kind", ["docx", "pptx", "xlsx"])
def test_translated_office_files_say_so_in_their_properties(api, run, kind):
    made, _ = translated(api, run, getattr(files, kind)(), f"a.{kind}")
    core = zipfile.ZipFile(io.BytesIO(made)).read("docProps/core.xml").decode()
    assert "Machine translation. The source text prevails." in core and "Terjemahan mesin." in core


@pytest.mark.parametrize(
    "name,data", [("a.txt", b"Satu ayat."), ("a.md", b"# Tajuk\n\nSatu ayat."), ("a.html", b"<body><p>Satu ayat.</p></body>"),
                  ("a.vtt", b"WEBVTT\n\n00:01.000 --> 00:02.000\nSatu ayat.\n"),
                  ("a.srt", b"1\n00:00:01,000 --> 00:00:02,000\nSatu ayat.\n")]
)  # fmt: skip
def test_translated_text_files_say_so(api, run, name, data):
    made, _ = translated(api, run, data, name)
    assert b"Machine translation. The source text prevails." in made
    assert not name.endswith("vtt") or made.startswith(b"WEBVTT\n\nNOTE\n")
    assert not name.endswith("srt") or (made.startswith(b"0\n00:00:00,000 --> ") and b"\n\n1\n00:00:01,000 --> " in made)


# Statements and reports ---------------------------------------------------------------------------------------------


def numbered(count: int, tag: str) -> str:
    return " ".join(f"{tag}{n}x" for n in range(count))


def test_a_long_answer_is_printed_whole_and_soon(api, run):
    """An answer of 700 words took minutes, because its narrowest width was measured letter by letter."""
    made = statement()
    made["blocks"] = [
        {"id": "b1", "type": "qa", "question": numbered(60, "Que"), "answer": numbered(1500, "Ans"), "segment_ids": ["seg-0"]},
        {"id": "b2", "type": "qa", "question": "Ada lagi?", "answer": None, "segment_ids": []},
    ]
    made["readback"]["corrections"] = [{"block_id": "b1", "before": numbered(300, "Bef"), "after": numbered(300, "Aft")}]
    made["template"]["closing"] = numbered(100, "Clo")
    began = time.monotonic()
    text = text_of(export(api, run, "statement_pdf", statement=made))
    assert time.monotonic() - began < 20
    parts = [numbered(60, "Que"), numbered(1500, "Ans"), numbered(100, "Clo")]
    assert re.findall(r"\b(?:Que|Ans|Clo)\d+x", text) == " ".join(parts).split()
    assert Counter(re.findall(r"\b(?:Bef|Aft)\d+x", text)) == Counter(f"{numbered(300, 'Bef')} {numbered(300, 'Aft')}".split())
    assert "None" not in text and "(tiada jawapan ditulis)" in text


def test_a_workbook_keeps_titles_notes_and_empty_sections(api, run):
    made = usage_report("xlsx")
    title = "Departments and their use of recordings in November"
    made["report"]["sections"][0] |= {"title": title, "note": "Deleted items are counted."}
    book = load_workbook(io.BytesIO(api.blobs[run("report", made)["blob_id"]]))
    front = " ".join(str(c.value) for row in book.worksheets[0].iter_rows() for c in row if c.value)
    assert title in front and "Deleted items are counted." in front and "Failures" in book.sheetnames


# Shutdown -----------------------------------------------------------------------------------------------------------


def test_sigterm_in_the_middle_of_a_transcription(api, tmp_path):
    api.on_transcribe = lambda *a: time.sleep(15)
    key = api.job("ingest_media", context(api, some_talk(20).wav()))
    env = {"PATH": os.environ["PATH"], "ECHOES_INTERNAL_URL": api.url, "ECHOES_WORKER_SECRET": SECRET,
           "ECHOES_WORK_DIR": str(tmp_path / "work"), "ECHOES_SHUTDOWN_GRACE_S": "1"}  # fmt: skip
    process = subprocess.Popen([sys.executable, "-m", "echoes_worker"], env=env, stderr=subprocess.DEVNULL)
    try:
        deadline = time.monotonic() + 60
        while not api.heard and time.monotonic() < deadline:
            time.sleep(0.1)
        process.send_signal(signal.SIGTERM)
        assert process.wait(10) == 0
    finally:
        process.kill()
    assert api.fails[key]["code"] == "worker_stopped" and api.fails[key]["retryable"] and key not in api.results
    assert list((tmp_path / "work" / "jobs").iterdir()) == []


def test_a_job_claimed_while_the_worker_stops_is_handed_back(api, worker):
    claim = api.claim

    def slow(body):
        worker.stop()
        time.sleep(worker.cfg.shutdown_grace_s + 0.5)
        return claim(body)

    api.claim = slow
    key = api.job("translate", {"target_language": "en", "segments": [{"id": "x", "text": "selamat pagi"}]})
    assert worker.once()
    assert api.fails[key]["code"] == "worker_stopped" and key not in api.results
