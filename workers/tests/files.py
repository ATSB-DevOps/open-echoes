"""Office, PDF and picture files made in code."""

from __future__ import annotations

import io
import zipfile

from docx import Document
from docx.oxml import OxmlElement, parse_xml
from docx.oxml.ns import qn
from docx.shared import RGBColor
from openpyxl import Workbook
from openpyxl.styles import Font
from openpyxl.worksheet.table import Table
from PIL import Image, ImageDraw
from pptx import Presentation
from pptx.util import Inches

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"


def field(paragraph, code: str, result: str) -> None:
    for kind, text in (("begin", ""), ("code", code), ("separate", ""), ("text", result), ("end", "")):
        run = paragraph.add_run()
        if kind == "code":
            node = OxmlElement("w:instrText")
            node.text = text
            run._r.append(node)
        elif kind == "text":
            run.text = text
        else:
            node = OxmlElement("w:fldChar")
            node.set(qn("w:fldCharType"), kind)
            run._r.append(node)


def link(paragraph, text: str) -> None:
    target = paragraph.part.relate_to(
        "https://example.test/", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink", is_external=True
    )
    paragraph._p.append(
        parse_xml(
            f'<w:hyperlink xmlns:w="{W}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" '
            f'r:id="{target}"><w:r><w:rPr><w:color w:val="0000FF"/></w:rPr><w:t>{text}</w:t></w:r></w:hyperlink>'
        )
    )


def docx() -> bytes:
    doc = Document()
    doc.add_heading("Interview notes", 1)
    p = doc.add_paragraph("The witness ")
    p.add_run("did not").bold = True
    p.add_run(" sign the ")
    red = p.add_run("second letter")
    red.italic = True
    red.font.color.rgb = RGBColor(0xC0, 0, 0)
    p.add_run(" that day.")
    p = doc.add_paragraph("See the ")
    link(p, "policy page")
    p.add_run(" and page ")
    field(p, "PAGE", "7")
    p.add_run(" of the file.")
    p = doc.add_paragraph("First line")
    p.add_run().add_break()
    p.add_run("after the break")
    doc.add_paragraph("2,450.00")
    doc.add_paragraph("INV-2024-001")
    table = doc.add_table(rows=2, cols=2)
    table.style = "Table Grid"
    for r, row in enumerate((("Name", "Amount"), ("Total paid", "1,200"))):
        for c, text in enumerate(row):
            table.cell(r, c).text = text
    table.cell(1, 0).paragraphs[0].runs[0].bold = True
    doc.sections[0].header.paragraphs[0].text = "Strictly confidential"
    footer = doc.sections[0].footer.paragraphs[0]
    footer.add_run("Page ")
    field(footer, "PAGE", "1")
    out = io.BytesIO()
    doc.save(out)
    return out.getvalue()


def pptx() -> bytes:
    deck = Presentation()
    slide = deck.slides.add_slide(deck.slide_layouts[1])
    slide.shapes.title.text = "Case overview"
    frame = slide.placeholders[1].text_frame
    frame.text = "Money moved "
    run = frame.paragraphs[0].add_run()
    run.text = "twice"
    run.font.bold = True
    table = slide.shapes.add_table(2, 2, Inches(1), Inches(4), Inches(5), Inches(1)).table
    table.cell(0, 0).text = "Account"
    table.cell(0, 1).text = "Balance"
    table.cell(1, 0).text = "Savings"
    table.cell(1, 1).text = "900"
    slide.notes_slide.notes_text_frame.text = "Ask about the director"
    group = slide.shapes.add_group_shape()
    group.shapes.add_textbox(0, 0, Inches(1), Inches(1)).text_frame.text = "Inside a group"
    out = io.BytesIO()
    deck.save(out)
    return out.getvalue()


def xlsx(structured: bool = False) -> bytes:
    book = Workbook()
    sheet = book.active
    sheet.title = "Payments"
    for row in (["Description", "Amount", "Status"], ["Office rent", 1200.5, "Yes"], ["Legal fees", 800, "No"]):
        sheet.append(row)
    sheet["A1"].font = Font(bold=True, color="FF0000")
    sheet["A5"], sheet["B5"] = "Total", "=SUM(B2:B3)"
    sheet["B6"] = '=COUNTIF(C2:C3,"Yes")'
    sheet["C5"] = "=SUM(Data[Amount])" if structured else "=A2"
    sheet["A7"] = "INV-2024-001"
    sheet["B2"].number_format = "#,##0.00"
    sheet.add_table(Table(displayName="Data", ref="A1:C3"))
    sheet.column_dimensions["A"].width = 33
    other = book.create_sheet("Notes")
    other["B2"] = "Office rent"
    other["B3"] = "Checked by the auditor"
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


def replace(data: bytes, changes: dict[str, bytes | None]) -> bytes:
    """A copy of a zip file with parts changed, added or removed."""
    out = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(data)) as source, zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as target:
        names = source.namelist()
        for name in names:
            if name not in changes:
                target.writestr(name, source.read(name))
        for name, content in changes.items():
            if content is not None:
                target.writestr(name, content)
    return out.getvalue()


def part(data: bytes, name: str) -> bytes:
    with zipfile.ZipFile(io.BytesIO(data)) as source:
        return source.read(name)


def picture(text: str = "SCANNED LETTER", kind: str = "PNG") -> bytes:
    image = Image.new("RGB", (900, 500), "white")
    ImageDraw.Draw(image).text((60, 200), text, fill="black", font_size=60)
    out = io.BytesIO()
    image.save(out, kind)
    return out.getvalue()


def pdf(*pages: list[str] | None) -> bytes:
    """A simple PDF. None gives a page that holds only a picture."""
    import base64
    import subprocess
    import sys

    html = "<style>@page{size:A4;margin:25mm} p{font:12pt 'Noto Sans','Noto Sans Tamil','Noto Sans CJK SC';margin:0 0 9mm}"
    html += " section{break-after:page}</style>"
    for page in pages:
        if page is None:
            data = base64.b64encode(picture()).decode()
            html += f"<section><img src='data:image/png;base64,{data}' style='width:150mm'></section>"
        else:
            html += "<section>" + "".join(f"<p>{p}</p>" for p in page) + "</section>"
    # In a process of its own: other tests load the text layer repair of Echoes, which files from outside do not have.
    code = "import sys, weasyprint; sys.stdout.buffer.write(weasyprint.HTML(string=sys.stdin.read()).write_pdf())"
    return subprocess.run([sys.executable, "-c", code], input=html.encode(), capture_output=True, check=True).stdout
