"""Reading, tried on files that a generator makes. Every place of a format in which something can be seen gets a word of its own.
In every other file the words are numbers. Each must come out, or a warning must name that kind of place. Then the file is damaged in one spot: no word may go without a
serious warning. Last the words go through a translation back into the file, where each has to stand once.
The seed is fixed. ECHOES_SEED and ECHOES_ROUNDS try others."""

from __future__ import annotations

import base64
import html
import io
import json
import os
import random
import re
import zipfile

import files
import pytest
import xlsxwriter
from docx import Document
from docx.oxml import parse_xml
from docx.shared import Pt
from PIL import Image, ImageDraw
from pptx import Presentation
from pptx.chart.data import CategoryChartData
from pptx.enum.chart import XL_CHART_TYPE
from pptx.util import Inches
from test_audit import outside_pdf
from test_unread import raw_pdf, widget

from echoes_worker.documents import ops
from echoes_worker.documents.html import load
from echoes_worker.documents.looks import Looks

SEED, ROUNDS = int(os.environ.get("ECHOES_SEED", "20261227")), int(os.environ.get("ECHOES_ROUNDS", "3"))
DAMAGED = 40 * ROUNDS  # variants of each format
W = f'xmlns:w="{files.W}"'
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
KINDS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
SAID, PICTURE = "said", "picture"  # it must come out as text, or reach the model as a picture


class Maker:
    """Hands out words and remembers where each one went."""

    def __init__(self, seed: int, figures: bool = False) -> None:
        self.random, self.figures = random.Random(seed), figures
        self.places: dict[str, tuple[str, str]] = {}  # word: the place, and what has to become of it
        self.colours: dict[str, tuple[int, int, int]] = {}
        self.stamps: dict[str, bytes] = {}
        self.named: set[str] = set()  # warnings that the file has to carry, whatever its words

    def __call__(self, place: str, wanted: str = SAID) -> str:
        r = self.random
        word = ""
        while not word or word in self.places:
            letters = (r.choice("bdgjklmnprst") + r.choice("aeiou") for _ in range(5))
            word = str(r.randrange(10**8, 10**9)) if self.figures else "".join(letters).capitalize()
        self.places[word] = (place, wanted)
        return word

    def stamp(self, place: str) -> bytes:
        """Letters of one colour on another that is just as bright: red on green, and so on."""
        r, word = self.random, self(place, PICTURE)
        while True:
            back, front = (tuple(r.randrange(256) for _ in range(3)) for _ in range(2))
            bright = [Image.new("RGB", (1, 1), c).convert("L").getpixel((0, 0)) for c in (back, front)]
            far = max(abs(a - b) for a, b in zip(back, front, strict=True)) > 90
            known = [*self.colours.values(), (255, 255, 255), (0, 0, 0)]
            if abs(bright[0] - bright[1]) < 3 and far and all(max(abs(a - b) for a, b in zip(front, k, strict=True)) > 30 for k in known):
                break
        image = Image.new("RGB", (400, 90), back)
        ImageDraw.Draw(image).text((20, 10), word, fill=front, font_size=60)
        self.colours[word] = front
        out = io.BytesIO()
        image.save(out, "PNG")
        self.stamps[word] = out.getvalue()
        return out.getvalue()


