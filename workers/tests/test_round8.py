"""The document faults that were still open before 0.3.0: C-36, C-48, C-50 to C-52 and C-55 of the eighth audit, and P4 to P8 of the
test with ordinary papers (contract section 36)."""

from __future__ import annotations

import csv
import io

import pytest
from test_audit import read, texts
from test_audit2 import translated
from test_made_documents import extract
from test_round1 import web
from test_round6_worker import book, codes, drawn, written
from test_round7_worker import text, turned

from echoes_worker.figures import numbers_differ
from echoes_worker.llm.translate import numbers_differ as rows_differ

# PDF ---------------------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("old, new", [("500", "1500"), ("500", "-500"), ("RM500", "RM1500"), ("200", "2000")])
def test_c51_a_part_of_an_amount_that_was_drawn_again_is_no_bold_one(tmp_path, old, new):
    ends = 0.6 * 12 * (len(new) - len(old)) if new.endswith(old) else 0
    page = text("Rekod keputusan", 20, 170, 9) + text(old, 60 + ends, 90, 12, 3) + text(new, 60, 90, 12, 3)
    result = extract(tmp_path, drawn(page), "pdf")
    assert "marks_not_decided" in codes(result) and result["images"]


def test_c51_a_bold_word_beside_a_plain_one_stays_bold(tmp_path):
    page = text("RM", 60, 90, 12, 3) + text("RM", 60.3, 90, 12, 3) + text("500", 60 + 2 * 7.2, 90, 12, 3)
    result = extract(tmp_path, drawn(text("Rekod keputusan", 20, 170, 9) + page), "pdf")
    assert not result["warnings"] and "RM500" in " ".join(texts(result))


def test_p6_a_page_on_its_head_is_read_from_its_picture(api, run):
    lines = "".join(text(f"Invois nombor {n} RM19.111,{n}0", 120, 80 + 14 * n, 11) for n in range(1, 6))
    asked = []

    def ocr(data, count):
        asked.append(count)
        return {"blocks": [{"text": "Invois nombor 1 RM19.111,10", "page": 1, "box": None}], "language": "ms"}

    api.on["ocr"] = ocr
    result = read(api, run, drawn(turned(lines, 180)), "a.pdf")
    assert asked and "Invois nombor 1 RM19.111,10" in " ".join(texts(result))
    assert not any("siovnI" in s for s in texts(result))


# Excel -------------------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("form, value, shows, stored", [
    ('0;-0;"PAID "000', 0.2, "0", "0.2"), ('0;-0;"PAID "000', -0.2, "-0", "-0.2"), ('0.00;-0.00;"PAID "000', 0.002, "0.00", "0.002"),
    ("dd/mm/yyyy;-0", -7, "-7", None), ('dd/mm/yyyy;-0;"TIADA"', -7, "-7", None),
])  # fmt: skip
def test_c50_c55_the_stored_number_chooses_the_part_that_shows_it(tmp_path, form, value, shows, stored):
    one = extract(tmp_path, book([(form, value, None)]), "xlsx")["segments"][0]
    assert one["text"] == shows
    assert [w["alt"] for w in one.get("words") or [] if w.get("alt")] == ([stored] if stored else [])


def test_c55_a_part_for_nothing_hides_a_loss_and_says_so(tmp_path):
    result = extract(tmp_path, book([("dd/mm/yyyy;;", -7, None), ("dd/mm/yyyy;;", 45000, None)]), "xlsx")
    said = " ".join(str(s) for s in result["segments"])
    assert "-7" in said and "1899" not in said and "2023-03-15" in said


# Signs of a choice and fixed amounts ---------------------------------------------------------------------------------------


@pytest.mark.parametrize("source, line, good", [
    ("Saya setuju", "☑ No, I disagree", False), ("Saya setuju", "☑ No, I do not agree", False), ("Saya setuju", "☑ No, I agree", False),
    ("Saya setuju", "☑ Yes, I agree", True), ("Saya tidak setuju", "☑ No, I do not agree", True), ("Saya tidak setuju", "☑ No, I disagree", True),
])  # fmt: skip
def test_c36_a_yes_or_no_before_the_answer_is_read_by_itself(tmp_path, source, line, good):
    assert written(tmp_path, web(f"<p><input type=checkbox checked> {source}</p>"), "a.html", line)[0] == good


@pytest.mark.parametrize("line, language, good", [
    ("Số dư RM500, RM 500", "vi", False), ("Số dư RM500, RM500.00", "vi", False), ("Số dư RM500", "vi", True),
])  # fmt: skip
def test_c48_a_fixed_amount_twice_is_refused_in_every_language(line, language, good):
    from echoes_worker.documents.markers import fits

    assert fits(line, ["RM500"], "Baki RM500", language) == good


