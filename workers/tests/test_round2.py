"""Second round of repairs: what people wrote, pictures, forms, waiting, long estimates. Numbers are in test_numbers.py."""

from __future__ import annotations

import base64
import io
import threading
import time
from pathlib import Path
from types import SimpleNamespace

import files
import numpy as np
import pytest
from conftest import wav
from openpyxl import Workbook, load_workbook
from test_audit import outside_pdf, read, serious, texts, warned
from test_audit2 import blocks, translated
from test_audit3 import shown
from test_audit4 import context
from test_render import export, translation
from test_round1 import Clock, segments_of, small_files, web

from echoes_worker.errors import JobError

# C-2: what a person wrote ------------------------------------------------------------------------------------------------


def lines_of(segments: list[dict], *what: tuple[str, bool, bool]) -> list[dict]:
    """Earlier translations, line by line: text, whether a person wrote it, whether the source was changed since."""
    return [
        {"segment_id": s["id"], "text": text, "edited": edited, "stale": stale, "source_revision": 1, "revision": 1, "rendition_id": "r"}
        for s, (text, edited, stale) in zip(segments, what, strict=True)
    ]


def said_in(data: bytes, name: str) -> str:
    return files.part(data, "docProps/core.xml").decode() if name[2:] in ("docx", "pptx", "xlsx") else data.decode()


@pytest.mark.parametrize("name", ["a.txt", "a.md", "a.html", "a.srt", "a.vtt", "a.docx", "a.pptx", "a.xlsx"])
def test_c2_what_a_person_wrote_for_an_earlier_source_stays_and_is_named(api, run, name):
    data = small_files()[name]
    segments = segments_of(api, run, data, name)
    segments[0]["text"], segments[2]["text"] = "I deny it", "Not at all, never"
    old = lines_of(segments, ("Saya mengaku", True, True), ("RM500", False, False), ("Mesin lama", False, True))
    made, result = translated(api, run, data, name, segments=segments, translations=old)
    found = [t for t in texts(read(api, run, made, name)) if "translat" not in t]
    assert found[0].startswith("Saya mengaku") and "Mesin lama" not in said_in(made, name) and "NEVER" in found[2]
    assert warned(result)["corrections_outdated"] == {"count": 1, "lines": [1]} and "corrections_outdated" in serious(result)
    said = said_in(made, name)
    assert "earlier wording" in said if name[2:] in ("srt", "vtt") else "changed after a person corrected" in said


def test_c2_a_correction_of_the_present_source_is_no_reason_to_warn(api, run):
    data = small_files()["a.docx"]
    segments = segments_of(api, run, data, "a.docx")
    old = lines_of(segments, ("Saya", True, False), ("RM500", False, False), ("Tidak", False, False))
    _, result = translated(api, run, data, "a.docx", segments=segments, translations=old)
    assert "corrections_outdated" not in warned(result) and not serious(result)


@pytest.mark.parametrize("form", ["pdf", "docx", "txt"])
def test_c2_an_export_says_where_a_correction_was_replaced(api, run, form):
    made = translation()
    text = " ".join(shown(export(api, run, form, rendition={**made, "corrections_left": ["seg-1"]}), form).split())
    assert "replaces a correction" in text and "translated again by a machine" in text
    text = " ".join(shown(export(api, run, form, rendition={**made, "corrections_left": []}), form).split())
    assert "replaces a correction" not in text


# C-19: the notice in the file --------------------------------------------------------------------------------------------


def book_of(*cells: object) -> bytes:
    book = Workbook()
    for n, value in enumerate(cells, 1):
        book.active[f"A{n}"] = value
    book.save(out := io.BytesIO())
    return out.getvalue()


LONG_ONE = "-RM500.05 (RM1,000.00) *Tidak* " + "panjang " * 60 + "TAMAT"


