"""The document faults of the last check before 0.3.0 (contract section 36): tables that are hard to read, answers with brackets, and
figures in a translation. A table that cannot be read for certain is named, never guessed."""

from __future__ import annotations

import pytest
from test_made_documents import extract
from test_tables import HEAD, cells_of, codes, grid, pdf

from echoes_worker.documents import tables
from echoes_worker.documents.markers import _bound, ticks_to_compare
from echoes_worker.llm.translate import numbers_differ

FIXED = "<style>table{table-layout:fixed}</style>"


def rows_in(result: dict) -> list[list[str]]:
    rows = [cells_of(s["text"]) for s in result["segments"] if "/r" in s["locator"]]
    return [row for n, row in enumerate(rows) if not n or row != rows[0]]  # the head stands on each page


def ledger(count: int, few: set[int], credit: bool) -> list[list[str]]:
    """Payments with a few entries in the other column, or the reverse."""
    rows, left = [HEAD], 50000
    for n in range(count):
        gets = (n in few) == credit
        left += 900 if gets else -50
        day = f"{n // 4 + 1:02}/05/2026"
        rows.append([day, "Deposit tunai" if gets else "Caj bank", "" if gets else "50.00", "900.00" if gets else "", f"{left:,.2f}"])
    return rows


# 1: no table makes a reading fail ------------------------------------------------------------------------------------------


@pytest.mark.parametrize("part", ["_lines", "_columns", "_table", "_rows"])
def test_an_error_in_a_table_leaves_the_lines_and_names_the_page(tmp_path, monkeypatch, part):
    def broken(*_args, **_named):
        raise IndexError("forced")

    monkeypatch.setattr(tables, part, broken)
    result = extract(tmp_path, pdf("<p>Penyata</p>" + grid(ledger(8, {2}, True))), "pdf")
    said = [" ".join(s["text"].split()) for s in result["segments"]]
    assert "03/05/2026 Caj bank 50.00 50,500.00" not in said  # no such line: the test says what it looks for
    assert "01/05/2026 Deposit tunai 900.00 50,800.00" in said and "02/05/2026 Caj bank 50.00 50,600.00" in said
    assert codes(result)["tables_unsure"]["pages"] == [1]


@pytest.mark.parametrize("count", [47, 50, 65])
def test_a_page_with_an_empty_column_goes_on(tmp_path, count):
    rows = ledger(count, {n for n in range(45) if n % 2}, True)
    page = FIXED + grid(rows).replace("<thead>", "").replace("</thead>", "")
    result = extract(tmp_path, pdf(page), "pdf")
    assert rows_in(result) == rows and "tables_unsure" not in codes(result)


# 2: a column with few entries ----------------------------------------------------------------------------------------------


@pytest.mark.parametrize("ruled", [False, True])
@pytest.mark.parametrize("few", [0, 1, 2, 3])
@pytest.mark.parametrize("credit", [False, True])
def test_few_entries_stay_in_their_column(tmp_path, few, ruled, credit):
    for places in ([2, 7, 13], [51, 53, 60]):  # on the first page, and on a later one
        rows = ledger(65, set(places[:few]), credit)
        result = extract(tmp_path, pdf(FIXED + grid(rows, ruled=ruled)), "pdf")
        assert rows_in(result) == rows and "tables_unsure" not in codes(result)


# 3 and 4: wrapped lines, and columns that stand close ------------------------------------------------------------------------


@pytest.mark.parametrize("style", ["table{table-layout:fixed}", "table{width:60%}", "table{width:75%}"])
@pytest.mark.parametrize("place", ["top", "middle", "bottom"])
@pytest.mark.parametrize("room", [1, 2, 6])
def test_a_wrapped_description_stays_in_its_row(tmp_path, style, place, room):
    said = ["Gaji", "Caj bank", "Pindahan kepada Siti Ahmad binti Abdullah"]
    rows = [HEAD] + [[f"{n:02}/05/2026", said[n % 3], "500.00" * (n % 2), "210.00" * (1 - n % 2), "1,230.00"] for n in range(1, 11)]
    css = f"<style>{style}td,th{{padding:{room}px;vertical-align:{place}}}</style>"
    result = extract(tmp_path, pdf(css + grid(rows)), "pdf")
    assert rows_in(result) == rows or "tables_unsure" in codes(result)
    if room > 1:
        assert rows_in(result) == rows and "tables_unsure" not in codes(result)


def test_a_row_that_a_page_cuts_in_two_is_named(tmp_path):
    long = "Pindahan kepada pelanggan utama " * 9
    rows = [HEAD] + [[f"{n % 28 + 1:02}/05/2026", long, "50.00", "", "1,230.00"] for n in range(40)]
    page = FIXED + grid(rows)
    result = extract(tmp_path, pdf(page), "pdf")
    assert any(not row[0] for row in rows_in(result)) and "tables_unsure" in codes(result)


