"""Tables of a PDF come out row by row, with their cells, and small raised figures stay apart from the figure before them."""

from __future__ import annotations

import io
import random
import subprocess
import sys

import pytest
from docx import Document
from test_render import text_of

from echoes_worker.documents.tables import cells_of, escaped, plain
from echoes_worker.llm.translate import numbers_differ
from echoes_worker.render.ops import _cells

STYLE = """<style>@page{size:A4;margin:18mm} body{font:10pt 'Liberation Serif'} table{border-collapse:collapse;margin:6mm 0;width:100%}
td,th{padding:3px 6px;text-align:left;vertical-align:top} .n{text-align:right} .ruled td,.ruled th{border:0.6pt solid #000}</style>"""
WORDS = [
    "Deposit tunai",
    "Pengeluaran ATM",
    "Pindahan kepada Siti",
    "Caj perkhidmatan",
    "Bayaran bil elektrik",
    "Gaji bulan Mac",
    "Cek dijelaskan",
]
HEAD = ["Tarikh", "Butiran", "Debit", "Kredit", "Baki"]


def pdf(html: str) -> bytes:
    code = "import sys, weasyprint; sys.stdout.buffer.write(weasyprint.HTML(string=sys.stdin.read()).write_pdf())"
    return subprocess.run([sys.executable, "-c", code], input=(STYLE + html).encode(), capture_output=True, check=True).stdout


def grid(rows: list[list[str]], *, ruled: bool = False, head: bool = True, right: tuple[int, ...] = (2, 3, 4)) -> str:
    def line(cells: list[str], tag: str) -> str:
        return "<tr>" + "".join(f"<{tag}{' class=n' if n in right else ''}>{c}</{tag}>" for n, c in enumerate(cells)) + "</tr>"

    start = "<thead>" + line(rows[0], "th") + "</thead>" if head else ""
    return f"<table class='{'ruled' if ruled else ''}'>{start}" + "".join(line(r, "td") for r in rows[head:]) + "</table>"


def account(seed: int, count: int) -> list[list[str]]:
    rnd, rows = random.Random(seed), [HEAD]
    for n in range(count):
        amount, takes = f"{rnd.randint(1, 9999):,}.{rnd.randint(0, 99):02}", rnd.random() < 0.5
        said = rnd.choice(WORDS) + (
            " rujukan pelanggan yang panjang sekali dan bersambung ke baris kedua" if rnd.random() < 0.2 else ""
        )
        left = f"{rnd.randint(1, 99999):,}.{rnd.randint(0, 99):02}"
        rows.append([f"{n % 28 + 1:02}/03/2026", said, amount if takes else "", "" if takes else amount, left])
    return rows


@pytest.fixture
def read(api, run):
    def of(data: bytes, name: str = "kertas.pdf") -> dict:
        api.on.setdefault("ocr", lambda data, count: {"blocks": [], "language": "ms"})
        return run("ingest_document", {"item": api.item(data, name), "source_blob_id": api.blob(data)})

    return of


def rows_of(result: dict) -> list[list[str]]:
    return [cells_of(s["text"]) for s in result["segments"] if "/r" in s["locator"]]


def codes(result: dict) -> dict:
    return {w["code"]: w["params"] for w in result["warnings"]}


@pytest.mark.parametrize("ruled", [False, True])
@pytest.mark.parametrize("seed", [101, 202, 303])
def test_each_row_with_its_cells_and_the_empty_ones(read, seed, ruled):
    rows = account(seed, 16)
    result = read(pdf("<h1>Penyata akaun</h1><p>Sila semak penyata ini.</p>" + grid(rows, ruled=ruled) + "<p>Terima kasih.</p>"))
    assert rows_of(result) == rows
    places = [s["locator"].split("@")[0] for s in result["segments"]]
    assert places == ["page1/p1", "page1/p2", *(f"page1/t1/r{n}" for n in range(1, 18)), "page1/p3"]
    assert "tables_unsure" not in codes(result)