@pytest.mark.parametrize("cells", [(500,), (500, "Bayaran")])
@pytest.mark.parametrize("words", ["-RM500.05", "(RM1,000.00)", "a_b *c* <d> & \"e\"", LONG_ONE])
@pytest.mark.parametrize("whole", [True, False])
def test_c19_a_correction_without_a_place_is_in_the_notice_as_it_was_written(api, run, cells, words, whole):
    data = book_of(*cells) if whole else bare(book_of(*cells))  # some programs write a file without any properties
    segments = segments_of(api, run, data, "a.xlsx")
    done = [{"segment_id": segments[0]["id"], "text": words, "edited": True, "stale": False}]
    made, result = translated(api, run, data, "a.xlsx", segments=segments, translations=done)
    book = load_workbook(io.BytesIO(made))
    assert book.active["A1"].value == 500 and result["not_written"] == [segments[0]["id"]]
    assert f"Sheet!A1 (“{words}”)" in (book.properties.description or "")
    assert warned(result)["corrections_not_written"] == {"count": 1, "lines": [1]}


@pytest.mark.parametrize("name", ["a.txt", "a.md", "a.html", "a.docx", "a.pptx", "a.xlsx"])
def test_c19_what_is_in_the_file_is_quoted_as_it_is(api, run, name):
    data = small_files()[name]
    segments = segments_of(api, run, data, name)
    done = [{"segment_id": segments[0]["id"], "text": "-RM500.05 (Tidak)", "edited": True, "stale": False}]
    made, _ = translated(api, run, data, name, segments=segments, translations=done)
    assert said_in(made, name).replace("\\", "").count("(“-RM500.05 (Tidak)”)") == 2


def bare(data: bytes) -> bytes:
    """A file as programs make it that write no properties."""
    import re
    import zipfile

    out = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(data)) as old, zipfile.ZipFile(out, "w") as new:
        for name in old.namelist():
            part = old.read(name)
            if name in ("_rels/.rels", "[Content_Types].xml"):
                part = re.sub(rb"<(Relationship|Override)\b[^>]*core[.]xml[^>]*/>", b"", part)
            if name != "docProps/core.xml":
                new.writestr(name, part)
    return out.getvalue()


# C-18: lines that were translated before ------------------------------------------------------------------------------


@pytest.mark.parametrize("name", ["a.txt", "a.docx"])
def test_c18_a_line_that_is_used_again_is_checked_as_well(api, run, name):
    data = small_files()[name]
    segments = segments_of(api, run, data, name)
    old = lines_of(segments, ("Saya", False, False), ("RM500", False, False), ("Tidak RM700", False, False))
    _, result = translated(api, run, data, name, segments=segments, translations=old)
    assert warned(result)["numbers_differ"] == {"count": 1, "lines": [3]} and "numbers_differ" in serious(result)
    old[2]["edited"] = True  # a person may write what a person wants to write
    _, result = translated(api, run, data, name, segments=segments, translations=old)
    assert "numbers_differ" not in warned(result)


# C-3: one record for a page ----------------------------------------------------------------------------------------------


def page_with(typed: list[str], pictures: int) -> bytes:
    data = [base64.b64encode(files.picture(f"GAMBAR {n}")).decode() for n in range(pictures)]
    return outside_pdf(
        "".join(f"<p>{line}</p>" for line in typed)
        + "".join(f"<img src='data:image/png;base64,{d}' style='width:120mm;display:block;margin:4mm'>" for d in data)
    )


@pytest.mark.parametrize("typed, drawn, left", [
    (["Bayaran RM500"], ["Bayaran RM500", "Bayaran RM500"], 1),
    (["Bayaran RM500", "Bayaran RM500"], ["Bayaran RM500", "Bayaran RM500"], 0),
    (["Bayaran RM500"], ["Bayaran RM500", "Bayaran RM500.00"], 1),
    (["Bayaran RM500"], ["Bayaran RM500", "Bayaran RM600"], 1),
    ([], ["Bayaran RM500", "Bayaran RM500"], 2),
])  # fmt: skip
def test_c3_a_line_of_the_page_answers_for_one_picture(api, run, typed, drawn, left):
    api.on["ocr"] = lambda data, n: blocks(drawn[n - 1])(data, n)
    found = texts(read(api, run, page_with([*typed, "Surat rasmi"], len(drawn)), "a.pdf"))
    assert len(found) == len(typed) + 1 + left, found


