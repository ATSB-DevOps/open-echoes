"""Faults found by the fifth independent audit. Unless a test says otherwise, it failed before the fix."""

from __future__ import annotations

import io
import random
import re
from collections import Counter

import numpy as np
import pytest
from conftest import Voice
from docx import Document
from fake_api import unreadable
from files import W, replace
from openpyxl import Workbook
from test_audit import read, serious, warned
from test_audit2 import translated
from test_audit3 import shown
from test_audit4 import Model, disputed, spoken, two_people
from test_media_jobs import context
from test_render import export, text_of, usage_report

from echoes_worker.documents.layer import ONLY_LAYER
from echoes_worker.documents.layer import compare as compare_layer
from echoes_worker.documents.pipeline import _told
from echoes_worker.readings import differences
from echoes_worker.render.common import View, in_line
from echoes_worker.speech import compare, segments
from echoes_worker.speech.words import Word, units

# F1: a scanned table ------------------------------------------------------------------------------------------------


def page(lines: list[str], boxes: list[tuple[int, int]] | None = None) -> list[dict]:
    """Paragraphs of one page. boxes: column and row of each."""
    out = []
    for n, text in enumerate(lines):
        place = ""
        if boxes:
            left, top = 70 + 180 * boxes[n][0], 100 + 25 * boxes[n][1]
            place = f"@{left},{top + n % 3},{left + 90},{top + 13}"
        out.append({"text": text, "locator": f"page1/p{n + 1}{place}", "flags": []})
    return out


def lines_of(found: list[dict]) -> list[str]:
    """Each line as an export prints it. A mark of which nothing is known is a question mark."""
    out = []
    for segment in found:
        words = segment.get("words") or [{"t": segment["text"]}]
        text = " ".join(
            w["t"] + (f" [{w['alt']}]" if w.get("alt") is not None else " ?" if w.get("d") and not w.get("alt_span") else "")
            for w in words
        )
        out.append(("copier: " if ONLY_LAYER in segment["flags"] else "") + text)
    return out


TABLE = [("Sewa", "1,000.00"), ("Elaun", "1,000.00"), ("Bayaran", "3,250.00")]
MISREAD = ["1,080.00", "1,000.00", "3,250.06"]


@pytest.mark.parametrize("model", ["rows", "one block"])
def test_f1_a_table_read_by_columns_goes_into_its_rows_by_its_place(model):
    table, copy = [*TABLE, ("Tol", "4,500.00")], [*MISREAD, "4,500.00"]  # the last row shows that the rows are right
    rows = [f"{name} RM {amount}" for name, amount in table]
    layer = page([n for n, _ in table] + [f"RM {a}" for a in copy], [(c, r) for c in (0, 1) for r in range(4)])
    found = lines_of(compare_layer(page(rows if model == "rows" else [" ".join(rows)]), layer, _told))
    whole = ["Sewa RM 1,000.00 [1,080.00]", "Elaun RM 1,000.00", "Bayaran RM 3,250.00 [3,250.06]", "Tol RM 4,500.00"]
    assert found == (whole if model == "rows" else [" ".join(whole)])


def test_f1_without_places_a_table_is_matched_only_when_every_cell_fits():
    rows = page([f"{name} RM {amount}" for name, amount in TABLE])
    names = [name for name, _ in TABLE]
    found = lines_of(compare_layer(rows, page(names + [f"RM {a}" for a in MISREAD]), _told))
    assert found == ["Sewa RM 1,000.00 [1,080.00]", "Elaun RM 1,000.00", "Bayaran RM 3,250.00 [3,250.06]"]
    # One amount is missing: nobody can say which rows the other two belong to.
    found = lines_of(compare_layer(rows, page([*names, "RM 1,080.00", "RM 3,250.06"]), _told))
    assert not any("[" in line for line in found)
    assert {"1,080.00 ?", "3,250.06 ?"} <= {
        line.removeprefix("copier: ").removeprefix("RM ? ").removeprefix("RM ") for line in found
    }
    assert all("?" in line for line in found if "RM 3,250.00" in line)


NAMES = ["Gaji", "Elaun", "Tuntutan", "Bonus", "Sewa", "Bayaran"]