def made_docx(m: Maker) -> bytes:
    doc = Document()
    doc.add_heading(m("heading"), 1)
    p = doc.add_paragraph(m("paragraph") + " ")
    p.add_run(m("bold run")).bold = True
    p.add_run(" ")
    files.link(p, m("link"))
    files.field(p, "REF x", m("field"))
    doc.add_paragraph(m("struck")).runs[0].font.strike = True
    doc.add_paragraph(m("hidden")).runs[0].font.hidden = True
    table = doc.add_table(rows=1, cols=2)
    table.cell(0, 0).text = m("table")
    table.cell(0, 1).add_table(rows=1, cols=1).cell(0, 0).text = m("table in a table")
    section = doc.sections[0]
    section.header.paragraphs[0].text, section.footer.paragraphs[0].text = m("header"), m("footer")
    section.different_first_page_header_footer = True
    section.first_page_header.paragraphs[0].text = m("header of the first page")
    said = {name: m(name) for name in ("inserted", "deleted", "content control", "text box", "old text box", "ruby", "drop-down", "equation")}
    drawn, form = m("word drawing"), "<w:fldChar w:fldCharType='{}'/>"
    for body in (
        f"<w:p {W}><w:ins w:id='1' w:author='a'><w:r><w:t>{said['inserted']}</w:t></w:r></w:ins><w:del w:id='2' w:author='a'><w:r>"
        f"<w:delText>{said['deleted']}</w:delText></w:r></w:del></w:p>",
        f"<w:sdt {W}><w:sdtContent><w:p><w:r><w:t>{said['content control']}</w:t></w:r></w:p></w:sdtContent></w:sdt>",
        f"<w:p {W}><w:r><w:pict><v:shape xmlns:v='urn:schemas-microsoft-com:vml'><v:textbox><w:txbxContent><w:p><w:r><w:t>{said['old text box']}"
        "</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>",
        f"<w:p {W}><w:r><w:pict><v:shape xmlns:v='urn:schemas-microsoft-com:vml'><v:textpath string='{drawn}'/></v:shape></w:pict></w:r></w:p>",
        f"<w:p {W}><w:r><w:ruby><w:rt><w:r><w:t>a</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>{said['ruby']}</w:t></w:r></w:rubyBase></w:ruby></w:r></w:p>",
        f"<w:p {W}><w:r><w:fldChar w:fldCharType='begin'><w:ffData><w:ddList><w:result w:val='1'/><w:listEntry w:val='Pilih'/>"
        f"<w:listEntry w:val='{said['drop-down']}'/></w:ddList></w:ffData></w:fldChar></w:r><w:r><w:instrText> FORMDROPDOWN </w:instrText></w:r>"
        f"<w:r>{form.format('end')}</w:r></w:p>",
        f"<w:p {W}><m:oMath xmlns:m='http://schemas.openxmlformats.org/officeDocument/2006/math'><m:r><m:t>{said['equation']}</m:t></m:r></m:oMath></w:p>",
        f"<w:p {W}><w:r><w:pict><v:rect xmlns:v='urn:schemas-microsoft-com:vml'><v:textbox><w:txbxContent><w:p><w:r><w:t>{said['text box']}"
        "</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict></w:r></w:p>",
    ):
        doc.element.body.insert_element_before(parse_xml(body), "w:sectPr")
    doc.add_picture(io.BytesIO(m.stamp("stamp")), width=Pt(200))
    doc.inline_shapes[0]._inline.docPr.set("descr", m("alternative text", "descriptions_not_read"))
    doc.add_paragraph(m("numbered paragraph"), style="List Number")
    out = io.BytesIO()
    doc.save(out)
    data = out.getvalue()
    note = "<w:{0} w:id='7'><w:p><w:r><w:t>{1}</w:t></w:r></w:p></w:{0}>"
    more, links, types = {}, "", ""
    for n, (part, one) in enumerate((("footnotes", "footnote"), ("endnotes", "endnote"), ("comments", "comment"))):
        more[f"word/{part}.xml"] = f"<w:{part} {W}>{note.format(one, m(one))}</w:{part}>".encode()
        links += f'<Relationship Id="rIdx{n}" Type="{KINDS}/{part}" Target="{part}.xml"/>'
        types += f'<Override PartName="/word/{part}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{part}+xml"/>'
    numbering = files.part(data, "word/numbering.xml").decode()
    more["word/numbering.xml"] = numbering.replace('w:lvlText w:val="%1."', f'w:lvlText w:val="{m("word of a list", "text_not_read")} %1."').encode()
    return _with(data, more, links, types, "word/_rels/document.xml.rels")


def _with(data: bytes, more: dict, links: str, types: str, rels: str) -> bytes:
    return files.replace(data, {
        **more, rels: files.part(data, rels).decode().replace("</Relationships>", links + "</Relationships>").encode(),
        "[Content_Types].xml": files.part(data, "[Content_Types].xml").decode().replace("</Types>", types + "</Types>").encode(),
    })  # fmt: skip


