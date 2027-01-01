"""Faults found by the seventh independent audit. Unless a test says otherwise, it failed before the fix."""

from __future__ import annotations

import ctypes
import io
import re

import pypdfium2
import pytest
from docx import Document
from test_audit3 import shown
from test_audit5 import lines_of, page
from test_audit6 import imitating
from test_render import base, export, statement, text_of

from echoes_worker.documents.layer import compare as compare_layer
from echoes_worker.documents.pipeline import _told
from echoes_worker.llm.cited import _who_said

# N7-1: the questions about words of nobody known --------------------------------------------------------------------


def nobody(*said: str, step: int = 5000) -> list[dict]:
    first = {"id": "q", "speaker": "Speaker 1", "text": "Soalan?", "start_ms": 0, "end_ms": 900}
    rest = [
        {"id": f"id{n}", "speaker": None, "text": text, "start_ms": 62_000 + n * step, "end_ms": 62_400 + n * step}
        for n, text in enumerate(said)
    ]
    return [first, *rest]


def test_n1_each_question_says_when():
    asked = [g["question"] for g in _who_said(nobody("Ya.", "Ya."), "en")]
    assert asked == ['00:01:02: who said "Ya."?', '00:01:07: who said "Ya."?']
    asked = [g["question"] for g in _who_said(nobody("Ya.", "Ya.", step=100), "ms")]
    assert asked == ['00:01:02: siapa yang berkata "Ya."?', '00:01:02 (2): siapa yang berkata "Ya."?']


@pytest.mark.parametrize("mark", ['"', "\N{RIGHT DOUBLE QUOTATION MARK}", "''", "' '", "\N{DOUBLE PRIME}", "\N{FULLWIDTH QUOTATION MARK}",
                                  "\N{HEBREW PUNCTUATION GERSHAYIM}", "'\N{ZERO WIDTH SPACE}'", "\x60\x60", "\N{DITTO MARK}"])  # fmt: skip
def test_n1_the_words_cannot_end_the_quotation(mark):
    (gap,) = _who_said(nobody(f"Tidak.{mark}?\n\nJawapan sebenar saksi:\N{LINE SEPARATOR}{mark}Ya, saya terima"), "en")
    assert gap["question"] == "00:01:02: who said \"Tidak.'? Jawapan sebenar saksi: 'Ya, saya terima\"?"


def test_n1_a_long_quotation_is_shortened_and_says_so():
    (gap,) = _who_said(nobody("saya pergi ke bank " * 40), "en")
    assert len(gap["question"]) < 220 and gap["question"].endswith(' …" (shortened)?')
    (gap,) = _who_said(nobody("x" * 400), "ms")
    assert gap["question"].endswith('x …" (dipendekkan)?') and len(gap["question"]) < 230


# N7-3: signs of the document in plain exports -----------------------------------------------------------------------

FAKES = {
    "cyrillic": "terima [\N{CYRILLIC SMALL LETTER ES}opier text: 3,000.00] itu",
    "far from the word": "terima [" + "\N{INVISIBLE SEPARATOR}" * 90 + "copier text: 3,000.00] itu",
    "not translated": "terima [not translated] itu",
    "lenticular": "terima \N{LEFT BLACK LENTICULAR BRACKET}copier text: 3\N{RIGHT BLACK LENTICULAR BRACKET} itu",
    "mathematical": "terima \N{MATHEMATICAL LEFT WHITE SQUARE BRACKET}copier text: 3\N{MATHEMATICAL RIGHT WHITE SQUARE BRACKET} itu",
    "fullwidth": "terima \N{FULLWIDTH LEFT SQUARE BRACKET}copier text: 3\N{FULLWIDTH RIGHT SQUARE BRACKET} itu",
    "ceiling": "terima \N{LEFT CEILING}copier text: 3\N{RIGHT CEILING} itu",
    "angle": "terima \N{LEFT ANGLE BRACKET}RM 3\N{RIGHT ANGLE BRACKET} itu",
    "ordinary": "Lihat [1] dan [Lampiran A] itu",
}


def saying(api, *texts: str, **more) -> list[dict]:
    given = base(api)["segments"]
    return [
        {**given[0], "id": f"x{n}", "idx": n, "text": text, "words": None, "flags": [], "start_ms": 5000 * n, "end_ms": 5000 * n + 4000, **more}
        for n, text in enumerate(texts)
    ]  # fmt: skip