@pytest.mark.parametrize("order", ["rows", "cells", "columns", "columns in one line"])
def test_f1_no_amount_stands_beside_the_wrong_name(order):
    beside = total = 0
    for seed in range(400):
        source = random.Random(seed)
        some = [(source.choice(NAMES), f"{source.choice('1358')},{source.choice(['000', '500', '250'])}.00") for _ in range(6)]
        amounts = [amount for _, amount in some]
        for row in source.sample(range(6), source.choice([1, 2, 4])):
            at = source.choice([0, 2, 3, 4, 6, 7])
            digit = str((int(amounts[row][at]) + source.randrange(1, 9)) % 10)
            amounts[row] = amounts[row][:at] + digit + amounts[row][at + 1 :]
        names = [name for name, _ in some]
        layer = {
            "rows": [f"{n} RM {a}" for n, a in zip(names, amounts, strict=True)],
            "cells": [x for n, a in zip(names, amounts, strict=True) for x in (n, f"RM {a}")],
            "columns": [*names, *(f"RM {a}" for a in amounts)],
            "columns in one line": [" ".join(names), " ".join(f"RM {a}" for a in amounts)],
        }[order]
        found = compare_layer(page([f"{n} RM {a}" for n, a in some]), page(layer), _told)
        assert not any(unreadable(s.get("words") or []) for s in found)
        rows = [s for s in found if ONLY_LAYER not in s["flags"]]
        alone = " ".join(s["text"] for s in found if ONLY_LAYER in s["flags"])
        for row, segment in enumerate(rows):
            for word in segment.get("words") or []:
                numbers = [w for w in (word.get("alt") or "").split() if w[0].isdigit()]
                assert numbers in ([], [amounts[row]]), (seed, order)
                beside += bool(numbers)
            if amounts[row] != some[row][1]:
                total += 1
                marked = [w for w in segment.get("words") or [] if w.get("d")]
                assert marked, (seed, order, "no mark on the misread amount")
                nothing = [w for w in marked if w.get("alt") == "" and w["t"][0].isdigit()]
                assert not (nothing and amounts[row] in alone), (seed, order, "says that the copier has nothing")
    assert beside >= {"rows": 0.95, "cells": 0.95, "columns": 0.9, "columns in one line": 0}[order] * total


@pytest.mark.parametrize("places", [True, False])
@pytest.mark.parametrize("gone", [1, 2])
def test_f1_a_cell_left_out_does_not_move_the_other_amount(places, gone):
    """Two amounts in a row, of which the copier has one, misread: it can be either of them."""
    rows = [
        ["Gaji", "RM 1,000.00", "RM 3,500.00"],
        ["Elaun", "RM 1,500.00", "RM 8,500.00"],
        ["Sewa", "RM 5,000.00", "RM 3,250.00"],
    ]
    copy = [list(row) for row in rows]
    copy[0][1] = "RM 1,080.00"
    copy[1][3 - gone] = {1: "RM 8,600.00", 2: "RM 1,500.20"}[gone]
    cells = [(text, (c, r)) for r, row in enumerate(copy) for c, text in enumerate(row) if (r, c) != (1, gone)]
    layer = page([text for text, _ in cells], [at for _, at in cells] if places else None)
    found = lines_of(compare_layer(page([" ".join(row) for row in rows]), layer, _told))
    alone = copy[1][3 - gone]
    if places:  # its words stand for the whole stretch, in their row, and nothing says that it has no such amount
        assert found[1] == f"Elaun RM [{alone}] 1,500.00 RM 8,500.00" and len(found) == 3
        assert found[0] == "Gaji RM 1,000.00 [1,080.00] RM 3,500.00" and found[2] == "Sewa RM 5,000.00 RM 3,250.00"
    else:  # cells without a name in their line and without a place: nobody can say which row they are in
        assert not any("[" in line for line in found[1:])
        assert "1,500.00 ?" in found[1] and "8,500.00 ?" in found[1] and any(alone.split()[1] in line for line in found[2:])


def test_f1_misread_words_on_both_sides_of_a_line_break():
    model = page(["Saya membayar Encik 12 5123-4567-8901 terima kasih banyak"])
    layer = page(["Saya membayar Encik 14", "5123-4567-8601 terima kasih banyak"])
    assert lines_of(compare_layer(model, layer, _told)) == [
        "Saya membayar Encik 12 [14 5123-4567-8601] 5123-4567-8901 terima kasih banyak"
    ]