def test_c17_the_currency_of_the_next_amount_is_not_that_of_this_one():
    from echoes_worker.documents.layer import _agree, _Words
    from echoes_worker.documents.pipeline import _told

    model, copy = _Words(["Elaun RM 1,000.00 RM 1,080.00"], _told), _Words(["Elaun 1,000.00 RM 1,080.00"], _told)
    there, _ = _agree(model, copy)
    assert [model.told[p] == copy.told[q] for p, q in there.items()] == [True] * len(there)
    one, other = _Words(["Baki 500- MYR"], _told), _Words(["Baki 500 MYR-"], _told)
    assert len(_agree(one, other)[0]) == 3


# C-11: empty answers -----------------------------------------------------------------------------------------------------

LONG = [{"id": "db-0", "text": "Saya membayar RM500 kepada Ali pada hari Isnin. " * 4}]


@pytest.mark.parametrize("kind, key", [("summary", "points"), ("statement_draft", "blocks")])
def test_c11_questions_that_nobody_asked_for_are_no_answer(api, run, kind, key):
    context = {"language": "en", "style": "qa", "segments": LONG}
    api.on[kind] = lambda data, n: {key: [], "gaps": [{"question": "When?", "why": "Date missing"}]}
    assert run.fails(kind, context)["code"] == "model_empty"


# C-13: many threads ------------------------------------------------------------------------------------------------------


def test_c13_the_longest_wait_holds_for_all(monkeypatch):
    clock = Clock(monkeypatch, [(429, "120"), (429, "30"), (200, None)])

    def first(seconds: float) -> None:
        clock.api._sleep = clock.sleep
        clock.api._not_before = clock.now  # as if the second one had been on its way already
        clock.api._refused("model_busy", "Busy.", 120)
        clock.api._refused("model_busy", "Busy.", 30)
        clock.sleep(seconds)

    clock.api._sleep = first
    clock.api._call("POST", "/internal/job/generate", dict)
    assert clock.asked[1] >= 1120


@pytest.mark.parametrize("status", [429, 503, 500])
def test_c13_nobody_asks_again_once_the_attempt_is_over(monkeypatch, status):
    clock = Clock(monkeypatch, [(status, "3600"), (200, None)])
    for _ in range(2):
        with pytest.raises(JobError) as caught:
            clock.api._call("POST", "/internal/job/generate", dict)
        assert (caught.value.code, caught.value.retryable) == ("model_busy", True)
    assert len(clock.asked) == 1
    clock.api._call("POST", "/internal/job/fail", dict)  # what is no question to a model still goes out
    assert len(clock.asked) == 2


def test_c13_a_thread_that_waits_learns_that_the_attempt_is_over(monkeypatch):
    clock = Clock(monkeypatch, [(429, "100"), (200, None)])

    def sleep(seconds: float) -> None:
        clock.sleep(seconds)
        if clock.now > 1020 and not clock.api._given_up:
            with pytest.raises(JobError):
                clock.api._refused("model_busy", "Busy.", 3600)

    clock.api._sleep = sleep
    with pytest.raises(JobError):
        clock.api._call("POST", "/internal/job/generate", dict)
    assert len(clock.asked) == 1 and clock.now < 1030


def test_c13_a_running_question_is_not_waited_for():
    import httpx

    from echoes_worker import api

    gate, started = threading.Event(), threading.Event()

    def answer(request: httpx.Request) -> httpx.Response:
        started.set()
        gate.wait(20)
        return httpx.Response(200, json={"output": {}})

    http = httpx.Client(transport=httpx.MockTransport(answer), base_url="http://api")
    job = api.JobApi(SimpleNamespace(http=http, cfg=SimpleNamespace(retry_base_s=2.0)), "t", time.sleep, Path("/"))
    seen: list[JobError] = []

    def ask() -> None:
        try:
            job.generate("summary", {}, {})
        except JobError as error:
            seen.append(error)

    thread = threading.Thread(target=ask, daemon=True)
    thread.start()
    try:
        assert started.wait(10)
        with pytest.raises(JobError):
            job._refused("model_busy", "Busy.", 3600)
        thread.join(5)
        assert not thread.is_alive() and seen[0].code == "model_busy" and seen[0].retryable
    finally:
        gate.set()