def made_pptx(m: Maker) -> bytes:
    deck = Presentation()
    slide = deck.slides.add_slide(deck.slide_layouts[1])
    slide.shapes.title.text, slide.placeholders[1].text_frame.text = m("title"), m("body")
    slide.shapes.add_table(1, 1, Inches(1), Inches(4), Inches(5), Inches(1)).table.cell(0, 0).text = m("table")
    slide.shapes.add_group_shape().shapes.add_textbox(0, 0, Inches(1), Inches(1)).text_frame.text = m("group")
    slide.notes_slide.notes_text_frame.text = m("notes")
    data = CategoryChartData()
    data.categories = [m("chart category")]
    data.add_series(m("chart series"), (5,))
    chart = slide.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, Inches(1), Inches(2), Inches(5), Inches(3), data).chart
    chart.has_title = True
    chart.chart_title.text_frame.text = m("chart title")
    picture = slide.shapes.add_picture(io.BytesIO(m.stamp("stamp")), 0, 0)
    picture._element.nvPicPr.cNvPr.set("descr", m("alternative text", "descriptions_not_read"))
    hidden = deck.slides.add_slide(deck.slide_layouts[5])
    hidden.shapes.title.text = m("hidden slide")
    hidden._element.set("show", "0")
    out = io.BytesIO()
    deck.save(out)
    made = out.getvalue()
    box = '<p:sp><p:nvSpPr><p:cNvPr id="{0}" name="x"/><p:cNvSpPr/><p:nvPr>{1}</p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>{2}</a:t></a:r></a:p></p:txBody></p:sp>'
    more = {}
    for name, extra in {
        "ppt/slideLayouts/slideLayout2.xml": box.format(90, "", m("layout")), "ppt/slideMasters/slideMaster1.xml": box.format(91, "", m("master")),
        "ppt/slides/slide1.xml": box.format(92, '<p:ph type="dt" idx="10"/>', m("date")) + box.format(93, '<p:ph type="ftr" idx="11"/>', m("footer")),
        "ppt/notesSlides/notesSlide1.xml": box.format(94, '<p:ph type="hdr" idx="12"/>', m("header of the notes")),
    }.items():  # fmt: skip
        more[name] = files.part(made, name).decode().replace("</p:spTree>", extra + "</p:spTree>").encode()
    space = 'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"'
    more["ppt/comments/comment1.xml"] = f'<p:cmLst {space}><p:cm authorId="0" idx="1"><p:text>{m("comment")}</p:text></p:cm></p:cmLst>'.encode()
    links = f'<Relationship Id="rIdx1" Type="{KINDS}/comments" Target="../comments/comment1.xml"/>'
    types = '<Override PartName="/ppt/comments/comment1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.comments+xml"/>'
    return _with(made, more, links, types, "ppt/slides/_rels/slide1.xml.rels")


def made_xlsx(m: Maker) -> bytes:
    out = io.BytesIO()
    book = xlsxwriter.Workbook(out)
    sheet = book.add_worksheet(m("sheet name"))
    sheet.write("A1", m("cell"))
    sheet.write_rich_string("A2", "x ", book.add_format({"bold": True}), m("rich text"), " y")
    sheet.write_formula("A3", '="x"', None, m("result of a formula"))
    sheet.write("A4", m("struck"), book.add_format({"font_strikeout": True}))
    sheet.write("A5", m("hidden row"))
    sheet.set_row(4, None, None, {"hidden": True})
    sheet.write_number("A6", 5, book.add_format({"num_format": f'0 "{m("word of a number format")}"'}))
    sheet.write_comment("B1", m("comment"))
    sheet.insert_textbox("D2", m("text box"))
    sheet.set_header("&L&\"Arial,Bold\"" + m("header") + "&R&P")
    sheet.set_footer("&C" + m("footer"))
    sheet.data_validation("C1", {"validate": "any", "input_title": "x", "input_message": m("hint", "descriptions_not_read")})
    chart = book.add_chart({"type": "column"})
    chart.add_series({"name": m("chart series"), "values": "=Lain!$A$2:$A$2"})
    chart.set_title({"name": m("chart title")})
    sheet.insert_chart("D9", chart)
    sheet.insert_image("D30", "a.png", {"image_data": io.BytesIO(m.stamp("stamp")), "description": m("alternative text", "descriptions_not_read")})
    other = book.add_worksheet("Lain")
    other.write("A1", m("second sheet"))
    other.write("A2", 7)
    chartsheet = book.add_chartsheet()
    more = book.add_chart({"type": "line"})
    more.add_series({"name": m("chart on its own sheet"), "values": "=Lain!$A$2:$A$2"})
    chartsheet.set_chart(more)
    book.close()
    return out.getvalue()