# Papers by chance that were read wrongly without a word. Now each is right or named.
PAPERS = [
    ("@page{size:A4;margin:12mm} body{font:10pt 'Liberation Serif';line-height:1.2}"
     "table{border-collapse:collapse;width:60%;}"
     "td,th{padding:3px 6px;text-align:left;vertical-align:middle} td.n{text-align:right} th.n{text-align:center} td.n,td:first-child{white-space:nowrap}tr{break-inside:avoid}",
     ["Tarikh|Butiran|Debit (RM)|Kredit (RM)",
      "01/01/2026|Pengeluaran ATM|RM3,581.53|",
      "02/01/2026|Yuran tahunan 2026 rujukan pelanggan yang panjang|RM3,279.41|"]),
    ("@page{size:A4;margin:18mm} body{font:12pt 'Liberation Serif';line-height:normal}"
     "table{border-collapse:separate;border-spacing:0;width:auto;}"
     "td,th{padding:0px 3px;text-align:left;vertical-align:bottom} td.n{text-align:right} th.n{text-align:center} td.n,td:first-child{white-space:nowrap}table{border:1pt solid #000}",
     ["Tarikh urus niaga|Butiran transaksi|Wang keluar|Wang masuk|Baki akhir",
      "01/01/2026|Caj bank|RM3,515.34||RM47,000.95",
      "02/01/2026|Caj bank|RM2,117.61||RM12,584.32"]),
    ("@page{size:A4;margin:18mm} body{font:11pt 'Liberation Serif';line-height:1.4}"
     "table{border-collapse:separate;border-spacing:0;width:100%;}"
     "td,th{padding:3px 2px;text-align:left;vertical-align:bottom} td.n{text-align:right} th.n{text-align:left} td.n,td:first-child{white-space:nowrap}tr{break-inside:avoid}tr:nth-child(5n) td{border-bottom:0.5pt solid #000}",
     ["Bil|Nama|Jawatan|Catatan",
      "1|Ahmad bin Ali|Kerani|Yuran tahunan 2026 rujukan pelanggan yang panjang sekali dan bersambung ke baris berikutnya kerana nama syarikat itu Perniagaan Seri Murni Sdn Bhd",
      "2|Kavitha a/p Muniandy|Jurutera awam|Caj bank rujukan pelanggan yang",
      "3|Ahmad bin Ali|Jurutera awam|Pindahan kepada Siti rujukan pelanggan yang panjang sekali dan bersambung"]),
    ("@page{size:A4;margin:25mm} body{font:10pt 'Liberation Sans';line-height:1.1}"
     "table{border-collapse:collapse;width:75%;}"
     "td,th{padding:0.5px 3px;text-align:left;vertical-align:middle} td.n{text-align:center} th.n{text-align:center} td.n,td:first-child{white-space:nowrap}tr:nth-child(5n) td{border-bottom:0.5pt solid #000}",
     ["Bil|Nama|Jawatan|Catatan",
      "1|Siti Nurhaliza|Kerani|Bulan 3 rujukan pelanggan yang panjang sekali dan bersambung ke baris berikutnya kerana nama syarikat itu Perniagaan Seri",
      "2|Kavitha a/p Muniandy|Pengurus|Caj perkhidmatan rujukan pelanggan yang panjang sekali dan bersambung ke baris berikutnya kerana nama syarikat itu Perniagaan Seri Murni",
      "3|Ahmad bin Ali|Kerani|Caj bank rujukan pelanggan yang panjang sekali dan bersambung ke"]),
    ("@page{size:A4;margin:18mm} body{font:11pt 'Liberation Serif';line-height:1.1}"
     "table{border-collapse:separate;border-spacing:0;width:60%;table-layout:fixed;}"
     "td,th{padding:2px 8px;text-align:left;vertical-align:middle} td.n{text-align:right} th.n{text-align:right} td.n,td:first-child{white-space:nowrap}tr{break-inside:avoid}",
     ["Tarikh urus niaga|Butiran transaksi|Wang keluar|Wang masuk|Baki akhir",
      "01/01/2026|Pengeluaran ATM|6,576.54||40,653.83",
      "02/01/2026|Caj bank rujukan pelanggan yang panjang sekali dan bersambung ke baris berikutnya kerana nama syarikat itu Perniagaan Seri Murni Sdn|1,990.78||80,938.29"]),
    ("@page{size:A4;margin:25mm} body{font:11pt 'Liberation Mono';line-height:1.4}"
     "table{border-collapse:separate;border-spacing:0;width:90%;}"
     "td,th{padding:0px 8px;text-align:left;vertical-align:baseline} td.n{text-align:right} th.n{text-align:right} td.n,td:first-child{white-space:nowrap}tr:nth-child(even) td{background:#eee}",
     ["Tarikh urus niaga|Butiran transaksi|Wang keluar|Wang masuk",
      "01/01/2026|Deposit tunai||8,528.04",
      "02/01/2026|Bayaran bil elektrik||3,389.32",
      "03/01/2026|Pengeluaran ATM|4,778.04|"]),
    ("@page{size:A4;margin:12mm} body{font:12pt 'Liberation Mono';line-height:1.2}"
     "table{border-collapse:separate;border-spacing:0;width:60%;table-layout:fixed;}"
     "td,th{padding:0px 4px;text-align:left;vertical-align:bottom} td.n{text-align:right} th.n{text-align:left} td.n,td:first-child{white-space:nowrap}",
     ["Pendapatan|RM|Potongan|RM",
      "Kerja lebih masa|7,887.89|Pinjaman|198.31",
      "Elaun pengangkutan|3,226.96|Pinjaman|401.02"]),
]


