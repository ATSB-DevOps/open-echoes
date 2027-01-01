"""Faults found by the independent audit. Each test failed before its fix. Names start with the number of the finding."""

from __future__ import annotations

import base64
import io
import json
import os
import subprocess
import sys
import tempfile
import time
import unicodedata

import files
import numpy as np
import pypdfium2
import pytest
from conftest import Voice
from docx import Document
from fake_api import Reply
from openpyxl import Workbook
from pdfminer.high_level import extract_text
from test_media_jobs import context
from test_render import MALAY, base, export, statement, text_of

from echoes_worker import log
from echoes_worker.documents import pdf
from echoes_worker.errors import JobError
from echoes_worker.speech import segments
from echoes_worker.speech.chunks import Chunk
from echoes_worker.speech.merge import Speakers, join_chunk
from echoes_worker.speech.words import Word, from_answer

# Both sentences look right to one PDF reader and come out wrong: its text layer lists some vowel signs as they are drawn.
TAMIL = "நான் அவரைக் கோயிலில் பார்த்தேன். அவர் பணத்தை எடுத்துக்கொண்டு ஓடினார்; ஸ்ரீ க்ஷேத்ரம்."


def warned(result: dict) -> dict[str, dict]:
    """Warnings by code, after checking their shape (contract section 15)."""
    out = {}
    for w in result["warnings"]:
        assert set(w) <= {"code", "serious", "params"} and isinstance(w["serious"], bool)
        assert w["code"] not in out, "each code once"
        out[w["code"]] = w.get("params", {})
    return out


def serious(result: dict) -> set[str]:
    return {w["code"] for w in result["warnings"] if w["serious"]}


def read(api, run, data: bytes, name: str, mime: str = "application/octet-stream") -> dict:
    return run("ingest_document", {"item": api.item(data, name, mime), "source_blob_id": api.blob(data)})


def texts(result: dict) -> list[str]:
    return [s["text"] for s in result["segments"]]


def flat(text: str) -> str:
    return "".join(unicodedata.normalize("NFC", text).split())


def refuse_ai(data, count):
    raise Reply(403, "policy_denied", "AI is off for this department.")


def outside_pdf(html: str) -> bytes:
    """A PDF as another program would make it: without the text layer repair of Echoes."""
    code = "import sys, weasyprint; sys.stdout.buffer.write(weasyprint.HTML(string=sys.stdin.read()).write_pdf())"
    return subprocess.run([sys.executable, "-c", code], input=html.encode(), capture_output=True, check=True).stdout


# H1, M2, M3: PDF ----------------------------------------------------------------------------------------------------


def tamil_pdf(api, run) -> bytes:
    """One of our own exports. Its letters are stored as drawn; only its extra text layer says what they mean."""
    made = base(api)
    made["segments"] = [{**made["segments"][1], "text": TAMIL, "words": []}, made["segments"][0]]
    data = api.blobs[run("export", {**made, "format": "pdf"})["blob_id"]]
    with tempfile.NamedTemporaryFile(suffix=".pdf") as fh:
        fh.write(data)
        fh.flush()
        page = pdf.read_pdf(fh.name)[0]
    assert flat(TAMIL) not in flat("".join(p["text"] for p in page["paragraphs"])), "read well, so this proves nothing"
    return data


def test_h1_tamil_that_two_readers_read_differently_goes_to_ocr(api, run):
    data = tamil_pdf(api, run)
    api.on["ocr"] = lambda d, n: {"blocks": [{"text": TAMIL}], "language": "ta"}
    result = read(api, run, data, "a.pdf", "application/pdf")
    said = [s for s in result["segments"] if any(0xB80 <= ord(c) < 0xC00 for c in s["text"])]
    assert said and {flat(s["text"]) for s in said} == {flat(TAMIL)}
    assert all(s["model_call_id"] for s in said)


def test_h1_without_ai_the_doubtful_text_is_kept_and_flagged(api, run):
    data = tamil_pdf(api, run)
    api.on["ocr"] = refuse_ai
    result = read(api, run, data, "a.pdf", "application/pdf")
    assert warned(result)["text_layer_unreliable"] == {"pages": [1]} and "text_layer_unreliable" in serious(result)
    assert any(MALAY in t for t in texts(result))


