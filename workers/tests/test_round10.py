"""The open findings of the last check of 0.3.0 (contract section 36), but for the workbooks, which have a file of their own."""

from __future__ import annotations

import random

import pytest
from pypdfium2 import PdfDocument
from test_made_documents import extract
from test_round9 import ledger
from test_tables import codes, grid, pdf

from echoes_worker.documents.markers import _bound, ticks_to_compare
from echoes_worker.llm.translate import numbers_differ

# Answers that say several things ---------------------------------------------------------------------------------------------


@pytest.mark.parametrize("source, line", [
    ("Saya setuju", "I do not agree and will not sign"), ("Saya setuju", "I disagree and do not consent"),
    ("I agree", "Saya tidak setuju dan tidak akan menandatangani"), ("Saya setuju", "I refuse and will not sign"),
])  # fmt: skip
def test_c36_two_refusals_are_no_yes(source, line):
    assert not _bound("☑ " + line, "☑ " + source, lambda a, b: numbers_differ(a, b, "en"))
    assert ticks_to_compare("☑ " + line, "☑ " + source)


@pytest.mark.parametrize("source, line, look", [
    ("Saya setuju", "I agree and will not sign", True), ("Saya setuju", "I cannot say that I do not agree", True),
    ("Saya tidak setuju dan tidak akan menandatangani", "I do not agree and will not sign", False),
    ("Saya setuju dengan terma dan syarat", "I agree to the terms and conditions", False), ("Tidak gagal", "Did not fail", False),
    ("Saya tidak setuju", "I neither agree nor sign", False),
])  # fmt: skip
def test_c36_statements_of_which_one_is_negative_are_compared(source, line, look):
    assert ticks_to_compare("☑ " + line, "☑ " + source) == look


# Figures ---------------------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("source, line, language, differs", [
    ("Saya ada 1 akaun di bank.", "I have accounts at a bank.", "en", True),
    ("Saya hantar 1 surat kepada pegawai.", "I sent letters to an officer.", "en", True),
    ("I have 1 account at the bank.", "Saya ada akaun di sebuah bank.", "ms", True),
    ("Saya ada 1 akaun di bank di Ipoh.", "I have accounts at a bank in Ipoh.", "en", True),
    ("Saya ada 1 akaun di bank.", "I have an account at a bank.", "en", False),
    ("Saya ada 1 akaun di bank.", "I have one account at the bank.", "en", False),
    ("Saya hantar 1 surat kepada pegawai.", "I sent a letter to an officer.", "en", False),
    ("Dia menunggu 1 surat di pejabat.", "He waited for a letter at the office.", "en", False),
    ("Saya mencari 1 kunci.", "I looked for a key.", "en", False), ("Saya pergi ke 1 pejabat.", "I went to an office.", "en", False),
    ("Bayaran 500\t1000", "Payment 1000\t500", "en", True), ("Bayaran 500  1000", "Payment 1000  500", "en", True),
    ("500\t1000", "1000\t500", "en", True), ("Bayaran 500\t1000", "Payment 500\t1000", "en", False),
    ("500 orang dan 1000 kereta", "1000 cars and 500 people", "en", False),
])  # fmt: skip
def test_a_count_and_two_amounts_side_by_side(source, line, language, differs):
    assert numbers_differ(source, line, language) == differs


# The names of the columns on each sheet ------------------------------------------------------------------------------------------


@pytest.mark.parametrize("repeated", [True, False])
def test_the_translated_table_names_its_columns_on_each_page(api, run, tmp_path, repeated):
    api.on["translate"] = lambda data, count: {
        "segments": [{"id": s["id"], "text": s["text"].replace("Kredit", "Credit").replace("Baki", "Balance")} for s in data["segments"]]
    }
    made = "<style>table{table-layout:fixed}</style><p>Penyata</p>" + grid(ledger(60, {51}, True))
    source = pdf(made if repeated else made.replace("<thead>", "").replace("</thead>", ""))
    context = {"item": api.item(source, "penyata.pdf"), "source_blob_id": api.blob(source), "target_language": "en"}
    result = run("translate_file", context)
    (tmp_path / "out.pdf").write_bytes(api.blobs[result["blob_id"]])
    document = PdfDocument(tmp_path / "out.pdf")
    pages = [page.get_textpage().get_text_range() for page in document]
    with_rows = [text for text in pages if "/05/2026" in text]
    assert len(with_rows) > 2 and all("Kredit" in text and "Credit" in text and "Balance" in text for text in with_rows)
    assert sum(text.count("15/05/2026") for text in pages) == 8  # four rows on both sides, each once