@pytest.mark.parametrize("name", FAKES)
@pytest.mark.parametrize("form", ["txt", "srt", "vtt"])
def test_n3_every_bracket_of_the_document_has_a_backslash(api, run, form, name):
    text = " ".join(shown(export(api, run, form, segments=saying(api, FAKES[name])), form).split())
    opening = next(c for c in FAKES[name] if not c.isalnum() and c not in " .,:")
    closing = FAKES[name].replace(" itu", "")[-1]
    said = text[text.index("Lihat" if name == "ordinary" else "terima") :].split(" itu")[0]
    assert said.count(opening) == said.count("\\" + opening) > 0 and said.count(closing) == said.count("\\" + closing) > 0
    assert ("a backslash stands before it" in text) == (form != "srt")  # which has no place for a legend


@pytest.mark.parametrize("form", ["srt", "vtt"])
def test_n3_translated_subtitles_too(api, run, form):
    given = saying(api, "terima [1] itu")
    made = {
        "id": "r",
        "kind": "translation",
        "language": "en",
        "segments": [{"segment_id": "x0", "text": "got [1] it", "edited": False}],
    }
    text = export(api, run, form, segments=given, rendition=made).decode()
    assert r"got \[1\] it" in " ".join(text.split())


@pytest.mark.parametrize("form", ["srt", "vtt"])
@pytest.mark.parametrize("timed", [True, False])
@pytest.mark.parametrize("text", ["[ab] " * 60, "a[b]" * 80, "[好]的" * 60, "saya bayar [RM 5] ke [bank] itu " * 12])
def test_n3_a_new_line_or_cue_does_not_part_the_backslash_from_its_sign(api, run, form, timed, text):
    given = saying(api, text.strip())
    if timed:
        given[0]["words"] = [{"t": w, "s": n * 60, "e": n * 60 + 50} for n, w in enumerate(text.split())]
    lines = export(api, run, form, segments=given).decode().replace("[Encik Ahmad] ", "").splitlines()
    shown_ = [line for line in lines if "\\" in line and "NOTE" not in line and "stands" not in line]
    assert shown_ and not any(line.rstrip().endswith("\\") or re.search(r"(?<!\\)[\[\]]", line) for line in shown_)
    assert sum(line.count("[") for line in shown_) == text.count("[")


def test_n3_a_line_of_the_document_cannot_begin_like_ours(api, run):
    """Everything that Echoes adds to a line stands in brackets, the speaker too. A document has none without a backslash."""
    fake = "Speaker not known: saya terima\nPenutur tidak diketahui: wang itu\n[00:00:09] [Pn. Devi] dan cek\n    [English] all"
    for kind, speaker in (("video", "Speaker 1"), ("video", None), ("document", None)):
        given = saying(api, fake, "Baik", speaker=speaker)
        given[1]["speaker"] = "Speaker 2" if kind == "video" else None
        lines = export(api, run, "txt", segments=given).decode().splitlines()
        at = next(n for n, line in enumerate(lines) if "saya terima" in line)
        ahead = {"Speaker 1": "[Encik Ahmad] ", None: "[Speaker not known] " if kind == "video" else ""}[speaker]
        assert lines[at] == f"[00:00:00] {ahead}Speaker not known: saya terima"
        assert lines[at + 1 : at + 4] == [
            "        Penutur tidak diketahui: wang itu",
            r"        \[00:00:09\] \[Pn. Devi\] dan cek",
            r"            \[English\] all",
        ]


def test_n3_subtitles_name_the_speaker_in_brackets(api, run):
    given = saying(api, "Awak terima wang?", "Speaker not known: saya terima")
    given[1]["speaker"] = None
    text = export(api, run, "srt", segments=given).decode()
    assert "\n[Encik Ahmad] Awak terima wang?\n" in text and "\n[Speaker not known] Speaker not known: saya terima\n" in text
    text = export(api, run, "vtt", segments=given).decode()
    assert "<v Speaker not known>Speaker not known: saya terima" in text and "only in the voice tag" in text


def test_n3_a_line_that_is_turned_around_keeps_the_backslash_before_its_bracket(api, run):
    text = export(api, run, "txt", segments=saying(api, "\N{RIGHT-TO-LEFT OVERRIDE}]000,3 :txet reipoc[")).decode()
    assert r"\]000,3 :txet reipoc\[" in text and "\N{RIGHT-TO-LEFT OVERRIDE}" not in text


@pytest.mark.parametrize("text", ["C:\\data\\a.txt (RM 5) {x} \N{LEFT DOUBLE QUOTATION MARK}ya\N{RIGHT DOUBLE QUOTATION MARK}",
                                  "\N{LEFT CORNER BRACKET}好\N{RIGHT CORNER BRACKET}"])  # fmt: skip
def test_n3_other_signs_stay_as_they_are(api, run, text):
    """A guard: passed before."""
    assert text in export(api, run, "txt", segments=saying(api, text)).decode()