def made_html(m: Maker) -> bytes:
    stamp = base64.b64encode(m.stamp("stamp")).decode()
    behind = base64.b64encode(m.stamp("picture behind the text")).decode()
    m.named.add("looks_not_decided")
    return f"""<!DOCTYPE html><html><head><meta charset="utf-8"><title>{m("title", "descriptions_not_read")}</title>
<style>.x::before {{ content: "{m("style sheet", "looks_not_decided")}" }} .gone {{ display: none }}</style></head><body>
<header>{m("header")}</header>
<p class="x">{m("paragraph")} <b>{m("bold")}</b> <a href="/x">{m("link")}</a> {m("tail")}</p>
<div>{m("loose text")}<p>{m("nested")}</p>{m("text behind a block")}</div>
<table><caption>{m("caption")}</caption><tr><th>{m("table head")}</th><td>{m("table")}</td></tr></table>
<ol><li>{m("list")}</li></ol><dl><dt>{m("term")}</dt><dd>{m("definition")}</dd></dl>
<form><label>Negeri <select><option value="1">Pilih</option><option label="{m("option label")}" selected value="2"></option></select></label>
<select><optgroup label="x"><option selected>{m("option")}</option></optgroup></select>
<label>Nota <textarea>{m("text field")}</textarea></label> <input value="{m("input")}">
<input placeholder="{m("placeholder", "descriptions_not_read")}"><button>{m("button")}</button><input type="submit" value="{m("caption of a button", "descriptions_not_read")}">
<fieldset><legend>{m("legend")}</legend><label><input type="checkbox" checked> {m("ticked")}</label></fieldset></form>
<p class="gone">{m("hidden by style")}</p><p hidden>{m("hidden")}</p><noscript><p>{m("without scripts")}</p></noscript>
<p style="{m.random.choice(['color:transparent', 'color:#fff0', 'opacity:0', 'font-size:0.01em', 'margin-left:-99em'])}">{m("transparent word")}</p>
<pre>{m("code")}</pre><s>{m("struck")}</s><details><summary>{m("summary")}</summary>{m("details")}</details>
<svg width="90" height="20"><text x="1" y="9">{m("drawing")}</text></svg><strange-tag>{m("unknown element")}</strange-tag>
<img src="data:image/png;base64,{stamp}" alt="{m("alternative text", "descriptions_not_read")}">
<div style="background-image:url(data:image/png;base64,{behind})">x</div>
<iframe src="https://example.test/">{m("frame", "embedded_content_skipped")}</iframe><footer>{m("footer")}</footer></body></html>""".encode()


def made_pdf(m: Maker) -> bytes:
    stamp = base64.b64encode(m.stamp("stamp")).decode()
    return outside_pdf(f"""<style>@page {{ size: A4; margin: 25mm; @top-center {{ content: "{m("header")}" }} @bottom-center {{ content: "{m("footer")}" }} }}
.white {{ color: white }} .up {{ transform: rotate(-90deg); position: absolute; left: 0; top: 160mm }}</style><h1>{m("heading")}</h1><p>{m("paragraph")}
<b>{m("bold")}</b> <a href="https://example.test/">{m("link")}</a></p><table border=1><tr><td>{m("table")}</td><td>{m("table")}</td></tr></table>
<ul><li>{m("list")}</li></ul><p><s>{m("struck")}</s></p><p class=white>{m("white on white")}</p><p style="font-size:4pt">{m("small print")}</p>
<img src="data:image/png;base64,{stamp}" style="width:80mm"><p class=up>{m("upright")}</p><p style="page-break-before:always">{m("second page")}</p>""")


