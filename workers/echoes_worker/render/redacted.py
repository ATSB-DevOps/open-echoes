"""A redacted copy is built only from the reviewed lines, times and a count."""
from __future__ import annotations

import json
from html import escape
from pathlib import Path

from .subtitles import _stamp


def write(context: dict, form: str, target: str) -> None:
    count = int(context["hidden"])
    notice = (
        f"Redacted copy. Not the original record. {count} names and numbers hidden. Names may have been missed.\n"
        f"Salinan disunting. Bukan rekod asal. {count} nama dan nombor disembunyikan. Sesetengah nama mungkin terlepas."
    )
    lines = [
        {k: row.get(k) for k in ("start_ms", "end_ms", "text", "translation")}
        for row in context["lines"]
    ]
    words = ["\n".join(filter(None, (row["text"], row["translation"]))) for row in lines]
    if form == "pdf":
        from .pdf import write_pdf

        body = "".join(f'<p dir="auto">{escape(t)}</p>' for t in words)
        write_pdf(
            '<!doctype html><html lang="en"><meta charset="utf-8"><title>Redacted copy</title>'
            "<style>@page {size:A4;margin:42mm 20mm 20mm} header {position:fixed;top:-35mm;font-size:10pt}"
            "body {font:12pt sans-serif;white-space:pre-wrap;overflow-wrap:anywhere}</style>"
            f"<header>{notice}</header>{body}</html>",
            target,
        )
        return
    if form == "docx":
        from docx import Document
        from docx.shared import Mm

        doc = Document()
        doc.sections[0].top_margin = Mm(40)
        doc.sections[0].header.paragraphs[0].text = notice
        for text in words:
            doc.add_paragraph(text)
        doc.save(target)
        return
    if form == "json":
        result = json.dumps({"notice": notice, "lines": lines}, ensure_ascii=False)
    elif form in ("srt", "vtt"):
        vtt = form == "vtt"
        mark = "." if vtt else ","
        cues = ["WEBVTT\n\nNOTE " + notice if vtt else "1\n00:00:00,000 --> 00:00:00,001\n" + notice]
        for i, (row, text) in enumerate(zip(lines, words, strict=True), 2):
            start = _stamp(row["start_ms"], mark)
            end = _stamp(row["end_ms"], mark)
            cues.append(f"{i}\n{start} --> {end}\n{escape(text)}")
        result = "\n\n".join(cues) + "\n"
    else:
        result = "\n\n".join([notice, *words])
    Path(target).write_text(result, encoding="utf-8")
