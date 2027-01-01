"""Word exports of transcripts, translations, summaries and facts."""

from __future__ import annotations

from docx import Document
from docx.enum.section import WD_ORIENT
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Mm, Pt, RGBColor

from ..documents.docx import RIGHT_TO_LEFT, TAGS, language_slot, rtl_paragraph, rtl_run
from .alerts import alerts
from .common import View, legend, marks, parts

_DEEP = RGBColor(0x16, 0x3A, 0x5F)
_WARN = RGBColor(0x7A, 0x3E, 0x07)
_QUIET = RGBColor(0x4A, 0x55, 0x68)


def _start(view: View, title: str, landscape: bool = False):
    doc = Document()
    core = doc.core_properties
    core.title, core.author, core.comments = title, view.c.get("organisation") or "", "Echoes by Ordinexis"
    section = doc.sections[0]
    section.page_width, section.page_height = Mm(210), Mm(297)
    if landscape:
        section.orientation = WD_ORIENT.LANDSCAPE
        section.page_width, section.page_height = Mm(297), Mm(210)
    section.left_margin = section.right_margin = Mm(20)
    section.top_margin = section.bottom_margin = Mm(20)
    for name, size in (("Normal", 10), ("Title", 20), ("Heading 1", 13), ("Heading 2", 11)):
        style = doc.styles[name]
        style.font.size = Pt(size)
        props = style.element.get_or_add_rPr()
        fonts = props.find(qn("w:rFonts"))
        if fonts is None:
            fonts = OxmlElement("w:rFonts")
            props.insert(0, fonts)
        fonts.attrib.clear()
        for slot, face in (
            ("ascii", "Calibri"),
            ("hAnsi", "Calibri"),
            ("eastAsia", "Microsoft YaHei"),
            ("cs", "Nirmala UI"),
        ):
            fonts.set(qn(f"w:{slot}"), face)
        if name != "Normal":
            style.font.color.rgb = _DEEP
            style.font.bold = True
    head = section.header.paragraphs[0]
    head.text = "  |  ".join(x for x in (view.c.get("organisation"), view.level().upper()) if x)
    foot = section.footer.paragraphs[0]
    foot.add_run(f"{view.t('page_of')} ")
    _field(foot, "PAGE")
    foot.add_run(f" {view.t('of')} ")
    _field(foot, "NUMPAGES")
    doc.add_paragraph(title, style="Title")
    return doc


def _field(paragraph, code: str) -> None:
    for kind, text in (("begin", None), (None, code), ("end", None)):
        run = paragraph.add_run()
        if kind:
            node = OxmlElement("w:fldChar")
            node.set(qn("w:fldCharType"), kind)
        else:
            node = OxmlElement("w:instrText")
            node.text = text
        run._r.append(node)


def _facts(doc, rows: list[tuple[str, str]]) -> None:
    rows = [r for r in rows if r[1]]
    if not rows:
        return
    table = doc.add_table(rows=0, cols=2)
    for name, value in rows:
        cells = table.add_row().cells
        cells[0].width, cells[1].width = Mm(45), Mm(125)
        run = cells[0].paragraphs[0].add_run(name)
        run.font.color.rgb = _QUIET
        cells[1].text = value


def _table(doc, heads: list[str], widths: list[int]):
    table = doc.add_table(rows=1, cols=len(heads))
    table.style = "Light Grid Accent 1"
    for cell, head, width in zip(table.rows[0].cells, heads, widths, strict=True):
        cell.text = head
        cell.width = Mm(width)
    props = table.rows[0]._tr.get_or_add_trPr()
    props.append(OxmlElement("w:tblHeader"))
    return table


def _run(paragraph, text: str, language: str | None = None, **look: object):
    run = paragraph.add_run(text)
    run.bold = look.get("bold")  # explicit, because the table style makes the first column bold
    run.italic = look.get("italic")
    if look.get("quiet"):
        run.font.color.rgb = _QUIET
        run.font.size = Pt(8)
    if look.get("underline"):
        run.underline = 4  # dotted
    if language:
        tag = OxmlElement("w:lang")
        slot = language_slot(language)
        tag.set(qn(f"w:{slot}"), TAGS.get(language, language))
        run._r.get_or_add_rPr().append(tag)
        if language in RIGHT_TO_LEFT:
            rtl_paragraph(paragraph._p)
            rtl_run(run._r.rPr)
    return run


