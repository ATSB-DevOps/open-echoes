"""An inventory is independent of OCR and carries no surrounding words to the model."""

import base64
import io

import files
import pytest
from PIL import Image
from test_audit import refuse_ai
from test_documents import ingest
from test_round1 import letter
from test_unread import OFFICE, scan, slides


def describe(api, run, name, data):
    return run("describe_pictures", {**ingest(api, data, name), "language": "ms"})


@pytest.mark.parametrize("kind", OFFICE)
def test_office(api, run, kind):
    result = describe(api, run, f"private.{kind}", OFFICE[kind][0]())
    assert [p["outcome"] for p in result["pictures"]] == ["described", "described"]
    for request in api.purpose_calls("describe_picture"):
        assert set(request) == {"mime", "image_base64", "language"} and request["language"] == "ms"


@pytest.mark.parametrize("kind", ["PNG", "JPEG"])
def test_wordless(api, run, kind):
    data = files.picture(kind=kind)
    name = "photo." + kind.lower()
    api.on["ocr"] = lambda d, n: {"blocks": [], "language": "en"}
    result = run("ingest_document", ingest(api, data, name))
    assert not result["segments"] and result["warnings"] == [{"code": "no_words_found", "serious": True}]
    picture = describe(api, run, name, data)["pictures"][0]
    assert picture["outcome"] == "described" and picture["original_sha256"]


def test_repeated(api, run):
    p = describe(api, run, "a.pptx", slides([scan()], [scan()]))["pictures"]
    assert len(p) == 1 and len(p[0]["places"]) == 2 and p[0]["reason"] == "repeated"
    assert not api.calls


def test_html(api, run):
    image = base64.b64encode(files.picture()).decode()
    buf = io.BytesIO()
    Image.new("RGB", (100, 100)).save(buf, format="PNG")
    blank = base64.b64encode(buf.getvalue()).decode()
    data = f"""<html><body><img src="data:image/png;base64,{image}"><img src="https://invalid.test/a">
    <img src="data:image/png;base64,{blank}"><img src="data:image/png;base64,abcd"></body></html>"""
    api.on["describe_picture"] = refuse_ai
    found = describe(api, run, "a.html", data.encode())["pictures"]
    assert [p["reason"] or p["outcome"] for p in found] == ["policy", "linked_only", "blank", "unreadable_format"]


@pytest.mark.parametrize("inside", [True, False])
def test_pdf(api, run, inside):
    data = letter("An inset in a letter") if inside else files.pdf(None)
    picture = describe(api, run, "a.pdf", data)["pictures"][0]
    assert picture["outcome"] == "described"
    if inside:
        assert len(picture["original_sha256"]) == 64
    else:
        assert picture["original_sha256"] is None


@pytest.mark.parametrize("output", [{}, {"kind": "content", "title": "X", "description": ""}, {"error": "secret"}])
def test_invalid(api, run, output):
    api.on["describe_picture"] = lambda d, n: output
    result = describe(api, run, "a.png", files.picture())
    assert result["pictures"][0]["reason"] == "failed" and "secret" not in str(result)


@pytest.mark.parametrize("count", [199, 200])
def test_scan_threshold(api, run, count):
    context = ingest(api, files.pdf(None), "a.pdf")
    result = run("describe_pictures", {**context, "language": "en", "page_counts": {"page1": count}})
    assert result["pictures"][0]["reason"] == ("page_scan" if count == 200 else None)
    assert len(api.purpose_calls("describe_picture")) == int(count < 200)


def test_limit_and_tiny(tmp_path):
    from echoes_worker.documents.ops import inventory

    images = []
    for index in range(101):
        buf = io.BytesIO()
        image = Image.new("RGB", (12, 12))
        image.putpixel((0, 0), (255, index, 0))
        image.save(buf, format="PNG")
        images.append('<img src="data:image/png;base64,' + base64.b64encode(buf.getvalue()).decode() + '">')
    path = tmp_path / "a.html"
    path.write_text('<html><body><img width="1" src="dot">' + "".join(images) + "</body></html>")
    result = inventory(str(path), path.name, "text/html", str(tmp_path))
    assert result["tiny"] == 1
    assert len(result["pictures"]) == 101
    assert result["pictures"][-1]["reason"] == "over_limit"
    assert "path" not in result["pictures"][-1]
    assert inventory(str(path), path.name, "text/html", str(tmp_path), index=100)["pictures"][-1]["path"]