# Two columns of short paragraphs ------------------------------------------------------------------------------------------------

SAYING = ["pejabat", "ditutup", "pada", "hari", "Isnin", "sila", "hubungi", "kaunter", "utama", "untuk", "maklumat", "lanjut", "mengenai", "bayaran", "yuran", "tahunan", "ahli"]


def two_columns(rnd: random.Random) -> tuple[str, list[str]]:
    def said(most: int) -> str:
        words = " ".join(rnd.choice(SAYING) for _ in range(rnd.randint(2, most)))
        return words.capitalize() + rnd.choice([".", ".", " RM50.00.", " 15 Mac 2026."])

    count, most, mark = rnd.randint(3, 9), rnd.choice([5, 9, 25]), rnd.choice(["{n}.", "({c})", "–", ""])
    other = max(2, count + rnd.choice([0, 0, 1, -1, 3, -3]))
    items = [f"{mark.format(n=n + 1, c=chr(97 + n))} {said(most)}".strip() for n in range(count + other)]
    left, right = items[:count], items[count:]
    if rnd.random() < 0.4:
        left, right = ["Peraturan", *left], ["Waktu pejabat", *right]
    over = ["Persatuan Penduduk Taman Seri Murni", "No. 12, Jalan Bukit, 50480 Kuala Lumpur, Tel 03-2345 6789"][: rnd.choice([0, 0, 2])]
    bar, room = rnd.choice(["", "", "border-left:0.6pt solid #000"]), rnd.choice([0, 4, 9])
    paragraphs = lambda some: "".join(f"<p style='margin:0 0 {room}pt'>{text}</p>" for text in some)  # noqa: E731
    made = f"{paragraphs(over)}<div style='float:left;width:82mm'>{paragraphs(left)}</div>"
    return f"{made}<div style='float:right;width:80mm;padding-left:3mm;{bar}'>{paragraphs(right)}</div>", over + left + right


def test_each_side_of_a_notice_is_read_down_or_the_page_is_named(tmp_path):
    rnd, right = random.Random(5), 0
    for _ in range(60):
        html, want = two_columns(rnd)
        result = extract(tmp_path, pdf(html), "pdf")
        whole = "".join("".join(s["text"] for s in result["segments"]).split()) == "".join("".join(want).split())
        assert whole or "tables_unsure" in codes(result), want
        right += whole
    assert right > 40  # those without numbers, line beside line, cannot be told from a table


def test_a_numbered_notice_is_read_down_each_side_without_a_warning(tmp_path):
    left = "".join(f"<p>{n}. Pejabat ditutup.</p>" for n in range(1, 6))
    right = "".join(f"<p>{n}. Bayar di kaunter.</p>" for n in range(6, 11))
    made = f"<h2>Notis</h2><div style='float:left;width:82mm'>{left}</div><div style='float:right;width:80mm'>{right}</div>"
    result = extract(tmp_path, pdf(made), "pdf")
    assert [s["text"].split(".")[0] for s in result["segments"]] == ["Notis", *map(str, range(1, 11))]
    assert "tables_unsure" not in codes(result)


@pytest.mark.parametrize("rows, right", [
    ([["Nama:", "Siti binti Ali"], ["Alamat:", "No. 12, Jalan Bukit"], ["Jawatan:", "Kerani"], ["Jabatan:", "Kewangan"]], ()),
    ([["Bil", "Butiran", "Jumlah"], *([str(n), "Bayaran yuran", "50.00"] for n in range(1, 9))], (2,)),
    ([["Disediakan oleh", "Diluluskan oleh"], ["Lee Chee Keong", "Farah Diana"]], ()),
])  # fmt: skip
def test_a_table_beside_that_stays_one(tmp_path, rows, right):
    result = extract(tmp_path, pdf(grid(rows, right=right)), "pdf")
    assert [s["text"].split(" | ") for s in result["segments"]] == rows and "tables_unsure" not in codes(result)