def test_f1_a_stamp_is_no_reading_of_the_words_beside_it():
    model = page(["Jumlah bayaran RM 500.00 sahaja", "Disahkan oleh Farid"])
    layer = page(["Jumlah bayaran RM", "SULIT", "sahaja", "Disahkan oleh Farid"])
    found = lines_of(compare_layer(model, layer, _told))
    assert found == ["Jumlah bayaran RM 500.00 ? sahaja", "copier: SULIT ?", "Disahkan oleh Farid"]


# F2: in whose mouth -------------------------------------------------------------------------------------------------

OFFICER, WITNESS = "Speaker 1", "Speaker 2"


def talk(*turns: tuple[str | None, str, int]) -> list[Word]:
    """(speaker, words, pause before them in ms)"""
    out, at = [], 0
    for who, text, pause in turns:
        at += pause
        for word in text.split():
            out.append(Word(word, at, at + 300, who))
            at += 400
    return out


def heard(first: list[Word], second: list[Word]) -> list[str]:
    compare.mark(first, second)
    found = sorted(segments.build(first, np.zeros(10)), key=lambda s: s["start_ms"])
    assert not any(unreadable(s["words"]) for s in found)
    view = View({"locale": "en", "segments": found, "item": {"kind": "audio"}})
    return [f"{view.name(s['speaker']) or 'nobody'}: {in_line(view, s)}" for s in found]


@pytest.mark.parametrize("labels", [(OFFICER, WITNESS), ("b", "a")])
def test_f2_the_last_word_of_an_answer_stays_with_the_witness(labels):
    officer, witness = labels
    first = talk((WITNESS, "Saya tandatangan dokumen itu", 0), (OFFICER, "Baik kita teruskan", 1500))
    second = talk((witness, "Saya tandatangan dokumen itu tidak", 0), (officer, "Baik kita teruskan", 1100))
    assert heard(first, second) == [
        "Speaker 2: Saya tandatangan dokumen itu [second model: itu tidak]",
        "Speaker 1: Baik kita teruskan",
    ]


def test_f2_both_sides_of_a_change_of_speaker():
    officer, witness = OFFICER, WITNESS
    first = talk((OFFICER, "Adakah awak terima wang itu", 0), (WITNESS, "saya pergi ke bank", 2400))
    second = talk((officer, "Adakah awak terima wang itu semalam", 0), (witness, "Tidak saya pergi ke bank", 1600))
    assert heard(first, second) == [
        "Speaker 1: Adakah awak terima wang itu [second model: itu semalam]",
        "Speaker 2: saya [second model: Tidak saya] pergi ke bank",
    ]


def test_f2_a_replaced_word_and_more_at_a_change_of_speaker():
    first = talk((OFFICER, "Siapa beri arahan ini", 0), (WITNESS, "sana pergi ke bank", 800))
    second = talk(("a", "Siapa beri arahan itu semalam", 0), ("b", "saya pergi ke bank", 400))
    assert heard(first, second) == [
        "Speaker 1: Siapa beri arahan ini [second model: itu semalam]",
        "Speaker 2: sana [second model: saya] pergi ke bank",
    ]


@pytest.mark.parametrize("label", ["b", None])
def test_f2_an_answer_that_only_the_second_model_heard_is_nobodys(label):
    officer = label and "a"
    first = talk((OFFICER, "Siapa yang beri arahan itu", 0), (OFFICER, "Soalan seterusnya", 4500))
    answer = "Pengarah yang suruh saya bayar tunai"
    second = talk((officer, "Siapa yang beri arahan itu", 0), (label, answer, 600), (officer, "Soalan seterusnya", 1500))
    whole = [
        "Speaker 1: Siapa yang beri arahan itu",
        f"nobody: {answer}",
        "Speaker 1: Soalan seterusnya",
    ]
    assert heard(first, second) == whole


@pytest.mark.parametrize("form", ["txt", "pdf", "docx", "srt", "vtt"])
def test_f2_an_export_says_that_nobody_knows_who_spoke(api, run, form):
    segments = disputed(api)
    segments[1] = {**segments[1], "speaker": None, "flags": ["disagreement", "second_model_only"]}
    assert "Speaker not known" in shown(export(api, run, form, segments=segments), form)


def test_f2_a_short_answer_goes_to_the_person_whose_label_is_known():
    talked = (WITNESS, "Saya tidak tahu apa apa", 0), (OFFICER, "Siapa yang beri arahan itu", 800)
    first = talk(*talked, (OFFICER, "Soalan seterusnya", 3000))
    second = talk(("b", talked[0][1], 0), ("a", talked[1][1], 800), ("b", "Tidak", 900), ("a", "Soalan seterusnya", 1200))
    assert heard(first, second)[2] == "Speaker 2: Tidak"


