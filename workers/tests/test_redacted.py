from __future__ import annotations

import json
from zipfile import ZipFile

import pypdfium2
import pytest
from lxml import etree
from pdfminer.pdfdocument import PDFDocument
from pdfminer.pdfparser import PDFParser
from pdfminer.pdftypes import PDFStream

from echoes_worker.render.ops import export


@pytest.mark.parametrize("form", ["docx", "pdf", "json", "txt", "srt", "vtt"])
def test_only_reviewed_fields_are_printed(tmp_path, form):
    target = tmp_path / f"copy.{form}"
    secrets = ["Farida Malik", "900101-14-1234", "private@example.org"]
    data = " ".join(secrets)
    line = {"text": "[Name 1] paid", "translation": "[Name 1] bayar", "start_ms": 0, "end_ms": 1000, "speaker": data}
    export({"redacted": True, "hidden": 2, "lines": [line], "item": {"title": data}, "certification": {"note": data}}, form, str(target))
    inspect_copy(target, form, secrets, b"[Name 1]")


def inspect_copy(target, form, secrets, expected):
    parts = [target.read_bytes()]
    if form == "docx":
        with ZipFile(target) as doc:
            for name in doc.namelist():
                raw = doc.read(name)
                parts.append(raw)
                if name.endswith(".xml"):
                    parts.append("".join(etree.fromstring(raw).itertext()).encode())
    elif form == "pdf":
        with pypdfium2.PdfDocument(target) as pdf:
            parts.extend(page.get_textpage().get_text_bounded().encode() for page in pdf)
            parts.append(str(pdf.get_metadata_dict()).encode())
        with target.open("rb") as source:
            document = PDFDocument(PDFParser(source))
            for xref in document.xrefs:
                for number in xref.get_objids():
                    obj = document.getobj(number)
                    parts.append(str(obj).encode())
                    if isinstance(obj, PDFStream):
                        parts.append(obj.get_data())
    elif form == "json":
        parts.append(str(json.loads(parts[0])).encode())
    joined = b"".join(parts)
    assert b"Redacted copy" in joined and expected in joined
    for secret in secrets:
        assert secret.encode() not in joined
        assert secret.encode("utf-16-be") not in joined
