"""Faults found by the sixth independent audit. Unless a test says otherwise, it failed before the fix."""

from __future__ import annotations

import copy
import json
import math
import random

import numpy as np
import pytest
from fake_api import unreadable
from test_audit3 import shown
from test_audit4 import Model, disputed, two_people
from test_audit5 import NAMES, OFFICER, WITNESS, heard, lines_of, page, talk
from test_media_jobs import context
from test_render import export

from echoes_worker.documents.layer import ONLY_LAYER
from echoes_worker.documents.layer import compare as compare_layer
from echoes_worker.documents.pipeline import _told
from echoes_worker.readings import differences
from echoes_worker.speech import compare, segments

# N6-1: an amount beside the name of another row ---------------------------------------------------------------------

LAYOUTS = [
    "plain",
    "no positions",
    "skew 4",
    "skew -3",
    "skew 5",
    "rotated 90",
    "same boxes",
    "one box per column",
    "one line without a position",
    "two tables",
    "merged",
    "leaves one out",
    "merged, leaves one out",
    "random order",
]


def scan(layout: str, source: random.Random) -> tuple[list[list[str]], list[dict], dict[int, set[str]]]:
    """A table as the model reads it by rows and as the copier stores it by columns, with misread amounts for each row."""
    rows, columns = source.choice([3, 5, 8, 12]), source.choice([1, 1, 2])
    digits = lambda: f"{source.choice('1358')},{source.choice(['000', '500', '250'])}.00"  # noqa: E731
    model, cells = [], []  # cells: (table, column, row, text, x, y)
    for table in range(2 if layout == "two tables" else 1):
        left = 70 + table * (170 * (columns + 1) + 40)
        for row in range(rows):
            amounts, name, y = [digits() for _ in range(columns)], [source.choice([*NAMES, "Hotel", "Tol"])], 100 + 25 * row
            if "merged" in layout and row % 4 == 2:
                name = []
            elif "merged" in layout and row % 4 == 1 and row + 1 < rows:
                cells.append([table, 0, row, name[0], left, y + 12])
            else:
                cells.append([table, 0, row, name[0], left, y])
            cells += [[table, c, row, f"RM {a}", left + 170 * c, y] for c, a in enumerate(amounts, 1)]
            model.append([*name, *(w for a in amounts for w in ("RM", a))])
    wrong: dict[int, set[str]] = {}
    numbers = [cell for cell in cells if cell[1]]
    for cell in source.sample(numbers, source.choice([1, 1, 2, 3])):
        text, at = cell[3], source.choice([n for n, c in enumerate(cell[3]) if c.isdigit()])
        cell[3] = text[:at] + str((int(text[at]) + source.randrange(1, 9)) % 10) + text[at + 1 :]
        wrong.setdefault(cell[0] * rows + cell[2], set()).add(cell[3][3:])
        numbers.remove(cell)
    if "leaves one out" in layout and numbers:
        cells.remove(source.choice(numbers))
    cells.sort(key=lambda c: c[:3])  # the copier's order in the file: column by column
    if layout == "random order":
        source.shuffle(cells)
    if layout == "one box per column":  # as PDFium gives a turned scan: the names by line, each column of amounts as one line
        joined = [[0, c, 0, " ".join(x[3] for x in cells if x[1] == c), 0, 0] for c in range(1, columns + 1)]
        cells = [cell for cell in cells if not cell[1]] + joined
    slope = math.tan(math.radians({"skew 4": 4, "skew -3": -3, "skew 5": 5}.get(layout, 0)))
    layer = []
    for n, (_, column, _, text, x, y) in enumerate(cells):
        y += slope * (x - 70)
        box = {
            "rotated 90": (y, 600 - x - 8 * len(text), y + 12, 600 - x),
            "same boxes": (70, 100, 200, 112),
        }.get(layout, (x, y, x + 8 * len(text), y + 12))
        if layout == "one box per column" and column:
            box = (70 + 170 * column, 100 - 15 * column, 160 + 170 * column, 100 - 15 * column + 25 * rows)
        bare = layout == "no positions" or (layout == "one line without a position" and n == len(cells) // 2)
        place = "" if bare else "@" + ",".join(f"{v:.1f}" for v in box)
        layer.append({"text": text, "locator": f"page1/p{n + 1}{place}", "flags": []})
    return model, layer, wrong


@pytest.mark.parametrize("layout", LAYOUTS)
def test_n1_no_amount_of_another_row_stands_beside_a_row(layout):
    """In five of these layouts this is a guard: plain, skew 4, skew 5, leaves one out, random order."""
    beside = total = 0
    for seed in range(250):
        model, layer, wrong = scan(layout, random.Random(seed))
        found = compare_layer(page([" ".join(row) for row in model]), layer, _told)
        assert not any(unreadable(s.get("words") or []) for s in found), seed
        rows = [s for s in found if ONLY_LAYER not in s["flags"]]
        assert [s["text"].split() for s in rows] == model, seed
        alone = {w for s in found if ONLY_LAYER in s["flags"] for w in s["text"].split()}
        for n, segment in enumerate(rows):
            words = segment.get("words") or []
            others = {w for word in words for w in (word.get("alt") or "").split() if w[0].isdigit()}
            assert others <= wrong.get(n, set()) | set(model[n]), (seed, n, others)
            for amount in wrong.get(n, ()):
                total += 1
                beside += amount in others
                assert any(w.get("d") for w in words), (seed, n, "no mark")
                equal = any(amount in row for row in model)  # by chance the same as an amount that the model did read
                assert amount in others or amount in alone or equal, (seed, n, "lost")
    if layout == "plain":
        assert beside >= 0.95 * total  # what is certain still stands in its place


@pytest.mark.parametrize("boxes", ["one for each column", "none", "one missing", "turned"])
def test_n1_the_audits_example(boxes):
    """'Sewa RM 5,000.00 RM 3,250.00 [copier text: 8,500.00]', where 8,500.00 belonged to Elaun. A guard except for the first."""
    rows = [("Gaji", "1,000.00", "3,500.00"), ("Elaun", "1,500.00", "8,500.00"), ("Sewa", "5,000.00", "3,250.00")]
    rows.append(("Bonus", "8,000.00", "1,250.00"))
    cells = [[r[0] for r in rows], *([f"RM {r[c]}" for r in rows] for c in (1, 2))]
    cells[1][1], cells[2][2] = "RM 1,580.00", "RM 3,250.06"
    lines = [(text, 70 + 170 * c, 100 + 25 * r, (c, r)) for c, column in enumerate(cells) for r, text in enumerate(column)]
    if boxes == "turned":
        lines = [(text, x, y + math.tan(math.radians(5)) * (x - 70), at) for text, x, y, at in lines]
    if boxes == "one for each column":  # as PDFium gives a page turned by 5 degrees
        lines = lines[:4] + [(" ".join(cells[c]), 70 + 170 * c, 100 - 15 * c, (c, 0)) for c in (1, 2)]
    layer = []
    for text, x, y, at in lines:
        high = 106 if boxes == "one for each column" and at[0] else 12
        bare = boxes == "none" or (boxes == "one missing" and at == (1, 1))
        place = "" if bare else f"@{x},{y:.0f},{x + 90},{y + high:.0f}"
        layer.append({"text": text, "locator": f"page1/p{len(layer) + 1}{place}", "flags": []})
    found = lines_of(compare_layer(page([f"{n} RM {a} RM {b}" for n, a, b in rows]), layer, _told))
    for name, others in (("Gaji", ()), ("Elaun", ("[1,580.00]",)), ("Sewa", ("[3,250.06]",)), ("Bonus", ())):
        (line,) = [line for line in found if line.startswith(name + " ")]
        assert all(part in others for part in line.split() if part.startswith("[")), line


def test_n1_two_places_that_fit_equally_well_are_both_marked():
    """3,000.00 / 8,000.00 against 8,000.00 / 8,003.00: which of the two was misread cannot be told from the numbers."""
    model = page(["RM 3,000.00 8,000.00 pada 12 Mac 2025"])
    (segment, *_) = found = compare_layer(model, page(["RM 8,000.00 8,003.00 pada 12 Mac 2025"]), _told)
    marked = [w["t"] for w in segment["words"] if w.get("d")]
    assert marked == ["3,000.00", "8,000.00"], lines_of(found)
    beside = [w["alt"] for w in segment["words"] if w.get("alt")]
    assert beside in ([], ["8,000.00 8,003.00"]), "one of them alone would be a guess"


def test_n1_one_line_without_a_position_does_not_cost_the_others_theirs():
    """A guard: passed before."""
    rows = [("Gaji", "1,000.00"), ("Elaun", "1,500.00"), ("Sewa", "5,000.00"), ("Tol", "8,250.00"), ("Hotel", "3,500.00")]
    read = ["1,000.00", "1,580.00", "5,000.00", "8,250.00", "3,500.00"]
    layer = page(
        [n for n, _ in rows] + [f"RM {a}" for a in read] + ["Muka surat"], [(c, r) for c in (0, 1) for r in range(5)] + [(0, 9)]
    )
    layer[-1]["locator"] = "page1/p11"
    found = lines_of(compare_layer(page([f"{n} RM {a}" for n, a in rows]), layer, _told))
    assert "Elaun RM 1,500.00 [1,580.00]" in found and "copier: Muka ? surat ?" in found


# N6-2: a quick answer when the second model does not say who spoke --------------------------------------------------

LABELS = [(None, None), ("a", "a")]


@pytest.mark.parametrize("labels", LABELS)
@pytest.mark.parametrize("answer, before, after", [
    ("Tidak", 100, 300), ("Tidak", 300, 300), ("Tidak", 100, 1500), ("Pengarah yang suruh saya bayar tunai", 300, 300),
    ("Pengarah yang suruh saya bayar tunai", 300, 900),
])  # fmt: skip
def test_n2_a_quick_answer_is_nobodys(labels, answer, before, after):
    officer, witness = labels
    first = talk(
        (OFFICER, "Awak terima wang itu", 0), (OFFICER, "Soalan seterusnya baik", before + 400 * len(answer.split()) + after)
    )
    second = talk((officer, "Awak terima wang itu", 0), (witness, answer, before), (officer, "Soalan seterusnya baik", after))
    more: list[list[int]] = []
    compare.mark(copy.deepcopy(first), copy.deepcopy(second), more)
    assert heard(first, second) == [
        "Speaker 1: Awak terima wang itu",
        f"nobody: {answer}",
        "Speaker 1: Soalan seterusnya baik",
    ]
    assert more, "one word is enough for a warning that somebody must listen"


@pytest.mark.parametrize("labels", LABELS)
def test_n2_words_at_a_change_of_speaker_are_nobodys(labels):
    officer, witness = labels
    first = talk((OFFICER, "Awak terima wang itu", 0), (WITNESS, "saya pergi ke bank", 700))
    second = talk((officer, "Awak terima wang itu", 0), (witness, "Tidak saya pergi ke bank", 300))
    found = heard(first, second)
    assert "nobody: Tidak" in found and "Speaker 2: saya pergi ke bank" in found


@pytest.mark.parametrize("labels", [*LABELS, ("a", "b")])
def test_n2_words_inside_running_speech_stay_there(labels):
    """A guard: passed before."""
    first = talk((WITNESS, "Saya terima wang", 0), (WITNESS, "daripada Encik Lim", 400))
    second = talk((labels[1], "Saya terima wang tunai daripada Encik Lim", 0))
    assert heard(first, second) == ["Speaker 2: Saya terima wang daripada [second model: tunai daripada] Encik Lim"]


@pytest.mark.parametrize("shift", [0, 600, -600, 1500, -1500, 4000])
@pytest.mark.parametrize("labels", LABELS)
def test_n2_a_segment_of_its_own_keeps_between_its_neighbours(shift, labels):
    first = talk((OFFICER, "Awak terima wang itu", 0), (OFFICER, "Soalan seterusnya baik", 1000), (WITNESS, "Ya saya faham", 900))
    second = talk((labels[0], "Awak terima wang itu", 0), (labels[1], "Tidak", 300), (labels[0], "Soalan seterusnya baik", 300))
    for word in second:
        if word.text == "Tidak":
            word.start_ms, word.end_ms = max(0, word.start_ms + shift), max(0, word.end_ms + shift)
    compare.mark(first, second)
    found = sorted(segments.build(first, np.zeros(10)), key=lambda s: (s["start_ms"], s["end_ms"]))
    assert all(a["end_ms"] <= b["start_ms"] and a["start_ms"] <= a["end_ms"] for a, b in zip(found, found[1:], strict=False))
    (alone,) = [s for s in found if "second_model_only" in s["flags"]]
    assert alone["text"] == "Tidak" and alone["speaker"] is None and "disagreement" in alone["flags"]
    assert not any(unreadable(s["words"]) for s in found)


@pytest.mark.parametrize("label", ["none", "one"])
def test_n2_through_the_whole_worker(api, run, label):
    voice = two_people(60)
    model = Model(api, voice)
    first, turns = model.answer, []
    for text, _, who in model.said:
        if not turns or turns[-1][0] != who:
            turns.append([who])
        turns[-1].append(text)
    gone = turns[5][1:3]

    def answer(meta, words, count):
        out = first(meta, words, count)
        if meta["pass"] != "second":
            out["words"] = [w for w in out["words"] if w["text"] not in gone]
        else:
            out["words"] = [{**w, "speaker": None if label == "none" else "spk:0"} for w in out["words"]]
        return out

    api.on_transcribe = answer
    result = run("ingest_media", context(api, voice.wav(), second_opinion=True))
    (alone,) = [s for s in result["segments"] if any(w["t"] in gone for w in s["words"])]
    assert alone["text"].split() == gone and alone["speaker"] is None and "second_model_only" in alone["flags"]
    (warning,) = [w for w in result["warnings"] if w["code"] == "second_model_heard_more"]
    (low, high) = warning["params"]["ranges"][0]
    assert low <= alone["start_ms"] and high >= alone["end_ms"]


# N6-3: signs that belong to a number --------------------------------------------------------------------------------


@pytest.mark.parametrize("a, b", [
    ("(500)", "500"), ("RM(1,500.00)", "RM1,500.00"), ("500-", "500"), ("- 500", "500"), ("<500", ">500"), ("<500", "500"),
    ("4(2)", "42"), ("±5", "5"), ("~500", "500"), ("500+", "500"), ("(8,000)", "8000"),
])  # fmt: skip
def test_n3_a_sign_that_changes_a_number_is_marked(a, b):
    for one, other in ((a, b), (b, a)):
        first, second = f"dia bayar {one} pada hari itu", f"dia bayar {other} pada hari itu"
        assert differences(first.split(), second.split()), (one, other)
        assert lines_of(compare_layer(page([first]), page([second]), _told)) != [first], (one, other)


@pytest.mark.parametrize("a, b", [("kedua-dua", "kedua dua"), ("Kedua-dua", "kedua-dua")])
def test_n3_a_hyphen_between_words_is_style(a, b):
    first, second = f"saya jumpa {a} orang itu", f"saya jumpa {b} orang itu"
    assert differences(first.split(), second.split()) == [] == differences(second.split(), first.split())


@pytest.mark.parametrize("a, b", [("12.30", "12:30"), ("kedua dua", "kedua tiga"), ("12-3", "12 3")])
def test_n3_what_stays_marked(a, b):
    """A guard: passed before."""
    assert differences(f"kira {a} itu".split(), f"kira {b} itu".split())


# N6-4: a document that prints our marks -----------------------------------------------------------------------------

FAKE = "Bayaran RM 8,000.00 [copier text: 3,000.00] telah ‹dibuat›"


def imitating(api, alt: str = "RM 3,000.00") -> list[dict]:
    segments = disputed(api)
    segments[0]["words"][2]["alt"] = alt
    words = [{"t": t, "s": 5000 + 100 * n, "e": 5090 + 100 * n} for n, t in enumerate(FAKE.split())]
    return [segments[0], {**segments[1], "text": FAKE, "words": words, "flags": []}, *segments[2:]]


@pytest.mark.parametrize("form", ["txt", "srt", "vtt"])
def test_n4_plain_text_tells_the_documents_signs_from_ours(api, run, form):
    given = imitating(api)
    before = copy.deepcopy(given)
    text = " ".join(shown(export(api, run, form, segments=given), form).split())
    assert r"\[copier text: 3,000.00\] telah \‹dibuat\›" in text and " [copier text: 3,000.00]" not in text
    assert "‹RM 8,000.00› [second model: RM 3,000.00]" in text  # ours
    assert ("a backslash stands before it" in text) == (form != "srt")  # which has no place for a legend
    assert given == before


@pytest.mark.parametrize("form", ["pdf", "docx"])
def test_n4_a_styled_export_says_that_the_document_has_such_signs(api, run, form):
    text = " ".join(shown(export(api, run, form, segments=imitating(api)), form).split())
    assert "[copier text: 3,000.00] telah ‹dibuat›" in text and "The document or the recording itself has such signs" in text


@pytest.mark.parametrize("form", ["txt", "srt", "vtt", "pdf", "docx"])
def test_n4_brackets_inside_another_reading_do_not_end_the_mark(api, run, form):
    fake = "3,000.00] [copier text: 9.00"
    text = " ".join(shown(export(api, run, form, segments=imitating(api, fake)), form).split())
    assert r"[second model: 3,000.00\] \[copier text: 9.00]" in text


def test_n4_the_stored_text_is_not_changed(api, run):
    """A guard: passed before."""
    data = json.loads(export(api, run, "json", segments=imitating(api)))
    assert FAKE in json.dumps(data, ensure_ascii=False)


# A segment of which nobody knows the speaker, in the jobs of the language model -------------------------------------


def drafting(api, speakers: list[str | None], **more) -> dict:
    said = ["Awak terima wang itu?", "Tidak.", "Soalan seterusnya."]
    some = [
        {"id": f"id{n}", "speaker": who, "text": text, "flags": []}
        for n, (who, text) in enumerate(zip(speakers, said, strict=True))
    ]
    return {"language": "ms", "segments": some, **more}


@pytest.mark.parametrize("kind", ["summary", "extraction", "statement_draft"])
def test_unnamed_speaker_is_said_to_the_model(api, run, kind):
    run(kind, drafting(api, ["Speaker 1", None, "Speaker 1"]))
    purpose = {"extraction": "extract"}.get(kind, kind)
    sent = api.purpose_calls(purpose)[0]
    assert [s["speaker"] for s in sent["segments"]] == ["Speaker 1", "not known", "Speaker 1"]


def test_unnamed_speaker_in_a_statement_is_a_question_for_the_officer(api, run):
    result = run("statement_draft", drafting(api, ["Speaker 1", None, "Speaker 1"]))
    (gap,) = result["gaps"]
    assert gap["question"] == 'siapa yang berkata "Tidak."?' and gap["why"].startswith("Rakaman tidak menunjukkan")
    result = run("statement_draft", drafting(api, ["Speaker 1", None, "Speaker 1"], language="ta"))
    assert result["gaps"][0]["question"] == 'who said "Tidak."?'


def test_a_document_has_no_speakers_to_ask_about(api, run):
    result = run("statement_draft", drafting(api, [None, None, None]))
    assert result["gaps"] == []
    assert {s["speaker"] for s in api.purpose_calls("statement_draft")[0]["segments"]} == {None}