def test_f2_nothing_gets_lost_and_nothing_goes_to_a_known_other_person():
    """Two people, many turns: every word the second model heard is there once, and beside words of the one who said it."""
    for seed in range(300):
        source = random.Random(seed)
        turns = [
            (who, [f"{who[-1]}w{turn}x{n}" for n in range(source.choice([1, 3, 8]))], source.choice([100, 600, 1500, 3000]))
            for turn, who in enumerate(source.choices([OFFICER, WITNESS], k=12))
        ]
        second = talk(*((who, " ".join(words), pause) for who, words, pause in turns))
        first = [Word(w.text, w.start_ms, w.end_ms, w.speaker) for w in second if source.random() > 0.15]
        if not first:
            continue
        compare.mark(first, second)
        found = segments.build(first, np.zeros(10))
        taken = Counter()
        for segment in found:
            alts = [w["alt"] if w.get("alt") is not None else "" if w.get("alt_span") else w["t"] for w in segment["words"]]
            said = " ".join(alts).split()
            taken.update(said)
            for word in said:
                assert segment["speaker"] in (None, f"Speaker {word[0]}"), (seed, word)
        assert taken == Counter(w.text for w in second), seed


def test_f2_in_a_recording_the_missed_answer_has_the_name_the_transcript_uses(api, run):
    voice = two_people(60)
    model = Model(api, voice)
    first = model.answer
    turns: list[list[str]] = []
    for text, _, who in model.said:
        if not turns or turns[-1][0] != who:
            turns.append([who])
        turns[-1].append(text)
    gone = turns[5][1:]

    def answer(meta, words, count):
        out = first(meta, words, count)
        if meta["pass"] != "second":
            out["words"] = [w for w in out["words"] if w["text"] not in gone]
        return out

    api.on_transcribe = answer
    result = run("ingest_media", context(api, voice.wav(), second_opinion=True))
    (alone,) = [s for s in result["segments"] if "second_model_only" in s["flags"]]
    assert alone["text"] == " ".join(gone)
    others = {s["speaker"] for s in result["segments"] if s["text"].split()[0] in turns[3][1:]}
    assert others == {alone["speaker"]}
    assert not any(w.get("alt") for w in spoken(result))


# F3: where the words in dispute begin -------------------------------------------------------------------------------


@pytest.mark.parametrize("form", ["txt", "srt", "vtt"])
def test_f3_plain_text_shows_where_a_run_begins(api, run, form):
    text = shown(export(api, run, form, segments=disputed(api)), form)
    line = " ".join(re.sub(r"(?m)^(\d+$|[\d:,.]+ -->.*$)|<v [^>]*>", "", text).split())
    # One word needs no sign, because the bracket stands right behind it.
    assert "Dia membayar ‹RM 8,000.00› [second model: RM 3,000.00] sahaja [copier text: nothing here] kepada Lim [" in line
    if form != "srt":  # which has no place for a legend
        assert "‹…›: The words between these signs belong together." in line


@pytest.mark.parametrize("form", ["pdf", "docx"])
def test_f3_where_words_are_underlined_no_signs_are_needed(api, run, form):
    """A guard: this was right before."""
    assert "‹" not in shown(export(api, run, form, segments=disputed(api)), form)


# F4: hidden sheets --------------------------------------------------------------------------------------------------


def hiding(name: str) -> bytes:
    book = Workbook()
    book.active.title = "Ringkasan"  # empty: not in an export, so that nobody can count to the third
    book.create_sheet("Data")["A1"] = "isi biasa"
    secret = book.create_sheet(name)
    secret["A1"], secret.sheet_state = "isi sulit", "hidden"
    last = book.create_sheet("Lampiran")
    last["A1"], last["A2"] = "isi lampiran", "baris sulit"
    last.row_dimensions[2].hidden = True
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