@pytest.mark.parametrize("kind", ["docx", "pdf", "txt", "json", "srt", "vtt"])
def test_empty_transcript(api, run, kind):
    from test_render import export
    if kind in ("srt", "vtt"):
        from test_render import base

        assert run.fails("export", base(api, format=kind, segments=[]))["code"] == "no_times"
        return

    output = export(api, run, kind, segments=[], speakers=[], warnings=[{"code": "no_words_found", "serious": True}])
    assert output and b"A blue van" not in output


@pytest.mark.parametrize("locale", ["ms", "en"])
def test_empty_pack(api, run, locale):
    from test_render import base, text_of

    evidence = {"model_calls": 1, "revisions": 0, "model_names": [], "hosts": ["x"]}
    picture = {
        "outcome": "described",
        "reason": None,
        "places": ["page1"],
        "state": "unreviewed",
        "original_sha256": "a" * 64,
        "clean_sha256": "b" * 64,
    }
    pictures = {"unreviewed": 1, "items": [picture], "running": True, "tiny": 0}
    context = base(api, format="evidence_pack", evidence=evidence, segments=[], locale=locale, pictures=pictures)
    result = run("export", context)
    files = {m["path"]: api.blobs[m["blob_id"]] for m in result["members"]}
    assert "pictures" not in files["transcript.json"].decode()
    assert "Descriptions were written" in text_of(files["pictures.pdf"])


def test_only_the_middle_call_is_retried(api, run):
    from fake_api import Reply

    def answer(data, n):
        if n == 2:
            raise Reply(502, "model_error")
        return {"kind": "content", "title": "Van", "description": "A blue van."}

    api.on["describe_picture"] = answer
    result = describe(api, run, "a.docx", OFFICE["docx"][0]())
    assert [p["outcome"] for p in result["pictures"]] == ["described"] * 2
    a, b, c = api.purpose_calls("describe_picture")
    assert a != b == c


@pytest.mark.parametrize("kind", ["decoration", "text_only"])
def test_without_a_description(api, run, kind):
    api.on["describe_picture"] = lambda d, n: {"kind": kind, "title": "", "description": ""}
    entry = describe(api, run, "a.png", files.picture())["pictures"][0]
    assert entry["outcome"] == kind and "description" not in entry and entry["model_call_id"]


def test_blank_upload(api, run):
    buf = io.BytesIO()
    Image.new("RGB", (100, 100)).save(buf, format="PNG")
    data = buf.getvalue()
    assert run.fails("ingest_document", ingest(api, data, "a.png"))["code"] == "no_text"
    assert describe(api, run, "a.png", data)["pictures"][0]["outcome"] == "blank"
    assert not api.calls


@pytest.mark.parametrize("job", ["ingest_document", "ingest_web"])
def test_html_without_words(api, run, job):
    api.on["ocr"] = lambda d, n: {"blocks": [], "language": "en"}
    image = base64.b64encode(files.picture()).decode()
    data = f'<html><body><img src="data:image/png;base64,{image}"></body></html>'.encode()
    context = ingest(api, data, "a.html")
    result = run(job, {**context, "content_type": "text/html", "url": "https://example.test/a.html"})
    assert not result["segments"]
    assert {"code": "no_words_found", "serious": True} in result["warnings"]


def test_repeated_links(api, run):
    data = b'<html><body><p><img src="a"></p><p><img src="a"></p></body></html>'
    picture, = describe(api, run, "a.html", data)["pictures"]
    assert picture["reason"] == "linked_only" and len(set(picture["places"])) == 2
    assert not api.calls