def test_h1_a_plain_malay_page_is_not_sent_away(api, run):
    result = read(api, run, files.pdf(["Saya bekerja di Kuala Lumpur sejak tahun 2019 sebagai akauntan."]), "a.pdf")
    assert api.purpose_calls("ocr") == [] and result["warnings"] == []


FOOTER = "Dimuat turun daripada sistem e-Filing pada 12/03/2025 oleh pengguna A1234"


def stamped_scan() -> bytes:
    picture = base64.b64encode(files.picture("PENGAKUAN SAKSI")).decode()
    return outside_pdf(
        f"<img src='data:image/png;base64,{picture}' style='width:170mm;height:215mm'><p style='font:8pt sans-serif'>{FOOTER}</p>"
    )


def test_m2_a_scan_with_a_stamped_footer_is_read(api, run):
    result = read(api, run, stamped_scan(), "a.pdf")
    assert texts(result) == ["Read from picture", "Second block", FOOTER]
    assert len({s["locator"].split("@")[0] for s in result["segments"]}) == 3
    assert result["warnings"] == []


def test_m2_a_scan_that_cannot_be_read_is_reported(api, run):
    api.on["ocr"] = refuse_ai
    result = read(api, run, stamped_scan(), "a.pdf")
    assert texts(result) == [FOOTER]
    assert warned(result) == {"page_images_not_read": {"pages": [1]}}


def test_m2_a_letterhead_picture_is_not_a_scan(api, run):
    picture = base64.b64encode(files.picture("LOGO")).decode()
    body = "".join(f"<p>Perenggan nombor {n} dalam surat rasmi ini.</p>" for n in range(12))
    result = read(api, run, outside_pdf(f"<img src='data:image/png;base64,{picture}' style='width:60mm'>{body}"), "a.pdf")
    assert len(api.purpose_calls("ocr")) == 1  # the picture alone, and the text of the file stays
    typed = [s["text"] for s in result["segments"] if "/picture" not in s["locator"]]
    assert typed == [f"Perenggan nombor {n} dalam surat rasmi ini." for n in range(12)] and len(result["segments"]) == 14


def test_l9_little_text_on_one_page_does_not_fail_the_document_without_ai(api, run):
    api.on["ocr"] = refuse_ai
    result = read(api, run, files.pdf(["Saya bekerja di Kuala Lumpur sejak tahun 2019."], ["Lampiran A"], None), "a.pdf")
    assert texts(result) == ["Saya bekerja di Kuala Lumpur sejak tahun 2019.", "Lampiran A"]
    assert warned(result) == {"page_images_not_read": {"pages": [3]}}
    only = {"item": api.item(stamped_scan(), "a.png"), "source_blob_id": api.blob(files.picture())}
    only["item"]["sha256"] = None
    assert run.fails("ingest_document", only)["code"] == "policy_denied"  # nothing at all could be read


def broken_lines(*lines: str) -> bytes:
    return outside_pdf(f"<style>p{{font:12pt sans-serif}}</style><p>{'<br>'.join(lines)}</p>")


def test_m3_malay_reduplication_keeps_its_hyphen_at_a_line_break(api, run):
    data = broken_lines(
        "Saksi melihat kanak-", "kanak itu berlari-", "lari, dan orang-", "orang kampung menjual sayur-", "mayur serta tolong-",
        "menolong. Rujukan 2024-", "001 disahkan oleh Abdul-", "Rahman dalam memperke-", "nalkan surat yang memperkenalkan beliau itu.",
    )  # fmt: skip
    assert texts(read(api, run, data, "a.pdf")) == [
        "Saksi melihat kanak-kanak itu berlari-lari, dan orang-orang kampung menjual sayur-mayur serta tolong-menolong. "
        "Rujukan 2024-001 disahkan oleh Abdul-Rahman dalam memperkenalkan surat yang memperkenalkan beliau itu."
    ]


# H2, L6, L7: recordings ---------------------------------------------------------------------------------------------