def test_two_tables_beside_each_other_and_a_form(read):
    form = [
        ["Nama", "Tan Mei Ling"],
        ["No. akaun", "1234-5678-9012"],
        ["Alamat", "No. 12, Jalan Perdana"],
        ["Baki", "RM3,290.00"],
    ]
    text = "\n".join(s["text"] for s in read(pdf(grid(form, head=False, right=())))["segments"])
    assert text.split("\n") == [" | ".join(row) for row in form]
    left = [["Pendapatan", "RM"], ["Gaji pokok", "4,500.00"], ["Elaun", "350.00"], ["Jumlah", "4,850.00"]]
    other = [["Potongan", "RM"], ["KWSP", "495.00"], ["PERKESO", "19.75"], ["Jumlah", "514.75"]]
    beside = "<div style='display:flex;gap:20mm'><div style='flex:1'>{}</div><div style='flex:1'>{}</div></div>"
    text = "\n".join(s["text"] for s in read(pdf(beside.format(grid(left, right=(1,)), grid(other, right=(1,)))))["segments"])
    for a, b in zip(left, other, strict=True):  # in one table or in two, but never one column after the other
        assert " | ".join(a) in text and " | ".join(b) in text


def test_a_table_that_goes_on_over_the_page(read):
    rows = account(7, 90)
    result = read(pdf(grid(rows)))  # the head stands on each page
    assert [row for row in rows_of(result) if row != HEAD] == rows[1:] and rows_of(result).count(HEAD) > 1
    assert "table_continues" not in codes(result)
    result = read(pdf(grid(rows).replace("<thead>", "").replace("</thead>", "")))
    assert rows_of(result) == rows and codes(result)["table_continues"]["pages"][0] == 2


@pytest.mark.parametrize("seed", range(6))
def test_an_article_in_two_columns_is_no_table(read, seed):
    rnd = random.Random(seed)
    words = [
        "syarikat",
        "itu",
        "telah",
        "membayar",
        "semua",
        "tuntutan",
        "pada",
        "bulan",
        "lepas",
        "kerana",
        "pekerja",
        "di",
        "bahagian",
        "kewangan",
        "bekerja",
        "lebih",
        "masa",
    ]
    texts = [" ".join(rnd.choices(words, k=rnd.randint(25, 60))).capitalize() + "." for _ in range(8)]
    result = read(pdf("<div style='columns:2;column-gap:8mm'>" + "".join(f"<p>{t}</p>" for t in texts) + "</div>"))
    assert not rows_of(result)
    text = " ".join(s["text"] for s in result["segments"])
    assert sum(t in text for t in texts) >= 7  # one can go on in the next column


def test_a_printed_bar_is_no_border(read):
    assert cells_of(escaped("A|B") + " |  | C") == ["A\\|B", "", "C"] and plain("A\\|B") == "A|B"
    rows = [["Kod", "Butiran", "Jumlah"], ["1", "Pili | paip", "20.00"], ["2", "Skru", "3.50"], ["3", "Cat", "41.00"]]
    texts = [s["text"] for s in read(pdf(grid(rows, right=(2,))))["segments"]]
    assert texts[1] == "1 | Pili \\| paip | 20.00" and texts[2] == "2 | Skru | 3.50"


def test_cells_are_translated_one_by_one(api, run):
    sent = []

    def answer(data, count):
        sent.extend(s["text"] for s in data["segments"])
        return {"segments": [{"id": s["id"], "text": s["text"].replace("Pili | paip", "Tap | pipe")} for s in data["segments"]]}

    api.on["translate"] = answer
    row = "05/03/2026 | Pili \\| paip |  | 500.00"
    result = run("translate", {"segments": [{"id": "a", "text": row}], "target_language": "en"})
    assert sent == ["Pili | paip"] and result["segments"][0]["text"] == "05/03/2026 | Tap \\| pipe |  | 500.00"
    assert result["numbers_differ"] == []
    assert numbers_differ("Caj | 5.00 | ", "Fee |  | 5.00", "en") and not numbers_differ("Caj | 5.00 | ", "Fee | 5.00 | ", "en")