def test_two_photos_without_text(api, run):
    from test_audit import outside_pdf

    images = [base64.b64encode(files.picture(text)).decode() for text in ("A", "B")]
    data = outside_pdf("".join(f'<p><img src="data:image/png;base64,{img}" style="width:60mm"></p>' for img in images))
    found = describe(api, run, "a.pdf", data)["pictures"]
    assert len(found) == 2 and found[0]["original_sha256"] != found[1]["original_sha256"]


def test_ai_off(api, run):
    from fake_api import Reply

    def off(data, n):
        raise Reply(403, "policy_denied", "AI is switched off for this department.")

    api.on["describe_picture"] = off
    picture, = describe(api, run, "a.png", files.picture())["pictures"]
    assert picture["reason"] == "ai_off" and len(picture["input_sha256"]) == 64


def test_first_openable_picture_beyond_the_ocr_limit(api, run):
    links = "".join(f'<img src="link{n}">' for n in range(100))
    data = base64.b64encode(files.picture()).decode()
    page = f'<html><body>{links}<img src="data:image/png;base64,{data}"></body></html>'
    result = run("ingest_document", ingest(api, page.encode(), "a.html"))
    assert not result["segments"] and not api.calls
    assert {"code": "no_words_found", "serious": True} in result["warnings"]


def test_inventory_skips_before_render(tmp_path, monkeypatch):
    import pypdfium2

    from echoes_worker.documents.ops import inventory

    path = tmp_path / "scan.pdf"
    path.write_bytes(files.pdf(None, None))
    renders = []
    render = pypdfium2.PdfPage.render

    def watch(page, *args, **kwargs):
        renders.append(page)
        return render(page, *args, **kwargs)

    monkeypatch.setattr(pypdfium2.PdfPage, "render", watch)
    args = str(path), path.name, "application/pdf", str(tmp_path), {"page1": 200, "page2": 201}
    items = inventory(*args)["pictures"]
    assert not renders and all("path" not in item for item in items)
    assert inventory(*args, index=1)["pictures"][1]["path"]
    assert len(renders) == 1


def test_orientation_inventory_only(tmp_path):
    from echoes_worker.documents.pictures import _look

    buf = io.BytesIO()
    image = Image.new("RGB", (80, 160))
    image.paste("red", (0, 0, 40, 80))
    exif = Image.Exif()
    exif[274] = 6
    image.save(buf, "JPEG", exif=exif)
    assert _look(buf.getvalue(), tmp_path / "ocr")["width"] == 80
    assert _look(buf.getvalue(), tmp_path / "inventory", True)["width"] == 160


def test_select_scan_and_refuse_changed_place(api, run):
    context = ingest(api, files.pdf(None, None), "two.pdf")
    context.update(language="en", page_counts={"page1": 210, "page2": 220}, index=1, places=["page1"])
    assert run.fails("describe_pictures", context)["code"] == "result_refused"
    assert not api.calls and not api.uploads
    context["places"] = ["page2"]
    entry, = run("describe_pictures", context)["pictures"]
    assert entry["index"] == 1 and entry["blob_id"] in api.uploads and len(api.uploads) == 1
    assert len(api.purpose_calls("describe_picture")) == 1
    context["item"]["sha256"] = "0" * 64
    assert run.fails("describe_pictures", context)["code"] == "source_hash_mismatch"


def test_pdf_limit_precedes_page_render(tmp_path, monkeypatch):
    from echoes_worker.documents import pdf
    from echoes_worker.documents.ops import inventory

    source = tmp_path / "pages.pdf"
    source.write_bytes(files.pdf(None, None, None))
    monkeypatch.setattr(pdf, "MAX_OCR_PAGES", 1)
    drawn = []
    render = pdf._render

    def watch(page):
        drawn.append(page)
        return render(page)

    monkeypatch.setattr(pdf, "_render", watch)
    args = str(source), source.name, "application/pdf", str(tmp_path)
    entries = inventory(*args)["pictures"]
    assert len(drawn) == 1 and len(entries) == 3
    assert all(row["reason"] == "over_limit" and "path" not in row for row in entries[1:])
    selected = inventory(*args, index=2)["pictures"]
    assert len(drawn) == 2 and selected[2]["path"] and selected[2]["places"] == ["page3"]
