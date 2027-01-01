"""Synthetic case for the API test. Keep only counts, even if a check fails."""
import json
import sys
from pathlib import Path

from docx import Document
from openpyxl import Workbook
from pptx import Presentation

from google_stub.server import Handler, serve

directory = Path(sys.argv[1])
private = ("Zahra", "Kassim", "850215-14-5678", "017-5551234", "zk@example.org")
sentence = "Zahra Kassim gave her number 850215-14-5678. Call 017-5551234 or use zk@example.org."
word = Document()
word.add_paragraph(sentence)
word.save(directory / "case.docx")
slides = Presentation()
slides.slides.add_slide(slides.slide_layouts[0]).shapes.title.text = sentence
slides.save(directory / "case.pptx")
book = Workbook()
book.active["A1"] = sentence
book.save(directory / "case.xlsx")
(directory / "case.html").write_text(f"<!DOCTYPE html><html><body><p>{sentence}</p></body></html>")
original = Handler._body


def checked(self):
    body = original(self)
    if self.path == "/v1beta/interactions":
        data = json.dumps(body, ensure_ascii=False).lower()
        with (directory / "results").open("a") as out:
            out.write("bad\n" if any(v.lower() in data for v in private) else "checked\n")
    return body


Handler._body = checked
server = serve()
server.RequestHandlerClass.state.add({"fault": "drop_code"})
print(f"http://127.0.0.1:{server.server_address[1]}", flush=True)
server.serve_forever()