def made_marks(m: Maker) -> bytes:
    """A page on which something is drawn by hand: a ring around a word, or a box of any size that stands far from every word."""
    r = m.random
    m.named.add("marks_not_decided")
    line = f"{r.choice(['1px', '2px'])} {r.choice(['solid', 'dashed'])} {r.choice(['black', 'red', 'blue'])}"
    shape = f"display:inline-block;border:{line};margin-left:{r.randrange(0, 300)}px"
    ring = f"<span style='{shape};padding:4px 9px;border-radius:50%'>{{}}</span>"
    box = f"<span style='{shape};width:{r.randrange(9, 60)}px;height:{r.randrange(9, 30)}px'></span>"
    return outside_pdf(f"<h3>{m('heading')}</h3><p>{m('paragraph')} {box if r.random() < 0.4 else ring.format(m('word in a ring'))}</p><p>{m('second paragraph')}</p>")


def made_run(m: Maker, kind: str) -> bytes:
    """Subtitles of which one or two have no empty line behind them, and words that can be taken for the next number."""
    m.named.add("cues_damaged")
    blocks = made_cues(m, kind).decode().split("\n\n")
    at = m.random.randrange(len(blocks) - 5, len(blocks))
    return ("\n\n".join(blocks[:at]) + "\n" + "\n\n".join(blocks[at:])).encode()


def made_form(m: Maker) -> bytes:
    return raw_pdf([
        widget(0, f"/FT /Tx /T (a) /TU ({m('label')}) /V ({m('field')})"),
        widget(1, f"/FT /Ch /Ff 131072 /T (b) /Opt [[(1) ({m('option label')})] [(2) (Lain)]] /V (1)"),
        widget(2, f"/FT /Btn /T (c) /TU ({m('label of a ticked box')}) /V /Yes /AS /Yes"),
        widget(3, f"/FT /Btn /T (d) /TU ({m('label of an empty box')}) /V /Off /AS /Off"),
        f"/Subtype /Text /Rect [300 700 320 720] /Contents ({m('comment')})",
        f"/Subtype /FreeText /Rect [300 660 420 680] /Contents ({m('typed on the page')})",
    ])  # fmt: skip


def made_cues(m: Maker, kind: str) -> bytes:
    r, at, out = m.random, 1000, []
    for n in range(1, 7):
        end = at + r.randrange(900, 4000)
        times = " --> ".join(f"{t // 3_600_000:02}:{t // 60_000 % 60:02}:{t // 1000 % 60:02}{',' if kind == 'srt' else '.'}{t % 1000:03}" for t in (at, end))
        said = r.choice(["{}", "<i>{}</i>", "{}\nSECOND", "- {}\n- SECOND"]).format(m(f"cue {n}"))
        said = said.replace("SECOND", m("second line")) if "SECOND" in said else said
        out.append(f"{n}\n{times}{r.choice(['', ' align:start position:10%']) if kind == 'vtt' else ''}\n{said}")
        at = end + r.randrange(0, 900)
    head = "WEBVTT\n\nNOTE made for a test\n\nSTYLE\n::cue { color: red }\n\n" if kind == "vtt" else ""
    return (head + "\n\n".join(out) + "\n").encode()


def made_md(m: Maker) -> bytes:
    return f"""---
title: {m("setting")}
---

# {m("heading")}

{m("paragraph")} **{m("bold")}** [{m("link")}](https://example.test) ![{m("alternative text")}](a.png)
{m("wrapped line")}

- {m("list")}
- [x] {m("ticked")}
3. {m("numbered")}

> {m("quote")}

| {m("table head")} | B |
|---|---|
| {m("table")} | {m("table")} |

```text {m("behind the fence")}
{m("code")}
```

    {m("indented")}

<div>{m("markup")}</div>
""".replace("`", "`").encode()


def made_txt(m: Maker) -> bytes:
    return "\n\n".join(f"{m('paragraph')} {m('paragraph')}\n{m('second line')}" for _ in range(5)).encode()