def transcript(view: View, target: str) -> None:
    t, rendition = view.t, view.c.get("rendition") or {}
    kind = rendition.get("kind") or "transcript"
    wide = kind == "translation"
    doc = _start(view, view.item.get("title") or t("transcript"), landscape=wide)
    _facts(doc, view.about())
    warnings = alerts(view)
    if warnings:
        doc.add_heading(t("warnings"), 1)
        for warning in warnings:
            paragraph = doc.add_paragraph(style="List Bullet")
            _run(paragraph, warning["text"], bold=True)
            _run(paragraph, f" {warning['answer']}", quiet=True)
    report = view.capture.rows()
    if report:
        doc.add_heading(view.capture.title, 1)
        _run(doc.add_paragraph(), view.capture.lead, italic=True)
        _facts(doc, report)
    if view.people():
        doc.add_heading(t("speakers"), 1)
        _facts(doc, view.people())
    language = t.language(rendition.get("language"))
    doc.add_heading(t.any(kind) + (f": {language}" if language else ""), 1)
    if kind == "summary":
        _run(doc.add_paragraph(), view.notice(rendition), italic=True)
        for point in rendition.get("points") or []:
            paragraph = doc.add_paragraph(style="List Number")
            _run(paragraph, point["text"], rendition.get("language"))
            _run(paragraph, f"  [{view.cites(point['segment_ids'])}]", quiet=True)
    elif kind == "extraction":
        _run(doc.add_paragraph(), view.notice(rendition), italic=True)
        table = _table(doc, [t("type"), t("fact"), t("where")], [32, 90, 48])
        for entity in rendition.get("entities") or []:
            cells = table.add_row().cells
            for cell, text in zip(cells, (entity["type"], entity["text"], view.cites(entity["segment_ids"])), strict=True):
                _run(cell.paragraphs[0], text)
        if rendition.get("gaps"):
            doc.add_heading(t("gaps"), 1)
            for gap in rendition["gaps"]:
                paragraph = doc.add_paragraph(style="List Bullet")
                _run(paragraph, gap["question"], bold=True)
                _run(paragraph, f" {gap['why']}")
    else:
        translated = {s["segment_id"]: s for s in rendition.get("segments") or []}
        heads = [t("time") if view.timed else t("place")] + ([t("speaker")] if view.spoken else [])
        heads += [t("source"), language or t("translation")] if wide else [t("text")]
        room = (257 if wide else 170) - 26 - (32 if view.spoken else 0)
        widths = [26] + ([32] if view.spoken else []) + ([room // 2, room - room // 2] if wide else [room])
        if wide:
            _run(doc.add_paragraph(), view.notice(rendition), italic=True)
        table = _table(doc, heads, widths)
        gaps = view.capture.lines()

        def gap(n: int) -> None:
            for at, text in gaps.get(n, []):
                cells = table.add_row().cells
                _run(cells[0].paragraphs[0], at, bold=True).font.color.rgb = _WARN
                _run(cells[1].merge(cells[-1]).paragraphs[0], text, bold=True).font.color.rgb = _WARN

        for n, segment in enumerate(view.segments):
            gap(n)
            cells = list(table.add_row().cells)
            for cell, width in zip(cells, widths, strict=True):
                cell.width = Mm(width)
            rough = " ≈" if "no_timing" in (segment.get("flags") or []) else ""
            _run(cells.pop(0).paragraphs[0], view.where(segment) + rough)
            who, said = marks(view, segment)
            if view.spoken:
                body = cells.pop(0).paragraphs[0]
                _run(body, view.speaker(segment), bold=True)
                if who:
                    _run(body, f" [{'; '.join(t(key) for key in who)}]", quiet=True)
            body = cells.pop(0).paragraphs[0]
            for part in parts(view, segment):
                _run(body, part["text"], segment.get("language"), underline=part["differs"])
                if part["alt"]:
                    _run(body, f" {part['alt']}", segment.get("language"), italic=True, quiet=True)
            if said:
                _run(body, f"  [{'; '.join(t(key) for key in said)}]", quiet=True)
            if wide:
                line = translated.get(segment["id"]) or {}
                body = cells.pop(0).paragraphs[0]
                if line.get("text"):
                    _run(body, line["text"], rendition.get("language"))
                else:
                    _run(body, t("not_translated"), quiet=True)
                for key in view.line_marks(line):
                    _run(body, f"  [{t(key)}]", quiet=True)
        gap(len(view.segments))
        means = legend(view, [key for line in translated.values() for key in view.line_marks(line)])
        if means:
            doc.add_heading(t("legend"), 2)
        for mark, meaning in means:
            note = doc.add_paragraph()
            _run(note, mark, bold=True)
            _run(note, f": {meaning}")
    doc.save(target)