@pytest.mark.parametrize("css, rows", PAPERS)
def test_a_paper_that_is_hard_to_read_is_right_or_named(tmp_path, css, rows):
    table = [row.split("|") for row in rows]
    page = f"<style>{css}</style>{lined(table)}<p>Terima kasih kerana berurusan dengan kami.</p>"
    result = extract(tmp_path, pdf(page), "pdf")
    assert rows_in(result) == table or "tables_unsure" in codes(result)


def lined(rows: list[list[str]]) -> str:
    figures = [any(cell[-3:-2] == "." for cell in column) for column in zip(*rows, strict=True)]
    marks = [' class="n"' if figure else "" for figure in figures]
    line = ["".join(f"<{tag}{mark}>{cell}</{tag}>" for mark, cell in zip(marks, row, strict=True))
            for row, tag in zip(rows, ["th"] + ["td"] * len(rows), strict=False)]  # fmt: skip
    return "<table><tr>" + "</tr><tr>".join(line) + "</tr></table>"


@pytest.mark.parametrize("font", ["10pt 'Liberation Sans'", "9pt 'Liberation Mono'", "10pt 'Liberation Mono'"])
@pytest.mark.parametrize("width", ["60%", "75%", "100%"])
def test_the_sentence_below_a_table_is_no_row(tmp_path, font, width):
    rows = [["Bil", "Perkara", "Kuantiti", "Harga", "Jumlah"]]
    rows += [[f"{n}", ["Gaji", "Caj perkhidmatan rujukan"][n % 2], "17", "328.85", "3,560.07"] for n in range(1, 11)]
    css = f"<style>body{{font:{font}}}table{{width:{width};border-spacing:0}}td,th{{padding:3px 6px}}.n{{text-align:right}}</style>"
    result = extract(tmp_path, pdf(css + lined(rows) + "<p>Terima kasih kerana berurusan dengan kami.</p>"), "pdf")
    assert rows_in(result) == rows and "tables_unsure" not in codes(result)


# 5: answers beside a sign ----------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("source, line, good", [
    ("Saya setuju", "No (I disagree)", False), ("Saya setuju", "No [I disagree]", False), ("Saya setuju", "I disagree (no)", False),
    ("Saya setuju", "I decline", False), ("Saya setuju", "I refuse", False), ("I agree", "Saya enggan", False),
    ("I agree", "Saya menolak", False), ("I am willing", "Saya tidak bersedia", False), ("Saya setuju", "Yes (I agree)", True),
    ("Saya tidak setuju", "No (I disagree)", True), ("Saya enggan", "I refuse", True), ("Saya menolak", "I decline", True),
    ("Saya tidak bersedia", "I am not willing", True),
])  # fmt: skip
def test_c36_brackets_and_words_of_refusal(source, line, good):
    assert _bound("☑ " + line, "☑ " + source, lambda a, b: numbers_differ(a, b, "en")) == good
    assert ticks_to_compare("☑ " + line, "☑ " + source) != good


def test_c36_an_answer_in_other_words_is_to_be_compared():
    assert ticks_to_compare("☑ I would rather wait", "☑ Saya setuju")
    assert not ticks_to_compare("☑ Ali", "☑ Ali") and not ticks_to_compare("I would rather wait", "Saya setuju")


# 6 to 8: figures of a translation ----------------------------------------------------------------------------------------------


@pytest.mark.parametrize("source, line, differs", [
    ("Bayaran  500  1000", "Payment  1000  500", True), ("Bayaran  500,00  1000,00", "Payment  1000,00  500,00", True),
    ("Bayaran  500  1000", "Payment  500  1000", False), ("Dia ada 500 dan 1000", "He has 1000 and 500", False),
    ("Saya hantar 1 surat kepada seorang pegawai.", "I sent letters to an officer.", True),
    ("Saya hantar 1 surat kepada seorang pegawai.", "I sent a letter to an officer.", False),
    ("Saya hantar 1 surat kepada seorang pegawai.", "I sent 1 letter to an officer.", False),
    ("S12: Jam 9 pagi", "Q12: 9 am", False), ("J12: Jam 9 pagi", "A12: 9 am", False), ("S12: Jam 9 pagi", "Q12: 9 pm", True),
    ("S12: Jam 9 pagi", "Q13: 9 am", True), ("S12: Bila?", "A12: When?", True),
])  # fmt: skip
def test_figures_that_differ_and_that_do_not(source, line, differs):
    assert numbers_differ(source, line, "en") == differs