# C-14: settings of a Markdown file ----------------------------------------------------------------------------------------


@pytest.mark.parametrize("top", [
    "title: Surat\nSaya tidak membayar", "title: Surat\n  Saya tidak membayar", "title: Surat\n- Saya tidak membayar",
    "# Saya tidak membayar\ntitle: Surat", "title: Surat\n] Saya tidak membayar", "title: Surat\n\n\tSaya tidak membayar",
])  # fmt: skip
def test_c14_one_line_that_is_no_setting_makes_all_of_them_words(api, run, top):
    data = f"---\n{top}\n---\n\nTerima kasih".encode()
    segments = segments_of(api, run, data, "a.md")
    assert "settings" not in [s["locator"] for s in segments]
    made, _ = translated(api, run, data, "a.md", segments=segments)
    assert "SAYA TIDAK MEMBAYAR" in made.decode().upper() and "Saya tidak membayar" not in made.decode()


def test_c14_settings_stay_settings(api, run):
    found = read(api, run, b"---\ntitle: Surat\n\ndate: 2026-12-01\n---\n\nTerima kasih", "a.md")["segments"]
    assert [s["locator"] for s in found] == ["settings", "p1"]


# C-15: one word that lasts too long --------------------------------------------------------------------------------------


@pytest.mark.parametrize("second", [False, True])
@pytest.mark.parametrize("count, length", [(1, 31_000), (2, 70_000), (3, 100_000), (1, 30_000), (60, 30_000), (4, 60_000)])
def test_c15_no_passage_is_longer_than_half_a_minute(count, length, second):
    from echoes_worker.speech import segments, words

    turn = {"text": " ".join(["வணக்கம்"] * count), "language": "ta", "start_ms": 0, "end_ms": length}
    heard = words.from_answer({"timing": "segment", "words": [turn], "model_call_id": "c"}, 0, 480_000)
    each, stretched = length // count, []
    made = segments._second_only(heard, "A", stretched) if second else segments.build(heard, np.zeros(20_000), None, stretched)
    assert sum(len(s["text"].split()) for s in made) == count
    assert max(s["end_ms"] - s["start_ms"] for s in made) <= 30_000
    assert all("no_timing" in s["flags"] for s in made)
    assert len(stretched) == (count if each > 30_000 else 0)
    if stretched:
        assert stretched[0][0] == 0 and abs(stretched[-1][1] - length) <= 1 and all(b - a > 30_000 for a, b in stretched)


def test_c15_one_long_word_among_exact_ones():
    from echoes_worker.speech import segments
    from echoes_worker.speech.words import Word

    stretched: list[list[int]] = []
    made = segments.build([Word("Ya", 0, 400, "A"), Word("saya", 500, 45_500, "A")], np.zeros(20_000), None, stretched)
    assert max(s["end_ms"] - s["start_ms"] for s in made) <= 30_000 and stretched == [[500, 45_500]]
    assert [(s["text"], "no_timing" in s["flags"]) for s in made] == [("Ya", False), ("saya", True)]


def test_c15_the_time_that_the_model_gave_is_reported(api, run):
    sound = np.random.default_rng(1).normal(0, 3000, 50 * 16_000).astype("<i2")
    api.on_transcribe = lambda meta, words, n: {
        "model_call_id": f"c{n}", "timing": "segment",
        "words": [{"text": "ஆம்", "speaker": "A", "language": "ta", "start_ms": 1000, "end_ms": 46_000}],
    }  # fmt: skip
    result = run("ingest_media", context(api, wav(sound)))
    assert result["segments"][0]["end_ms"] - result["segments"][0]["start_ms"] == 30_000
    assert warned(result)["words_stretched"] == {"ranges": [[1000, 46_000]]} and "words_stretched" in serious(result)