@pytest.fixture(scope="module")
def media(tmp_path_factory):
    """The same minute of speech in several containers."""
    folder = tmp_path_factory.mktemp("media")
    voice = Voice(1).pause(0.5)
    while voice.seconds < 60:
        voice.sentence(0).pause(0.6)
    (folder / "a.wav").write_bytes(voice.wav())
    kinds = {"m4a": ["-c:a", "aac", "-movflags", "+faststart"], "mp3": ["-b:a", "64k"], "flac": [], "ogg": ["-c:a", "libopus"],
             "webm": ["-c:a", "libopus"]}  # fmt: skip
    for kind, args in kinds.items():
        subprocess.run(
            ["ffmpeg", "-loglevel", "error", "-i", str(folder / "a.wav"), *args, str(folder / f"a.{kind}")], check=True
        )
    return {p.suffix[1:]: p.read_bytes() for p in folder.iterdir()}


KINDS = ["wav", "m4a", "mp3", "flac", "ogg", "webm"]


@pytest.mark.parametrize("kind", KINDS)
def test_h2_a_whole_recording_has_no_warnings(api, run, media, kind):
    assert run("ingest_media", context(api, media[kind], f"a.{kind}"))["warnings"] == []


@pytest.mark.parametrize("kind", KINDS)
def test_h2_a_truncated_recording_is_reported(api, run, media, kind):
    data = media[kind][: int(len(media[kind]) * 0.6)]
    result = run("ingest_media", context(api, data, f"a.{kind}"))
    found = warned(result)["media_incomplete"]
    assert "media_incomplete" in serious(result)
    assert found["decoded_ms"] == result["duration_ms"] and 30_000 < found["decoded_ms"] < 45_000
    if kind != "ogg":  # an Ogg file does not say how long it should have been
        assert abs(found["expected_ms"] - 61_300) < 200