@pytest.mark.parametrize("form", ["txt", "pdf", "docx"])
def test_f4_a_hidden_sheet_is_named(api, run, form):
    result = read(api, run, hiding("Bayaran sulit"), "a.xlsx")
    assert warned(result)["hidden_content"] == {"places": ["sheet3", "sheet4/rows2"]}  # the API takes no names
    rows = [{**s, "id": f"s{n}", "idx": n, "revision": 1, "edited": False} for n, s in enumerate(result["segments"])]
    text = " ".join(
        shown(
            export(api, run, form, segments=rows, warnings=result["warnings"], item={"kind": "document", "title": "Fail"}), form
        ).split()
    )
    assert "sheet 3 (“Bayaran sulit”); sheet 4 (“Lampiran”), rows 2" in text
    assert text.count("[hidden in the file]") == 2 if form != "pdf" else text.count("hidden in the file") == 3
    flags = {s["text"]: s["flags"] for s in result["segments"]}
    assert flags == {"isi biasa": [], "isi sulit": ["hidden_in_file"], "isi lampiran": [], "baris sulit": ["hidden_in_file"]}


def test_f4_the_name_of_a_sheet_is_untrusted(api, run):
    name = "<b>x</b>" + chr(0x202E) + "tidak ada " + "a" * 60
    segment = {"id": "a", "idx": 0, "text": "rahsia", "locator": f"{name}!A1", "flags": ["hidden_in_file"], "revision": 1}
    notice = {"code": "hidden_content", "serious": True, "params": {"places": ["sheet2"]}}
    text = shown(
        export(api, run, "pdf", segments=[segment], warnings=[notice], item={"kind": "document", "title": "Fail"}), "pdf"
    )
    line = " ".join(text.split())
    line = line[line.index("sheet 2") : line.index("Whoever opens")]
    assert "<b>x</b>" in line and "…”" in line and chr(0x202E) not in line and len(line) < 70
    # When names and numbers do not match one to one, no name is guessed.
    notice["params"]["places"] = ["sheet2", "sheet5"]
    text = shown(
        export(api, run, "txt", segments=[segment], warnings=[notice], item={"kind": "document", "title": "Fail"}), "txt"
    )
    assert "sheet 2; sheet 5." in text


# L7: signs in numbers -----------------------------------------------------------------------------------------------


@pytest.mark.parametrize(
    "a, b",
    [("8.000", "8,000"), ("1.234.567", "1,234,567"), ("12:03", "12.03"), ("12-03", "1203"), ("-500", "500"), ("RM-500", "RM500"),
     ("5%", "5"), ("$500", "€500"), (".50", "50"), ("RM.50", "RM50"), ("0,125", "125"), ("8,00", "8.00"), ("12 3", "123")],
)  # fmt: skip
def test_l7_what_can_change_a_number_is_marked(a, b):
    for one, other in ((a, b), (b, a)):
        words = f"dia bayar {one} pada hari itu"
        (run,) = differences(words.split(), f"dia bayar {other} pada hari itu".split())
        assert run.alt == other
        layer = compare_layer(page([words]), page([f"dia bayar {other} pada hari itu"]), _told)
        assert lines_of(layer) == [f"dia bayar {one.split()[0]} [{other}]{one[len(one.split()[0]) :]} pada hari itu"]


@pytest.mark.parametrize("a, b", [("1.50", "150"), ("8.5", "85"), ("12.03", "1203"), ("12/3", "123"), ("0.80", "80")])
def test_l7_what_was_marked_already(a, b):
    """A guard: these did not pass unmarked before either."""
    assert units(a) != units(b) and _told(a) != _told(b)


@pytest.mark.parametrize(
    "a, b",
    [("8,000", "8000"), ("RM8,000", "RM 8,000"), ("RM8,000.00", "RM 8000.00"), ("3,250,000", "3250000"), ("8’000", "8,000"),
     ("8,000),", "8000"), ("50%", "50 %"), ("RM5,000-RM6,000", "RM5000-RM6000")],
)  # fmt: skip
def test_l7_pure_style_is_not_marked(a, b):
    for one, other in ((a, b), (b, a)):
        first, second = f"dia bayar {one} pada hari itu", f"dia bayar {other} pada hari itu"
        assert differences(first.split(), second.split()) == []
        assert lines_of(compare_layer(page([first]), page([second]), _told)) == [first]


def test_l7_a_currency_sign_apart_from_its_number():
    """The whole sum is the other reading, whichever model sets the space."""
    for one, other in (("RM 8,000", "RM3,000"), ("RM8,000", "RM 3,000")):
        (run,) = differences(f"bayar {one} tunai".split(), f"bayar {other} tunai".split())
        assert run.alt == other and run.last - run.first == len(one.split())


# L2: words that came out of faint sound -----------------------------------------------------------------------------