# C-16: forms on web pages -------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("body, found", [
    ("<p>Bayaran <input value='RM500' readonly></p>", ["Bayaran RM500"]),
    ("<p>Bayaran <input type=number value=500></p>", ["Bayaran 500"]),
    ("<form><label>Nama <input value='Siti'></label><label>Bayaran <input type=text value='RM500'></label></form>",
     ["Nama Siti", "Bayaran RM500"]),
    ("<table><tr><td>Nama</td><td><input value='Siti binti Ali' disabled></td></tr></table>", ["Nama", "Siti binti Ali"]),
    ("<input type=email value='siti@example.com'><p>Terima kasih</p>", ["siti@example.com", "Terima kasih"]),
    ("<p>Catatan</p><textarea>Tidak membayar RM500</textarea>", ["Catatan", "Tidak membayar RM500"]),
    ("<p>Negeri</p><select><option>Johor<option selected>Kedah</select>", ["Negeri", "Kedah"]),
    ("<p>Bank</p><select><option>Maybank<option>CIMB</select>", ["Bank", "Maybank"]),
    ("<p>Bank</p><select multiple><option>Maybank<option>CIMB</select>", ["Bank"]),
    ("<p>Jumlah</p><output>RM500</output>", ["Jumlah", "RM500"]),
    ("<p><input type=checkbox checked> Setuju <input type=checkbox> Tidak setuju</p>", ["☑ Setuju ☐ Tidak setuju"]),
    ("<p><input type=radio name=a> Ya <input type=radio name=a checked> Tidak</p>", ["☐ Ya ☑ Tidak"]),
    ("<label><input type=checkbox checked style='opacity:0'> Setuju</label>", ["☑ Setuju"]),
    ("<form><input name=q placeholder='Cari'><button>Cari</button></form><p>Salam</p>", ["Cari", "Salam"]),
    ("<p>Salam</p><input type=submit value=Hantar><input type=reset value=Padam>", ["Salam"]),
    ("<b>Baki <input value='-RM500'></b>", ["Baki -RM500"]),
])  # fmt: skip
def test_c16_what_somebody_filled_in_is_read(api, run, body, found):
    result = read(api, run, web(body), "a.html")
    # What a field shows is for the browser to decide, so a page with any control says that it has to be compared.
    assert texts(result) == found and serious(result) == {"looks_not_decided"}
    assert set(warned(result)) <= {"descriptions_not_read", "looks_not_decided"}


def test_c16_secrets_are_named_and_not_shown(api, run):
    page = "<p>PIN <input type=password value='rahsia99'></p><input type=hidden name=csrf value='tok3n'><input type=hidden name=b value=''>"
    result = read(api, run, web(page), "a.html")
    assert texts(result) == ["PIN ••••••••"] and warned(result)["fields_not_shown"] == {"count": 1}
    assert serious(result) == {"looks_not_decided"}
    assert "rahsia99" not in str(result) and "tok3n" not in str(result)


def test_c16_a_field_that_nobody_sees_is_hidden_text(api, run):
    result = read(api, run, web("<p>Baki <input value='RM9' style='display:none'> RM5</p>"), "a.html")
    assert [(s["text"], s["flags"]) for s in result["segments"]] == [("Baki RM5", ["compare_with_original"]), ("RM9", ["hidden_in_file", "compare_with_original"])]


def test_c16_a_translated_copy_keeps_the_fields(api, run):
    body = (
        "<p>Bayaran <input value='RM500' readonly> sahaja</p><form><label>Nama <input value='Siti'></label></form>"
        "<p><input type=checkbox checked> Setuju</p><input value='Tidak'><p>Terima <b>kasih</b></p>"
    )
    data = web(body)
    segments = segments_of(api, run, data, "a.html")
    made, result = translated(api, run, data, "a.html", segments=segments)
    text = made.decode()
    assert text.count("<input") == 4 and all(v in text for v in ('value="RM500"', 'value="Siti"', 'value="Tidak"', "checked"))
    assert "NAMA" in text and "SETUJU" in text and serious(result) == {"looks_not_decided"}, text
    again = texts(read(api, run, made, "a.html"))[1:]
    assert len(again) == len(segments) and "RM500" in again[0] and "Siti" in again[1] and "☑" in again[2]


# False alarms: ordinary papers through the whole job ----------------------------------------------------------------------