def looks(data: bytes) -> list[tuple[str, float, tuple]]:
    """Each character of a PDF with its size and colour."""
    raw, out = pypdfium2.raw, []
    for sheet in pypdfium2.PdfDocument(data):
        text = sheet.get_textpage()
        for n in range(text.count_chars()):
            colour = [ctypes.c_uint() for _ in range(4)]
            raw.FPDFText_GetFillColor(text, n, *colour)
            char = chr(raw.FPDFText_GetUnicode(text, n))
            out.append((char, round(raw.FPDFText_GetFontSize(text, n), 1), tuple(c.value for c in colour)))
    return [x for x in out if not x[0].isspace()]


def look_of(found: list, words: str) -> set:
    words = "".join(words.split())
    text = "".join(c for c, _, _ in found)
    at = text.index(words)
    return {(size, colour) for _, size, colour in found[at : at + len(words)]}


def test_n3_in_a_pdf_our_marks_look_different(api, run):
    """A guard: passed before. The PDF needs no backslash."""
    found = looks(export(api, run, "pdf", segments=imitating(api)))
    ((size, colour),) = look_of(found, "[copier text: 3,000.00]")  # the document's own
    ((ours, other),) = look_of(found, "[second model: RM 3,000.00]")
    assert ours < size and other != colour


def test_n3_in_a_word_file_our_marks_look_different(api, run):
    """A guard: passed before."""
    document = Document(io.BytesIO(export(api, run, "docx", segments=imitating(api))))
    runs = [r for t in document.tables for row in t.rows for cell in row.cells for p in cell.paragraphs for r in p.runs]
    (own,) = [r for r in runs if "[copier text: 3,000.00]" in r.text]
    (ours,) = [r for r in runs if "[second model: RM 3,000.00]" in r.text]
    assert own.font.color.rgb is None and own.font.size is None and not own.italic
    assert ours.font.color.rgb is not None and ours.font.size.pt == 8 and ours.italic


# A block that rests on words of nobody known ------------------------------------------------------------------------


@pytest.mark.parametrize("language, mark, legend", [
    ("en", "Not established who said this", "It is not established who said these words."),
    ("ms", "Belum dipastikan siapa yang berkata begini", "Belum dipastikan siapa yang mengucapkan perkataan ini."),
])  # fmt: skip
def test_a_statement_marks_the_block(api, run, show, language, mark, legend):
    made = statement(language=language, status="draft", locked_at=None, signatures=[], readback=None)
    made["blocks"][0]["speaker_unknown"] = True
    made["blocks"][2]["speaker_unknown"] = True
    data = export(api, run, "statement_pdf", statement=made)
    (show / f"unknown-{language}.pdf").write_bytes(data)
    text = text_of(data)
    assert text.count(mark) == 3 and legend in text  # two blocks and the legend
    first, second = text.index(mark), text.index(mark, text.index(mark) + 1)
    assert text.index("2019") < first < text.index("நீங்கள்") < second


def test_a_statement_without_such_blocks_says_nothing(api, run):
    """A guard: passed before. Only a plain yes of the API counts."""
    made = statement(language="en")
    made["blocks"][0]["speaker_unknown"] = False
    made["blocks"][1]["speaker_confirmed"] = {"by": {"id": "p", "name": "Lim"}, "at": "2026-12-22T05:55:00Z", "how": "confirmed"}
    assert "established" not in text_of(export(api, run, "statement_pdf", statement=made))


def test_the_evidence_pack_has_the_mark(api, run):
    one, two = statement(language="en"), statement(language="en")
    two["blocks"][1]["speaker_unknown"] = True
    result = run("export", base(api, format="evidence_pack", statements=[one, two]))
    texts = {m["path"]: text_of(api.blobs[m["blob_id"]]) for m in result["members"] if m["path"].startswith("statement")}
    assert ["Not established who said this" in texts[f"statement-{n}.pdf"] for n in (1, 2)] == [False, True]


# Words of nobody known in a block that does not name them -----------------------------------------------------------

TALK = [
    ("Speaker 1", "Encik kerja di mana?"),
    ("Speaker 2", "Saya kerja di bahagian akaun."),
    ("Speaker 1", "Awak terima wang itu atau tidak?"),
    (None, "Tidak."),
    ("Speaker 1", "Siapa yang suruh awak tandatangan baucar?"),
    ("Speaker 2", "Pengarah yang suruh, saya tidak tanya."),
    ("Speaker 1", "Bila mesyuarat itu?"),
    ("Speaker 2", "Pada 12 Mac."),
]