MADE = {
    "docx": made_docx, "pptx": made_pptx, "xlsx": made_xlsx, "html": made_html, "pdf": made_pdf, "form.pdf": made_form, "marks.pdf": made_marks,
    "run.srt": lambda m: made_run(m, "srt"), "run.vtt": lambda m: made_run(m, "vtt"),
    "srt": lambda m: made_cues(m, "srt"), "vtt": lambda m: made_cues(m, "vtt"), "md": made_md, "txt": made_txt,
}  # fmt: skip


def extract(tmp_path, data: bytes, kind: str) -> dict:
    source, folder = tmp_path / "source", tmp_path / "pictures"
    source.write_bytes(data)
    folder.mkdir(exist_ok=True)
    return ops.extract(str(source), f"a.{kind}", "application/octet-stream", str(folder))


def told(result: dict) -> str:
    """All that came out: the texts, what stood there before, and the names of sheets."""
    out = []
    for segment in result["segments"]:
        out += [segment["text"], *(str(w.get("alt") or "") for w in segment.get("words") or ()), segment["locator"].rpartition("!")[0]]
    return "\n".join(out)


def seen(result: dict, colour: tuple[int, int, int]) -> bool:
    """Whether a picture with this colour goes to the model."""
    for one in [*result.get("pictures", ()), *result.get("images", ())]:
        if one.get("path"):
            image = Image.open(one["path"]).convert("RGB")
            image.thumbnail((1200, 1200))
            for _, found in image.getcolors(1 << 24):
                if max(abs(a - b) for a, b in zip(found, colour, strict=True)) < 12:
                    return True
    return False


def lost(m: Maker, result: dict) -> list[str]:
    text, codes = told(result), {w["code"] for w in result["warnings"]}
    out = []
    for word, (place, wanted) in m.places.items():
        ok = seen(result, m.colours[word]) if wanted == PICTURE else word in text or (wanted != SAID and wanted in codes)
        out += [] if ok else [f"{place}: {word}"]
    return out


@pytest.mark.parametrize("kind", MADE)
def test_every_word_of_a_made_file_comes_out_or_is_named(tmp_path, kind):
    for round_ in range(ROUNDS):
        m = Maker(SEED + round_, figures=round_ % 2 == 1)
        result = extract(tmp_path, MADE[kind](m), kind.rpartition(".")[2])
        assert not lost(m, result), f"seed {SEED + round_}"
        assert m.named <= {w["code"] for w in result["warnings"] if w["serious"]}, f"seed {SEED + round_}"


# Damage ----------------------------------------------------------------------------------------------------------------


def _spoil_text(r: random.Random, text: str) -> str:
    """One change to a file of lines, never inside a word that was handed out."""
    lines = text.split("\n")
    way, n = r.randrange(6), r.randrange(len(lines))
    if way == 0:
        lines.insert(n, "")
    elif way == 1 and not lines[n].strip():
        del lines[n]
    elif way == 2:
        lines[n] = lines[n].replace("-->", r.choice(["->", "—>", "--", "-- >", ""]))
    elif way == 3 and "-->" in lines[n]:
        lines[n] = lines[n][: r.randrange(3, len(lines[n]))]
    elif way == 4 and "-->" in lines[n]:
        a, _, b = lines[n].partition(" --> ")
        lines[n] = f"{b} --> {a}"
    else:
        signs = [m.start() for m in re.finditer(r"[^A-Za-z\s]", lines[n])]
        if signs:
            at = r.choice(signs)
            lines[n] = lines[n][:at] + r.choice(["", "x", ":", "<", "0"]) + lines[n][at + 1 :]
    return "\n".join(lines)


def _spoil_tag(r: random.Random, text: str) -> str:
    tags = list(re.finditer(r"<(/?)([\w:-]+)((?:\s[^<>]*)?)>", text))
    tag = r.choice(tags)
    way = r.randrange(4)
    if way == 0:
        name = tag[2]
        new = name + "x"  # the element has another name, at both ends
        rest = text[tag.end() :]
        close = f"</{name}>"
        if not tag[1] and not tag[3].endswith("/") and close in rest:
            rest = rest.replace(close, f"</{new}>", 1)
        return text[: tag.start(2)] + new + tag[3] + ">" + rest
    if way == 1 and (found := re.search(r'\s([\w:-]+)="[^"]*"', tag[3])):
        return text[: tag.start(3) + found.start()] + text[tag.start(3) + found.end() :]
    if way == 2:
        return text[: tag.start()] + text[tag.end() :]
    inside = {n for word in re.finditer(r"[A-Z][a-z]{9}(?![a-z])", tag[0]) for n in range(*word.span())}  # words that were handed out
    at = tag.start() + r.choice([n for n in range(len(tag[0])) if n not in inside])
    return text[:at] + r.choice("x0>\"") + text[at + 1 :]