STATEMENT = """<h3>PENYATA AKAUN</h3><p>No. Akaun: 5642-1234-5678</p><table>
<tr><th>Tarikh</th><th>Butiran</th><th>Jumlah</th><th>Baki</th></tr>
<tr><td>03/12</td><td>PINDAHAN SEGERA</td><td>250.00-</td><td>12,095.60</td></tr>
<tr><td>05/12</td><td>GAJI ABC SDN BHD</td><td>4,800.00+</td><td>16,895.60</td></tr></table><p>Baki akhir RM16,895.60 CR</p>"""
PAYSLIP = """<p>Nama: Siti binti Ali, No. KP: 900101-14-5678</p><table><tr><td>Gaji Pokok</td><td>RM4,500.00</td></tr>
<tr><td>KWSP (11%)</td><td>RM495.00-</td></tr><tr><td>Gaji Bersih</td><td>RM4,005.00</td></tr></table>"""
REPORT = """<p>No. Repot: TRAVERS/012345/26</p><p>Pada 01/12/2026 jam lebih kurang 2230 hrs, saya memandu kereta WXY 1234.</p>
<p>Kerugian anggaran RM3,000.00. Telefon 012-345 6789.</p>"""
FORM = """<form><label>Nama <input value="Siti binti Ali"></label><label>Jumlah tuntutan <input value="RM1,250.00"></label>
<p><input type="checkbox" checked> Saya mengaku maklumat ini benar</p><p>Tarikh <input type="date" value="2026-12-01"></p>
<button>Hantar</button></form>"""


@pytest.mark.parametrize("paper", [STATEMENT, PAYSLIP, REPORT, FORM])
@pytest.mark.parametrize("name", ["a.html", "a.pdf"])
def test_ordinary_papers_are_read_and_translated_without_a_warning(api, run, paper, name):
    if name == "a.pdf" and paper is FORM:
        pytest.skip("a form on a web page")
    data = web(paper) if name == "a.html" else outside_pdf(paper)
    result = read(api, run, data, name)
    named = {"looks_not_decided"} if paper is FORM else set()  # a page with fields always says that it has to be compared
    assert set(warned(result)) == named and {f for s in result["segments"] for f in s["flags"]} == ({"compare_with_original"} if named else set())
    segments = segments_of(api, run, data, name)
    api.on["translate"] = lambda data, n: {"segments": [{"id": s["id"], "text": f"({s['text']})"} for s in data["segments"]]}
    assert serious(translated(api, run, data, name, segments=segments)[1]) == named


def test_an_ordinary_page_with_two_pictures_of_other_things(api, run):
    drawn = ["Resit bayaran RM250.00", "Resit bayaran RM4,800.00"]
    api.on["ocr"] = lambda data, n: blocks(drawn[n - 1])(data, n)
    result = read(api, run, page_with(["Dua resit dilampirkan."], 2), "a.pdf")
    assert texts(result) == ["Dua resit dilampirkan.", *drawn] and not any(s["flags"] for s in result["segments"])


def test_ordinary_front_matter_of_notes(api, run):
    text = "---\ntitle: Mesyuarat\ndate: 2026-12-01\ntags: [a, b]\nurl: https://example.com/a\n---\n\nHadir: 5 orang"
    assert [s["locator"] for s in read(api, run, text.encode(), "a.md")["segments"]] == ["settings", "p1"]


def test_ordinary_whatsapp_export(api, run):
    lines = ["[01/12/2026, 10:15:32 PG] Ali: saya dah transfer rm500", "[01/12/2026, 10:16:02 PG] Siti: ok, baki lagi RM1,500", "Jumpa 5-6 petang"]
    data = "\n\n".join(lines).encode()
    segments = segments_of(api, run, data, "a.txt")
    done = lines_of(segments, *((t, False, False) for t in (
        "[01/12/2026, 10:15:32 AM] Ali: I have transferred RM500", "[01/12/2026, 10:16:02 AM] Siti: ok, RM1,500.00 left", "Meet at 5 to 6 pm")))
    result = translated(api, run, data, "a.txt", segments=segments, translations=done, target_language="en")[1]
    assert not serious(result), result