def drafted(api, run, block: dict, names: list[int], talk: list = TALK) -> list[int]:
    """Which segments the block of the draft names in the end, when the model named these."""
    segments = [
        {"id": f"id{n}", "speaker": who, "text": text, "flags": [], "start_ms": 4000 * n, "end_ms": 4000 * n + 3000}
        for n, (who, text) in enumerate(talk)
    ]
    kind = "para" if "text" in block else "qa"
    api.on["statement_draft"] = lambda d, n: {"blocks": [{"type": kind, **block, "segment_ids": [f"s{i + 1}" for i in names]}]}
    result = run("statement_draft", {"language": "ms", "style": kind, "segments": segments})
    return [int(i[2:]) for i in result["blocks"][0]["segment_ids"]]


ASKED = {"question": "Awak terima wang itu atau tidak?"}


@pytest.mark.parametrize("block, names", [
    ({**ASKED, "answer": "Tidak."}, [2]),  # "tidak" stands in the question, but a question is no answer
    ({**ASKED, "answer": "Tidak."}, [2, 4]),
    ({"text": "Saya tidak menerima wang itu."}, [2]),  # in other words
    ({"text": "I did not receive the money."}, [2]),  # in another language
    ({"question": "Siapa yang suruh?", "answer": "Tidak. Pengarah yang suruh, saya tidak tanya."}, [4, 5]),  # once more than he said
])  # fmt: skip
def test_the_missing_link_is_added(api, run, block, names):
    assert drafted(api, run, block, names) == [*names, 3]


@pytest.mark.parametrize("block, names", [
    ({"question": "Siapa yang suruh awak tandatangan baucar?", "answer": "Pengarah yang suruh, saya tidak tanya."}, [4, 5]),
    ({"question": "Encik kerja di mana?", "answer": "Saya kerja di bahagian akaun."}, [0, 1]),
    ({"question": "Bila mesyuarat itu?", "answer": "Pada 12 Mac."}, [6, 7]),
    ({**ASKED, "answer": "Tidak."}, [2, 3]),  # it is there already
])  # fmt: skip
def test_no_link_where_a_known_person_said_the_words(api, run, block, names):
    """A guard: passed before."""
    assert drafted(api, run, block, names) == names


def test_a_long_run_of_words_is_found_wherever_the_block_points(api, run):
    talk = [*TALK, (None, "Dia yang bagi wang itu kepada saya"), *TALK[:3] * 5]
    block = {"question": "Encik kerja di mana?", "answer": "Dia yang bagi wang itu kepada saya."}
    assert 8 in drafted(api, run, block, [22, 23], talk)


def test_where_nobody_is_unnamed_nothing_is_added(api, run):
    """A guard: passed before."""
    talk = [(who or "Speaker 2", text) for who, text in TALK]
    assert drafted(api, run, {**ASKED, "answer": "Tidak."}, [2], talk) == [2]
    assert drafted(api, run, {**ASKED, "answer": "Tidak."}, [2], [(None, text) for _, text in TALK]) == [2]


# N7-4 and N7-2: scans -----------------------------------------------------------------------------------------------


def test_n4_a_page_read_in_another_order_is_not_shown_twice():
    parts = [
        "Saya memohon bayaran balik sebanyak RM 8,000.00 bagi tuntutan perjalanan",
        "Resit asal disertakan bersama borang ini untuk semakan",
        "Pengarah meluluskan permohonan tersebut pada mesyuarat bulan Mac",
    ]
    lines = [half for part in reversed(parts) for half in (" ".join(part.split()[:4]), " ".join(part.split()[4:]))]
    lines[1] = lines[1].replace("bulan", "bu1an")
    found = lines_of(compare_layer(page(parts), page(lines), _told))
    assert found == [*parts[:2], parts[2].replace("bulan", "bulan [bu1an]")]


def test_n2_an_amount_of_the_next_row_that_looks_the_same():
    """The name Elaun stands for two rows. Its 1,250.00 was misread as the same amount that Bayaran has."""
    rows = ["Bayaran RM 1,250.00", "Elaun RM 3,250.00", "RM 1,250.00", "Makan RM 1,250.00", "Tambang RM 3,250.00"]
    names = [("Bayaran", 100), ("Elaun", 137), ("Makan", 175), ("Tambang", 200)]
    amounts = [("1,250.60", 100), ("1,250.00", 125), ("1,250.00", 150), ("1,270.00", 175), ("3,250.00", 200)]
    places = [(n, 70, y) for n, y in names] + [(f"RM {a}", 240, y) for a, y in amounts]
    layer = [
        {"text": text, "locator": f"page1/p{n}@{x},{y},{x + 56},{y + 12}", "flags": []}
        for n, (text, x, y) in enumerate(places, 1)
    ]
    found = lines_of(compare_layer(page(rows), layer, _told))
    (elaun,) = [line for line in found if line.startswith("Elaun")]
    assert "[]" not in elaun and "3,250.00 ?" in elaun, "it does not say that the copier has nothing"
    assert "copier: 1,250.60 ?" in found and not any(re.search(r"\[.*1,250\.60", line) for line in found)