# Figures -------------------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("source, line, language, differs", [
    # C-52
    ("Saya hantar 1 surat.", "I sent letters.", "en", True), ("I sent letters.", "Saya hantar 1 surat.", "ms", True),
    ("I found 1 letter.", "Saya jumpa sepucuk surat.", "ms", False), ("I sent 1 letter.", "Saya selalu hantar surat.", "ms", True),
    ("Pegawai pertama menemui 1 pisau.", "The first officer found knives.", "en", True),
    ("Pegawai pertama menemui 1 pisau.", "The first officer found a knife.", "en", False),
    # P7
    ("Jumlah debit", "Total credit", "en", True), ("Tarikh Debit Kredit", "Date Credit Debit", "en", True), ("Jumlah kredit", "Total credit", "en", False),
    # P8
    ("S1: Bila anda tiba?", "Q1: When did you arrive?", "en", False), ("J12. Pukul 8.30 pagi.", "A12. At 8.30 am.", "en", False),
    ("S1: Bila anda tiba?", "Q2: When did you arrive?", "en", True), ("S1: Bila anda tiba?", "A1: When did you arrive?", "en", True),
    ("Denda RM100,000 ke atas Syarikat Maju", "A fine of RM100,000 on Syarikat Maju", "en", False),
    ("Denda RM100,000 ke atas", "A fine of RM100,000", "en", True), ("RM500 ke atas", "RM500 or more", "en", False),
    ("公司支付RM67,706.07给客户", "The company paid RM67,706.07 to the customer", "en", False),
    ("公司支付RM67,706.07给客户", "The company paid USD67,706.07 to the customer", "en", True),
    ("14 நாட்களுக்குள் செலுத்தவும்", "Pay within 14 days", "en", False), ("14 நாட்களுக்குள்", "within 14 weeks", "en", True),
    ("berumur antara 27 hingga 45 tahun", "aged between 27 and 45", "en", False),
    ("berumur antara 27 hingga 45 tahun", "aged between 27 and 54", "en", True),
    ("14 hari bekerja", "14 working days", "en", False), ("14 hari bekerja", "14 days", "en", True),
])  # fmt: skip
def test_c52_p7_p8_what_differs_and_what_does_not(source, line, language, differs):
    assert numbers_differ(source, line, language) == differs


@pytest.mark.parametrize("source, line, differs", [
    ("01/03/2026  Gaji  500.00  1,200.00", "01/03/2026  Salary  1,200.00  500.00", True),
    ("01/03/2026  Gaji  500.00  1,200.00", "01/03/2026  Salary  500.00  1,200.00", False),
    ("01/03/2026 Gaji 500.00 1,200.00", "01/03/2026 Salary 1,200.00 500.00", True),
    ("Dia bayar RM500 selepas menerima RM900.", "After receiving RM900 he paid RM500.", False),
])  # fmt: skip
def test_p7_amounts_of_a_row_keep_their_order(source, line, differs):
    assert rows_differ(source, line, "en") == differs


# CSV, and pages with boxes ---------------------------------------------------------------------------------------------------

ROWS = "No,Perkara,Jumlah\n1,Kerusi pejabat,17,462.58\n2,\"Meja, besar\",713.85\n3,Lampu,\n"


def test_p4_each_cell_of_a_csv_is_translated_and_stays_in_its_place(api, run):
    said = {"Perkara": "Item", "Jumlah": "Total", "Kerusi pejabat": "Office chairs, grey", "Meja, besar": "Table, large", "Lampu": "Lamp"}
    api.on["translate"] = lambda data, count: {
        "segments": [{"id": s["id"], "text": said.get(s["text"], s["text"])} for s in data["segments"]]
    }
    segments = read(api, run, ROWS.encode(), "a.csv")["segments"]
    assert [(s["locator"], s["text"]) for s in segments if s["locator"].startswith("r2/")] == [
        ("r2/c1", "1"), ("r2/c2", "Kerusi pejabat"), ("r2/c3", "17,462.58"),
    ]  # fmt: skip
    made, result = translated(api, run, ROWS.encode(), "a.csv", segments=segments, target_language="en")
    rows = [row for row in csv.reader(io.StringIO(made.decode())) if row][-4:]
    assert rows == [["No", "Item", "Total"], ["1", "Office chairs, grey", "17", "462.58"], ["2", "Table, large", "713.85"], ["3", "Lamp", ""]]


@pytest.mark.parametrize("data", ['a;b\n1;"x', "satu baris sahaja", '"a"b,c\n"d,e\nf,g\n', "\n\n", ",,,\n,,,"])
def test_p4_a_csv_that_is_none_loses_nothing(data):
    from echoes_worker.documents.textfiles import split_csv

    assert "".join(p.raw or p.text for p in split_csv(data)) == data


def test_p5_a_word_that_the_page_has_is_not_read_twice():
    from echoes_worker.documents.pipeline import _new_only

    page = ["Nama: Ali bin Abu Tarikh: 02/02/2024", "Dibenarkan / Tidak dibenarkan"]
    seen = [{"text": t, "page": 1} for t in ("Tarikh", "02/02/2024", "☑ Dibenarkan", "Cop")]
    left = _new_only(seen, page, shown=[0, 1])
    assert [b["text"] for b in left] == ["☑ Dibenarkan", "Cop"]