def spoiled(r: random.Random, data: bytes, kind: str) -> tuple[bytes, str]:
    """The file with one change, and the text of the changed part."""
    if kind in ("docx", "pptx", "xlsx"):
        with zipfile.ZipFile(io.BytesIO(data)) as source:
            names = [n for n in source.namelist() if n.endswith((".xml", ".rels")) and re.search(r"[A-Z][a-z]{9}|\d{9}", source.read(n).decode()) or
                     n.endswith((".rels", "document.xml", "workbook.xml", "presentation.xml", "[Content_Types].xml"))]  # fmt: skip
            name = r.choice([n for n in names if n != "word/styles.xml"])
            old = source.read(name).decode()
        return files.replace(data, {name: _spoil_tag(r, old).encode()}), name
    if kind == "html":
        return _spoil_tag(r, data.decode()).encode(), ""
    return _spoil_text(r, data.decode()).encode(), ""


def _still_there(data: bytes, kind: str) -> str:
    if kind in ("docx", "pptx", "xlsx"):
        with zipfile.ZipFile(io.BytesIO(data)) as source:
            return "\n".join(source.read(n).decode("utf-8", "replace") for n in source.namelist() if n.endswith(".xml"))
    return html.unescape(data.decode())


def _spoil_byte(r: random.Random, data: bytes, words: dict) -> bytes:
    """One byte of the file as it is on the disk, but none of a word that was handed out."""
    inside = {n for word in words for found in re.finditer(word.encode(), data) for n in range(*found.span())}
    while (at := r.randrange(len(data))) in inside:
        pass
    out = bytearray(data)
    out[at] = r.choice([n for n in (0, 32, 48, 120, 255, data[at] ^ 1) if n != data[at]])
    return bytes(out)


@pytest.mark.parametrize("kind, allowed", [("docx", 0), ("pptx", 0), ("xlsx", 0), ("pdf", 0.01), ("form.pdf", 0.05)])
def test_a_changed_byte_takes_no_word_away_in_silence(tmp_path, kind, allowed):
    """Most changes are refused, or named as damage. In a PDF whose parts are not packed a changed byte can make another file
    that is just as valid, for example a name that a program may have put there. No reader can tell, so a few are allowed."""
    r, silent, refused, named = random.Random(SEED), [], 0, 0
    for n in range(DAMAGED):
        if n % 40 == 0:
            m = Maker(SEED + n, figures=n % 80 == 40)
            whole = MADE[kind](m)
            before = {w["code"] for w in extract(tmp_path, whole, kind.rpartition(".")[2])["warnings"]}
        try:
            result = extract(tmp_path, _spoil_byte(r, whole, m.places), kind.rpartition(".")[2])
        except Exception:
            refused += 1
            continue
        if gone := lost(m, result):
            loud = [w["code"] for w in result["warnings"] if w["serious"] and w["code"] not in before]
            named += bool(loud)
            silent += [] if loud else [(n, gone)]
    print(f"seed {SEED}: {kind}: {DAMAGED} changed bytes, {refused} refused, {named} named, {len(silent)} with a silent loss")
    assert len(silent) <= allowed * DAMAGED, "\n".join(map(str, silent[:12]))


def _unread(result: dict) -> int:
    """How many pictures the job will name in pictures_not_read."""
    return sum(not one.get("path") for one in result.get("pictures", ()))