@pytest.mark.parametrize("kind", ["m4a", "mp3", "flac", "ogg", "webm"])
def test_h2_damage_in_the_middle_is_reported_and_times_stay_true(api, run, media, kind):
    whole = run("ingest_media", context(api, media[kind], f"a.{kind}"))
    data = bytearray(media[kind])
    data[len(data) // 2 : len(data) // 2 + len(data) // 20] = bytes(len(data) // 20)
    result = run("ingest_media", context(api, bytes(data), f"a.{kind}"))
    assert "media_damaged" in serious(result)
    gaps = warned(result)["media_damaged"]["gaps"]
    assert gaps and all(28_000 < a <= b < 36_000 for a, b in gaps)
    if kind != "mp3":  # MP3 holds no times, so what follows the damage moves; the warning says where that begins
        assert abs(result["duration_ms"] - whole["duration_ms"]) < 100
        last = [r["segments"][-1]["words"][-1]["s"] for r in (whole, result)]
        assert abs(last[0] - last[1]) < 120


def test_l7_other_sound_tracks_are_reported(api, run, tmp_path):
    for n in (1, 2):
        (tmp_path / f"{n}.wav").write_bytes(Voice(n).pause(0.3).sentence(0).wav())
    out = tmp_path / "a.mka"
    subprocess.run(
        ["ffmpeg", "-loglevel", "error", "-i", str(tmp_path / "1.wav"), "-i", str(tmp_path / "2.wav"), "-map", "0:a", "-map", "1:a",
         "-c:a", "flac", str(out)], check=True)  # fmt: skip
    result = run("ingest_media", context(api, out.read_bytes(), "a.mka"))
    assert warned(result) == {"other_audio_tracks": {"tracks": [2]}} and serious(result) == {"other_audio_tracks"}


def test_l6_words_only_the_second_model_heard_are_reported(api, run):
    def answer(meta, words, count):
        return {"model_call_id": "c1", "timing": "word", "words": []} if meta["pass"] == "primary" else None

    api.on_transcribe = answer
    result = run("ingest_media", context(api, Voice(glide=True).pause(0.5).sentence(0).wav(), second_opinion=True))
    ranges = warned(result)["second_model_heard_more"]["ranges"]
    assert serious(result) == {"second_model_heard_more", "speech_without_words"}  # the first model said nothing, twice
    assert len(ranges) == 1 and ranges[0][0] <= 1_000 and ranges[0][1] >= 3_000


# M1, L9: joining ----------------------------------------------------------------------------------------------------


def word(text: str, start: int, speaker: str = "x") -> Word:
    return Word(text, start, start + 300, speaker)


def test_m1_words_out_of_order_are_neither_lost_nor_doubled():
    speakers = Speakers()
    done = join_chunk([], [word("dua", 479_300)], Chunk(0, 0, 480_000, 0), speakers)
    fresh = [word("lewat", 481_200, "y"), word("dua", 479_300), word("tiga", 482_000)]
    out = join_chunk(done, fresh, Chunk(1, 465_000, 900_000, 480_000), speakers)
    assert sorted(w.text for w in out) == ["dua", "lewat", "tiga"]


def test_m1_out_of_order_words_beyond_the_overlap_do_not_shift_the_splice():
    speakers = Speakers()
    first = [word(t, 468_000 + n * 1000) for n, t in enumerate(["a", "b", "c", "d", "e"])]
    done = join_chunk([], first, Chunk(0, 0, 480_000, 0), speakers)
    fresh = [word("a", 468_000), word("jauh", 483_000, "y"), word("jauh2", 484_000, "y")]
    fresh += [word(t, 469_000 + n * 1000) for n, t in enumerate(["b", "c", "d", "e"])] + [word("f", 482_000)]
    out = join_chunk(done, fresh, Chunk(1, 465_000, 900_000, 480_000), speakers)
    assert sorted(w.text for w in out) == sorted(["a", "b", "c", "d", "e", "jauh", "jauh2", "f"])


def answer_of(*words: tuple[str, int, str | None]) -> dict:
    return {"model_call_id": "c", "timing": "word", "words": [
        {"text": t, "start_ms": s, "end_ms": s + 300, "speaker": who} for t, s, who in words
    ]}  # fmt: skip


def test_m1_times_that_had_to_be_changed_are_flagged():
    words = from_answer(answer_of(("satu", 1_000, "a"), ("dua", 9_000, "a"), ("tiga", 3_000, "a")), 0, 20_000)
    built = segments.build(words, np.full(1_000, -20.0))
    changed = [s for s in built if "tiga" in s["text"]]
    assert changed[0]["flags"] == ["no_timing"]
    assert {(w["s"], w["e"]) for w in changed[0]["words"]} == {(changed[0]["start_ms"], changed[0]["end_ms"])}


def test_m1_people_talking_at_once_keep_their_own_times():
    words = from_answer(answer_of(("panjang", 1_000, "a"), ("sekali", 9_000, "a"), ("ya", 3_000, "b")), 0, 20_000)
    assert [w.start_ms for w in words] == [1_000, 9_000, 3_000]


def test_l9_a_join_without_a_common_word_is_reported(api, run):
    def answer(meta, words, count):
        if meta["start_ms"] == 0:
            return None
        return answer_of(*((f"lain{n}", n * 400, "s") for n in range(100)))

    api.on_transcribe = answer
    voice = Voice(1, glide=True).pause(0.5)
    while voice.seconds < 11 * 60:
        voice.sentence(0).pause(0.6)
    result = run("ingest_media", context(api, voice.wav()))
    cut = next(h["start_ms"] for h in api.heard if h["start_ms"]) + 15_000
    assert cut in warned(result)["join_uncertain"]["at_ms"]
    assert serious(result) == {"join_uncertain", "speech_without_words"}  # that answer covers 40 s of three minutes


# M4, M5, M6, L4, L5: other documents --------------------------------------------------------------------------------

PAGE = (
    b"<html><body><p>Perenggan pertama.</p><pre>Baris 1: wang dipindahkan\nBaris 2: RM5000</pre>"
    b"<p translate='no'>Saya mengaku bersalah.</p><textarea>teks dalam borang</textarea>"
    b"<p>Nama <span translate='no'>Kampung Baru</span> kekal.</p><p>Akhir sekali.</p></body></html>"
)


def test_m4_text_that_must_not_be_translated_is_still_read(api, run):
    result = read(api, run, PAGE, "a.html", "text/html")
    assert texts(result) == [
        "Perenggan pertama.", "Baris 1: wang dipindahkan\nBaris 2: RM5000", "Saya mengaku bersalah.", "teks dalam borang",
        "Nama Kampung Baru kekal.", "Akhir sekali.",
    ]  # fmt: skip


def test_m4_and_still_not_translated(api, run):
    segments_read = read(api, run, PAGE, "a.html", "text/html")["segments"]
    known = [{"id": f"i{n}", **s} for n, s in enumerate(segments_read)]
    done = [{"segment_id": s["id"], "text": "T:" + s["text"]} for s in known]
    context_ = {"item": api.item(PAGE, "a.html", "text/html"), "source_blob_id": api.blob(PAGE), "target_language": "en"}
    for more in ({}, {"segments": known, "translations": done}):
        out = api.blobs[run("translate_file", {**context_, **more})["blob_id"]].decode()
        for kept in ("Baris 2: RM5000", '<p translate="no">Saya mengaku bersalah.</p>', ">teks dalam borang<", ">Kampung Baru<"):
            assert kept in out, kept
        assert ("»AKHIR SEKALI." if not more else "T:Akhir sekali.") in out


CUES = """1
00:00:01,000 --> 00:00:03,000
Harga itu < RM5 dan untungnya > RM2 sahaja

2
00:00:04,000 --> 00:00:05,000
<i>betul</i> {\\an8}<font color="red">sekali</font>
"""


def test_m5_words_between_angle_brackets_stay_in_subtitles(api, run):
    assert texts(read(api, run, CUES.encode(), "a.srt")) == ["Harga itu < RM5 dan untungnya > RM2 sahaja", "betul sekali"]
    vtt = "WEBVTT\n\n00:01.000 --> 00:03.000\n<v.loud Encik Ali>Saya <00:02.000><c.x>nampak</c>\n"
    assert texts(read(api, run, vtt.encode(), "a.vtt")) == ["Encik Ali: Saya nampak"]


def workbook() -> bytes:
    book = Workbook()
    sheet = book.active
    for n, (value, form) in enumerate(
        ((12345678901, "000000000000"), (123456789, "0000000000"), (90101145678, "000000-00-0000"), (7, "0000.00"), (5, "0"),
         ("=1500+2500", "General"), ("=A5*2", "General")), 1,
    ):  # fmt: skip
        sheet.cell(n, 1, value).number_format = form
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


def test_m6_leading_zeros_and_missing_formula_results(api, run):
    result = read(api, run, workbook(), "a.xlsx")
    assert texts(result) == ["012345678901", "0123456789", "090101-14-5678", "0007.00", "5"]
    # A format that puts strokes of its own between the digits is named since round 6.
    odd = {"cells_not_decided": {"count": 1, "places": ["sheet1/rows3"]}}
    assert warned(result) == {"formula_results_missing": {"cells": 2}} | odd
    assert serious(result) == {"formula_results_missing", "cells_not_decided"}


def test_l4_equations_alternatives_and_embedded_documents_in_word(api, run):
    math = "http://schemas.openxmlformats.org/officeDocument/2006/math"
    mc = "http://schemas.openxmlformats.org/markup-compatibility/2006"
    source = files.docx()
    body = files.part(source, "word/document.xml").decode()
    para = "<w:p><w:r><w:t>{}</w:t></w:r></w:p>"
    more = (
        f'<w:p><w:r><w:t xml:space="preserve">Jumlah ialah </w:t></w:r><m:oMath xmlns:m="{math}"><m:r><m:t>x=</m:t></m:r>'
        "<m:f><m:num><m:r><m:t>5000</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath>"
        '<w:r><w:t xml:space="preserve"> ringgit.</w:t></w:r></w:p>'
        f'<mc:AlternateContent xmlns:mc="{mc}"><mc:Choice Requires="wps">{para.format("Dalam pilihan.")}</mc:Choice>'
        f"<mc:Fallback>{para.format('Dalam pilihan.')}</mc:Fallback></mc:AlternateContent>"
        '<w:p><w:r><w:sym w:font="Wingdings" w:char="F0FE"/></w:r><w:r><w:t xml:space="preserve"> Setuju</w:t></w:r></w:p>'
        '<w:altChunk xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rIdX"/>'
    )
    at = body.rindex("<w:sectPr")
    data = files.replace(source, {"word/document.xml": (body[:at] + more + body[at:]).encode()})
    result = read(api, run, data, "a.docx")
    assert "Jumlah ialah x=5000/2 ringgit." in texts(result)
    assert texts(result).count("Dalam pilihan.") == 1 and "☑ Setuju" in texts(result)
    assert warned(result) == {"embedded_content_skipped": {"count": 1}} and serious(result) == {"embedded_content_skipped"}
    out = run("translate_file", {"item": api.item(data, "a.docx"), "source_blob_id": api.blob(data), "target_language": "en"})
    made = files.part(api.blobs[out["blob_id"]], "word/document.xml").decode()
    assert made.count("»DALAM PILIHAN.") == 2 and "<m:num>" in made
    assert warned(out)["embedded_content_skipped"] == {"count": 1}


def test_l5_a_guessed_encoding_is_reported(api, run):
    result = read(api, run, "Encik José bayar RM5 – café di Jalan Señor".encode("cp1252"), "a.txt")
    assert warned(result)["encoding_guessed"]["charset"] and serious(result) == {"encoding_guessed"}
    for data in ("Encik José".encode(), "Encik José".encode("utf-16")):
        assert read(api, run, data, "a.txt")["warnings"] == []
    declared = "<html><meta charset='windows-1252'><p>Encik José bayar</p></html>".encode("cp1252")
    assert read(api, run, declared, "a.html")["warnings"] == []


# M7, M8, L8, L9: the worker itself ----------------------------------------------------------------------------------


@pytest.mark.parametrize("plant", [os.symlink, os.link])
def test_m7_a_link_planted_by_a_parser_is_not_followed(api, run, monkeypatch, tmp_path, plant):
    from echoes_worker.documents import pipeline
    from echoes_worker.render import jobs

    secret = tmp_path / "secret"
    secret.write_text("TOP-SECRET-VALUE")

    def planting(real):
        def op(name, **args):
            out = real(name, **args)
            target = args.get("target")
            if name == "documents.ops.extract":
                target = out["images"][0]["path"]
            if target:
                os.unlink(target)
                plant(secret, target)
            return out

        return op

    monkeypatch.setattr(pipeline, "run_op", planting(pipeline.run_op))
    monkeypatch.setattr(jobs, "run_op", planting(jobs.run_op))
    data = b"Selamat pagi semua orang.\n"
    picture = files.picture()
    for kind, made in (
        ("translate_file", {"item": api.item(data, "a.txt"), "source_blob_id": api.blob(data), "target_language": "en"}),
        ("ingest_document", {"item": api.item(picture, "a.png"), "source_blob_id": api.blob(picture)}),
        ("export", base(api, format="txt")),
    ):
        failure = run.fails(kind, made)
        assert failure["code"] == "result_refused" and not failure["retryable"], kind
    assert not any(b"TOP-SECRET" in blob for blob in api.blobs.values())
    assert "VE9QLVNFQ1JFV" not in json.dumps(api.calls)


def test_m7_only_files_directly_in_the_job_folder_are_read(tmp_path):
    from echoes_worker.sandbox.made import open_made

    folder = tmp_path / "job"
    folder.mkdir()
    (tmp_path / "other").write_text("x")
    (folder / "good").write_text("x")
    os.mkfifo(folder / "pipe")
    with open_made(folder / "good", folder) as fh:
        assert fh.read() == b"x"
    for bad in (tmp_path / "other", folder / ".." / "other", folder / "pipe", folder / "missing", folder):
        with pytest.raises(JobError):
            open_made(bad, folder)


def test_m8_a_missing_landlock_is_an_error_in_the_log_and_told_to_the_server(api, worker, monkeypatch):
    from echoes_worker import selfcheck
    from echoes_worker.sandbox import run as sandbox

    out = io.StringIO()
    monkeypatch.setitem(log._state, "stream", out)
    monkeypatch.setattr(sandbox, "confined", False, raising=False)
    monkeypatch.setitem(sandbox.USE, "landlock", False)
    folder = worker.space.create()
    try:
        assert selfcheck.check(folder)  # work goes on
    finally:
        worker.space.remove(folder)
    lines = [json.loads(x) for x in out.getvalue().splitlines()]
    assert [x["level"] for x in lines if x["event"] == "sandbox.files_not_confined"] == ["error"]
    assert worker.once() is False
    assert api.capabilities == {"landlock": False}
    monkeypatch.setattr(sandbox, "confined", True)
    worker.once()
    assert api.capabilities == {"landlock": True}


def test_l8_sigterm_while_the_log_is_being_written(tmp_path):
    code = """
import os, signal, time
from echoes_worker import log, runner
def run(self):
    with log._lock:
        os.kill(os.getpid(), signal.SIGTERM)
        time.sleep(0.3)
    assert self.stopping.wait(5)
    time.sleep(0.3)
    print("stopped")
runner.Worker.run = run
runner.main()
"""
    env = {"PATH": os.environ["PATH"], "ECHOES_INTERNAL_URL": "http://127.0.0.1:9", "ECHOES_WORKER_SECRET": "x" * 32,
           "ECHOES_WORK_DIR": str(tmp_path)}  # fmt: skip
    done = subprocess.run([sys.executable, "-c", code], env=env, capture_output=True, text=True, timeout=20)
    assert "stopped" in done.stdout and "worker.stopping" in done.stderr


def test_l9_a_failing_liveness_file_does_not_stop_the_heartbeat(api, worker):
    def broken() -> None:
        raise OSError(28, "No space left on device")

    worker.alive = broken
    api.on["translate"] = lambda data, count: (
        time.sleep(1.2) or {"segments": [{"id": s["id"], "text": "ok"} for s in data["segments"]]}
    )
    key = api.job("translate", {"target_language": "en", "segments": [{"id": "1", "text": "Saya nampak dia"}]})
    assert worker.once() and key in api.results
    assert len(api.beats) >= 3


def test_l9_a_claim_that_cannot_be_used_is_reported_as_failed(api, worker, monkeypatch):
    key = api.job("translate", {})
    real = api.claim
    monkeypatch.setattr(api, "claim", lambda body: (lambda c: c and {**c, "job": {"id": c["job"]["id"]}})(real(body)))
    worker.once()
    assert api.fails[key]["code"] == "bad_request" and not api.fails[key]["retryable"]


# M9, L1, L2, L3: what is printed ------------------------------------------------------------------------------------


def test_m9_the_statement_says_confirmed_only_when_it_was(api, run):
    plain = statement(language="en")
    for confirmed, said in ((None, False), (False, False), ("yes", False), (True, True)):
        given = {**plain["readback"], **({} if confirmed is None else {"confirmed": confirmed})}
        text = text_of(export(api, run, "statement_pdf", statement={**plain, "readback": given}))
        assert ("The witness confirmed that it is correct." in text) is said, confirmed
        assert ("does not say that the witness confirmed" in text) is not said, confirmed


ALERTS = [
    {"id": "w1", "code": "media_incomplete", "serious": True, "params": {"expected_ms": 120_000, "decoded_ms": 74_000},
     "acknowledged_by": {"id": "u", "name": "Nurul Aina"}, "acknowledged_at": "2026-12-21T04:05:00Z", "note": "Checked with the officer"},
    {"id": "w2", "code": "join_uncertain", "serious": True, "params": {"at_ms": [480_000]}, "acknowledged_by": None},
    {"id": "w3", "code": "table_headers_kept", "serious": False, "params": {}},
    {"id": "w4", "code": "from_the_future", "serious": True, "params": {}},
]  # fmt: skip


def flagged(api) -> dict:
    more = base(api, warnings=ALERTS)
    more["segments"][0]["flags"] = ["new_speaker_label", "low_audio"]
    return more


@pytest.mark.parametrize("form", ["pdf", "docx", "txt"])
@pytest.mark.parametrize("locale", ["en", "ms"])
def test_l1_exports_carry_flags_and_warnings(api, run, show, form, locale):
    data = api.blobs[run("export", {**flagged(api), "format": form, "locale": locale})["blob_id"]]
    (show / f"flags-{locale}.{form}").write_bytes(data)
    if form == "pdf":
        first = " ".join(pypdfium2.PdfDocument(data)[0].get_textpage().get_text_range().split())
        text = text_of(data)
    elif form == "txt":
        text = first = " ".join(data.decode().split())
    else:
        doc = Document(io.BytesIO(data))
        text = " ".join(p.text for p in doc.paragraphs) + " ".join(c.text for t in doc.tables for r in t.rows for c in r.cells)
        text = first = " ".join(text.split())
    says = {
        "en": (
            "1 min 14 s of 2 min 00 s",
            "00:08:00",
            "Nurul Aina",
            "Checked with the officer",
            "Not acknowledged",
            "from_the_future",
        ),
        "ms": (
            "1 min 14 s daripada 2 min 00 s",
            "00:08:00",
            "Nurul Aina",
            "Checked with the officer",
            "Belum diambil maklum",
            "from_the_future",
        ),
    }[locale]
    for wanted in says:
        assert wanted in first, wanted
    assert "table_headers_kept" not in text
    for tag in {"en": ("new voice", "faint sound", "edited", "models disagree"),
                "ms": ("suara baharu", "bunyi perlahan", "disunting", "model tidak sepakat")}[locale]:  # fmt: skip
        assert text.count(tag) >= 2, tag  # in the text and in the legend


def test_l1_a_translation_keeps_the_flags_of_its_source(api, run):
    from test_render import translation

    text = export(api, run, "txt", rendition=translation(), warnings=ALERTS, segments=flagged(api)["segments"]).decode()
    assert "[Encik Ahmad] [new voice; faint sound]" in text and "models disagree" in text
    assert json.loads(export(api, run, "json", warnings=ALERTS))["warnings"] == ALERTS


def test_l2_drafts_and_documents_are_described_as_they_are(api, run):
    def said(kind: str, status: str) -> str:
        made = base(api, format="statement_pdf", statement=statement(language="en", status=status, locked_at=None))
        made["item"]["kind"] = kind
        return text_of(api.blobs[run("export", made)["blob_id"]])

    for status in ("draft", "in_review"):
        text = said("audio", status)
        assert "First drafted by a machine from the recording" in text and "then reviewed" not in text
        assert "not finished" in text
    text = said("document", "signed")
    assert "from the document, then reviewed" in text and "the recording" not in text


@pytest.mark.parametrize("code", [0xFFFE, 0xFFFF, 0x1FFFE, 0xFDD0, 0xFDEF])
def test_l3_code_points_that_are_not_characters(api, run, code):
    made = base(api)
    made["segments"][0]["text"] = "Saya" + chr(code) + " nampak"
    for form in ("docx", "txt"):
        assert run("export", {**made, "format": form})["blob_id"]
    source = files.docx()
    api.on["translate"] = lambda d, n: {
        "segments": [{"id": s["id"], "text": "I saw" + chr(code) + " him"} for s in d["segments"]]
    }
    out = run(
        "translate_file",
        {"item": api.item(source, "a.docx"), "source_blob_id": api.blob(source), "target_language": "en"},
    )
    assert b"I saw him" in files.part(api.blobs[out["blob_id"]], "word/document.xml")


def test_ligatures_are_plain_letters_in_the_text_layer(tmp_path):
    from echoes_worker.render.common import SANS, SERIF
    from echoes_worker.render.pdf import write_pdf

    for family in (SANS, SERIF):
        style = f"font:20px {family.replace(chr(39), chr(34))}"
        write_pdf(f"<html lang=en><title>x</title><p style='{style}'>confirmed file office affluent</p>", tmp_path / "x.pdf")
        assert extract_text(tmp_path / "x.pdf").split() == ["confirmed", "file", "office", "affluent"], family
        page = pypdfium2.PdfDocument(tmp_path / "x.pdf")[0].get_textpage()
        assert page.get_text_range().split() == ["confirmed", "file", "office", "affluent"], family
        assert page.search("confirmed").get_next() is not None


def test_warnings_are_never_plain_strings(api, run):
    data = files.xlsx()
    out = run("translate_file", {"item": api.item(data, "a.xlsx"), "source_blob_id": api.blob(data), "target_language": "ms"})
    assert warned(out) and serious(out) == set()