@pytest.mark.parametrize("second", [False, True])
def test_l2_words_heard_only_alone_stay_a_serious_warning(api, run, second):
    voice = Voice(1, glide=True).pause(0.5)
    who = 0
    while voice.seconds < 150:
        faint = 60 < voice.seconds < 90
        voice.sentence(who, **({"gain": 0.024} if faint else {})).pause(0.6)
        who = 1 - who
    model = Model(api, voice)
    first = model.answer
    for longest, code in ((60_000, "faint_words_unsure"), (90_000, None), (0, "speech_without_words")):

        def answer(meta, words, count, longest=longest):
            out = first(meta, words, count)
            if meta["duration_ms"] > longest:
                out["words"] = [w for w in out["words"] if not 60_000 < meta["start_ms"] + w["start_ms"] < 90_000]
            return out

        api.on_transcribe = answer
        result = run("ingest_media", context(api, voice.wav(), second_opinion=second))
        assert serious(result) == ({code} if code else set())
        if code == "faint_words_unsure":
            ((start, end),) = warned(result)[code]["ranges"]
            assert 58_000 < start < 63_000 and 86_000 < end < 92_000


def test_l2_the_warning_has_words(api, run):
    warnings = [{"code": "faint_words_unsure", "serious": True, "params": {"ranges": [[60_000, 90_000]]}}]
    text = " ".join(shown(export(api, run, "txt", warnings=warnings), "txt").split())
    assert re.search(r"Faint sound at: [\d:]*1:00–[\d:]*1:30\.", text) and "can make up words" in text
    assert "mereka-reka" in shown(export(api, run, "txt", warnings=warnings, locale="ms"), "txt")


# L1: cells ----------------------------------------------------------------------------------------------------------


def cells(*rows: list[tuple[str, str]]) -> bytes:
    """Rows of (mark on the cell, text)."""
    body = ""
    for row in rows:
        body += "<w:tr>"
        for mark, text in row:
            sign = f'<w:{mark} w:id="7" w:author="F"/>' if mark else ""
            body += f"<w:tc><w:tcPr>{sign}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p><w:p/></w:tc>"
        body += "</w:tr>"
    out = io.BytesIO()
    Document().save(out)
    whole = f'<?xml version="1.0"?><w:document xmlns:w="{W}"><w:body><w:tbl>{body}</w:tbl><w:p/></w:body></w:document>'
    return replace(out.getvalue(), {"word/document.xml": whole.encode()})


TABLE_CELLS = cells([("", "Pendahuluan"), ("cellDel", "RM 300.00")], [("", "Sewa"), ("cellIns", "RM 750.00")])


def test_l1_a_cell_put_in_or_taken_out_is_marked(api, run):
    result = read(api, run, TABLE_CELLS, "a.docx")
    name, gone, rent, new = result["segments"]
    assert not name.get("words") and not rent.get("words") and warned(result)["tracked_changes"] == {"count": 2}
    assert [(w["t"], w["alt"], w["alt_from"], w["d"]) for w in gone["words"]] == [("[…]", "RM 300.00", "tracked_change", True)]
    assert new["text"] == "RM 750.00" and [w.get("alt") for w in new["words"]] == ["", None] and "disagreement" in new["flags"]


def test_l1_the_deleted_cell_stays_in_a_translated_file(api, run):
    data, _ = translated(api, run, TABLE_CELLS, "a.docx")
    said = [cell.text for row in Document(io.BytesIO(data)).tables[0].rows for cell in row.cells]
    assert "[…]" not in " ".join(said) and any("300.00" in text for text in said)


# L4: the limit of a report ------------------------------------------------------------------------------------------


def test_l4_the_first_page_says_which_tables_are_cut(api, run):
    report = usage_report("pdf")
    first = report["report"]["sections"][0]
    row = {"d": "Jabatan", "n": 1, "t": 1000, "p": 0.5, "l": None}
    whole = {**first, "title": "Penuh", "rows": [row] * 2990}
    report["report"]["sections"] = [whole, {**first, "title": "Kegagalan <1>", "rows": [row] * 40}]
    import pypdfium2

    result = run("report", report)
    pages = [" ".join(p.get_textpage().get_text_range().split()) for p in pypdfium2.PdfDocument(api.blobs[result["blob_id"]])]
    assert "This PDF does not show all rows. Rows are left out in: Kegagalan <1>. The Excel file" in pages[0]
    report["report"]["sections"][0]["rows"] = [row] * 3
    text = " ".join(text_of(api.blobs[run("report", report)["blob_id"]]).split())
    assert "does not show all rows" not in text