def test_the_translated_document_shows_cells_and_never_moves_them(api, run, show):
    api.on["ocr"] = lambda data, count: {"blocks": [], "language": "ms"}
    api.on["translate"] = lambda data, count: {"segments": [{"id": s["id"], "text": s["text"].upper()} for s in data["segments"]]}
    source = pdf(grid(account(5, 5)))
    context = {"item": api.item(source, "penyata.pdf"), "source_blob_id": api.blob(source), "target_language": "en"}
    text = text_of(api.blobs[run("translate_file", context)["blob_id"]])
    assert "|" not in text and "TARIKH" in text
    texts = [" | ".join(row) for row in account(5, 5)]
    rows = [{"locator": f"page1/t1/r{n}", "source": text, "translation": text} for n, text in enumerate(texts, 1)]
    assert all(_cells(rows))
    rows[1]["translation"] = "a person | wrote this"
    rows[2]["source"] = rows[2]["translation"] = "one | two"
    assert [bool(cells) for cells in _cells(rows)] == [True, False, False, True, True, True]


SUPER = "<p>Hutang ialah RM12,000<sup>1</sup> dan faedah 8%<sup>2</sup> pada 1<sup>st</sup> Mac.</p>"


def test_a_raised_figure_is_no_digit_of_the_amount(read):
    wanted = "Hutang ialah RM12,000^1 dan faedah 8%^2 pada 1st Mac."
    assert read(pdf(SUPER))["segments"][0]["text"] == wanted
    small = SUPER.replace("<sup>", "<span style='font-size:6pt;vertical-align:3pt'>").replace("</sup>", "</span>")
    assert read(pdf(small))["segments"][0]["text"] == wanted
    page = f"<!DOCTYPE html><html><body>{SUPER}</body></html>".encode()
    assert read(page, "surat.html")["segments"][0]["text"] == wanted
    document = Document()
    paragraph = document.add_paragraph("Hutang ialah RM12,000")
    paragraph.add_run("1").font.superscript = True
    paragraph.add_run(" sahaja")
    data = io.BytesIO()
    document.save(data)
    assert read(data.getvalue(), "surat.docx")["segments"][0]["text"] == "Hutang ialah RM12,000^1 sahaja"


@pytest.mark.parametrize("name", ["surat.docx", "surat.html"])
def test_the_sign_does_not_get_into_a_translated_file(api, run, name):
    api.on["translate"] = lambda data, count: {
        "segments": [{"id": s["id"], "text": s["text"].replace("Hutang", "Debt")} for s in data["segments"]]
    }
    if name.endswith("html"):
        source = f"<!DOCTYPE html><html><body>{SUPER}</body></html>".encode()
    else:
        document, data = Document(), io.BytesIO()
        document.add_paragraph("Hutang RM12,000").add_run("1").font.superscript = True
        document.save(data)
        source = data.getvalue()
    context = {"item": api.item(source, name), "source_blob_id": api.blob(source), "target_language": "en"}
    made = api.blobs[run("translate_file", context)["blob_id"]]
    if name.endswith("html"):
        assert "Debt" in made.decode() and "RM12,000<sup>1</sup>" in made.decode() and "^" not in made.decode()
    else:
        (paragraph,) = Document(io.BytesIO(made)).paragraphs
        assert paragraph.text == "Debt RM12,0001" and paragraph.runs[-1].font.superscript


def test_a_scan_gives_the_same_rows(api, run):
    import files

    api.on["ocr"] = lambda data, count: {
        "blocks": [{"text": "Tarikh | Debit | Kredit"}, {"text": "05/03/2026 |  | 500.00"}],
        "language": "ms",
    }
    data = files.picture()
    item = {**api.item(data, "imbasan.png", "image/png"), "kind": "image"}
    result = run("ingest_document", {"item": item, "source_blob_id": api.blob(data)})
    assert [cells_of(s["text"]) for s in result["segments"]] == [["Tarikh", "Debit", "Kredit"], ["05/03/2026", "", "500.00"]]