@pytest.mark.parametrize("kind", ["docx", "pptx", "xlsx", "html", "srt", "vtt", "md", "txt"])
def test_no_damage_takes_a_word_away_without_a_serious_warning(tmp_path, kind):
    r, silent, refused = random.Random(SEED), [], 0
    for n in range(DAMAGED):
        if n % 10 == 0:
            m = Maker(SEED + n, figures=n % 20 == 10)
            whole = MADE[kind](m)
            first = extract(tmp_path, whole, kind)
            before, unread = {w["code"] for w in first["warnings"]}, _unread(first)
        data, part = spoiled(r, whole, kind)
        try:
            result = extract(tmp_path, data, kind)
        except Exception:  # the whole file is refused, or the job fails: both are loud
            refused += 1
            continue
        now = {w["code"]: w for w in result["warnings"]}
        known = _still_there(data, kind)
        if kind == "html":  # of a picture that stands in a tag, the first or the last part is still in the page
            coded = {word: base64.b64encode(stamp).decode() for word, stamp in m.stamps.items()}
            known += " ".join(word for word, code in coded.items() if code[40:200] in known or code[-200:-40] in known)
        else:
            known += " ".join(m.stamps)
        gone = [one for one in lost(m, result) if one.split(": ")[1] in known]
        # Without its class a paragraph no longer shows what the style sheet says, nor a cell without its style the word in its
        # format, nor a list without its form the word before the number.
        gone = [one for one in gone if not one.startswith(("style sheet", "word of a number format", "word of a list"))]
        if kind == "html" and gone and "looks_not_decided" in now:  # a field that no longer is one, and its place is named
            page = load(data)[0]
            named = [value for node in Looks(page).unsure for value in node.attrib.values()]
            gone = [one for one in gone if not any(one.split(": ")[1] in value for value in named if not value.startswith("data:"))]
        loud = any(w["serious"] and (code not in before or code in ("text_not_read", "pictures_not_read")) for code, w in now.items())
        if gone and not loud and _unread(result) <= unread:
            silent.append((n, part, gone, sorted(now)))
    print(f"seed {SEED}: {kind}: {DAMAGED} damaged files, {refused} refused, {len(silent)} with a silent loss")
    assert not silent, "\n".join(map(str, silent[:12]))


# There and back ----------------------------------------------------------------------------------------------------------


def _words_twice(m: Maker, data: bytes, tmp_path, kind: str) -> dict[str, int]:
    """How often each word can be read in a file."""
    text = "\n".join(s["text"] for s in extract(tmp_path, data, kind)["segments"] if "hidden_in_file" not in s["flags"])
    return {word: len(re.findall(word, text, re.I)) for word, (_, wanted) in m.places.items() if wanted == SAID}


@pytest.mark.parametrize("reused", [False, True], ids=["fresh", "reused"])
@pytest.mark.parametrize("kind", ["docx", "pptx", "xlsx", "html", "srt", "vtt", "md", "txt"])
def test_every_word_stands_as_often_in_the_translated_file_as_in_the_source(api, run, tmp_path, kind, reused):
    for round_ in range(ROUNDS):
        m = Maker(SEED + round_, figures=round_ % 2 == 1)
        data = MADE[kind](m)
        api.on["ocr"] = lambda *_: {"blocks": [], "language": "ms"}
        item = api.item(data, f"a.{kind}")
        read = run("ingest_document", {"item": item, "source_blob_id": item["blob_id"] if "blob_id" in item else api.blob(data)})["segments"]
        segments = [{"id": f"s{n}", **s} for n, s in enumerate(read)]
        ready = [{"segment_id": s["id"], "text": s["text"], "edited": False} for s in segments] if reused else []
        # The model gives back what it got, so that the words can be counted. Capital letters show that it was asked.
        api.on["translate"] = lambda data, *_: {"segments": [{"id": s["id"], "text": s["text"].replace("a", "A")} for s in data["segments"]]}
        job = {"item": item, "source_blob_id": api.blob(data), "target_language": "en", "segments": segments, "translations": ready}
        result = run("translate_file", job)
        before = _words_twice(m, data, tmp_path, kind)
        made = api.blobs[result["blob_id"]]
        if kind in ("srt", "vtt", "md", "txt", "html"):
            made = made.decode().replace("\\", "").encode()
        after = _words_twice(m, made, tmp_path, kind)
        wrong = {m.places[w][0]: (before[w], after[w]) for w in before if before[w] != after[w]}
        assert not wrong, json.dumps(wrong)
