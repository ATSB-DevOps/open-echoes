"""What the recording device reported (contract section 29), in warnings and exports. Unless a test says otherwise, it failed
before."""

from __future__ import annotations

import io
import json
import re

import pytest
from docx import Document
from test_audit3 import shown
from test_render import base, cues, export, picture_of, statement, text_of, translation

FORMS = ["pdf", "docx", "txt", "section90a_pdf"]
REASONS = [
    "microphone_lost",
    "recorder_stopped",
    "recorder_error",
    "storage_failed",
    "crashed",
    "device_asleep",
    "power_lost",
    "unknown",
]
WHY = ["microphone_muted", "storing_behind", "device_asleep", "crashed", "unknown"]


def gap(at: int, ms: int, reason: str = "device_asleep", earlier: int = 0) -> dict:
    return {"start_ms": at + earlier, "end_ms": at + earlier + ms, "at_ms": at, "reason": reason}


def report(*missing: dict, reason: str | None = "microphone_lost") -> dict:
    return {
        "reported_by": "device", "started_at": "2026-12-20T01:00:00Z", "ended_at": "2026-12-20T02:12:01Z",
        "ended_by": "itself" if reason else "person", "reason": reason, "missing": list(missing),
        "missing_ms": sum(m["end_ms"] - m["start_ms"] for m in missing),
    }  # fmt: skip


def told(api, capture: dict | None, **more) -> dict:
    """base(): passages of seven seconds or so, from 0, 8, 16 and 24 s."""
    given = base(api, **more)
    given["item"]["capture"] = capture
    return given


def made(api, run, form: str, capture: dict | None, **more) -> str:
    given = told(api, capture, **more)
    return export(api, run, form, item=given["item"], **more).decode() if form in ("txt", "srt", "vtt", "json") else " ".join(
        shown(export(api, run, form, item=given["item"], **more), form).split()
    )  # fmt: skip


def warning(count: int, ms: int, ended: bool) -> list[dict]:
    params = {"missing": count, "missing_ms": ms, "ended_by_itself": ended}
    return [{"id": "w", "code": "recording_interrupted", "serious": True, "params": params, "acknowledged_by": None}]


# The warning --------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("form", FORMS)
def test_the_warning_says_what_happened_and_who_says_so(api, run, form):
    capture = report(gap(8000, 65_000), gap(16_000, 20_000, "microphone_muted", 65_000))
    text = " ".join(made(api, run, form, capture, warnings=warning(2, 85_000, True)).split())
    at = text.index("The recording device reported this. It is not something that Echoes measured:")
    said = text[at : at + 640]
    assert "sound is missing (places where this was noticed: 1, together about 1 min 05 s)" in said
    assert "It can be missing in short pieces, spread over the time before each place." in said
    assert "silent because the microphone was muted (number: 1, together 20 s)" in said
    assert "The recording ended by itself, nobody stopped it." in said


@pytest.mark.parametrize("locale, words", [("en", "sound is missing or silent (places where this was noticed: 3, together about 40 s)"),
                                           ("ms", "yang hilang atau senyap (tempat ia dikesan: 3, jumlah kira-kira 40 s)")])  # fmt: skip
def test_the_warning_without_the_report(api, run, locale, words):
    text = " ".join(made(api, run, "txt", None, warnings=warning(3, 40_000, False), locale=locale).split())
    assert words in text and "by itself" not in text and "terhenti sendiri" not in text
    text = made(api, run, "txt", None, warnings=warning(0, 0, True), locale=locale)
    assert ("Peranti rakaman melaporkan" if locale == "ms" else "The recording device reported this") in text
    assert "0 s" not in text and "recording_interrupted" not in text


# The report at the top ----------------------------------------------------------------------------------------------


@pytest.mark.parametrize("form", FORMS)
def test_every_export_has_the_report(api, run, form):
    text = " ".join(made(api, run, form, report(gap(8000, 65_000), gap(16_000, 20_000, "microphone_muted", 65_000))).split())
    for wanted in (
        "What the recording device reported",
        "Echoes did not measure it and cannot check it.",
        "20 Dec 2026, 09:00:00 (UTC+08:00)",
        "20 Dec 2026, 10:12:01 (UTC+08:00)",
        "It ended by itself: the microphone was lost.",
        "Places where this was noticed: 1. Together: about 1 min 05 s.",
        "About 1 min 05 s missing, noticed here: the device went to sleep. It can be missing in short pieces, spread over the time before.",
        "20 s of silence: the microphone was muted.",
    ):
        assert wanted in text, wanted


@pytest.mark.parametrize("locale", ["en", "ms"])
def test_every_reason_has_words(api, run, locale):
    texts = [made(api, run, "txt", report(reason=r), locale=locale) for r in REASONS]
    how = [next(x for x in t.splitlines() if x.startswith(("How it ended", "Cara ia tamat"))) for t in texts]
    assert len(set(how)) == len(REASONS)
    text = made(api, run, "txt", report(*(gap(1000 * n, 500, r) for n, r in enumerate(WHY))), locale=locale)
    rows = [x.partition(": ")[2] for x in text.splitlines() if x.startswith(("At ", "Pada "))]
    assert len(set(rows)) == len(WHY)
    assert not any(code in t for t in [*texts, text] for code in [*REASONS, *WHY] if "_" in code)
    text = made(api, run, "txt", report(gap(0, 500, "from_the_future"), reason="from_the_future"), locale=locale)
    assert "from_the_future" not in text and ("does not know" in text or "tidak dikenali" in text)


def test_a_recording_that_somebody_ended_with_nothing_missing(api, run):
    text = made(api, run, "txt", report(reason=None))
    assert "A person ended it." in text and "The device reports nothing missing." in text and "Device report" not in text


@pytest.mark.parametrize("form", ["pdf", "docx", "txt", "srt", "vtt", "section90a_pdf"])
def test_without_a_report_nothing_is_printed(api, run, form):
    """A guard: passed before."""
    text = made(api, run, form, None)
    assert "recording device" not in text.lower() and "device report" not in text.lower()


def test_a_long_list_is_cut_with_an_honest_count(api, run):
    many = report(*(gap(16_000, 2000, "storing_behind", 2000 * n) for n in range(1000)))
    for form in FORMS:
        text = " ".join(made(api, run, form, many).split())
        assert "Places where this was noticed: 1,000. Together: about 33 min 20 s." in text
        assert "988 more, together about 32 min 56 s. The JSON export has all of them." in text
        assert text.count("At 00:00:1") == 12
        if form != "section90a_pdf":
            assert text.count("Device report: about 2 s of sound missing, noticed here") == 5
            assert "Device report: 995 more places up to 00:00:16, missing or silent, together about 33 min 10 s" in text
    assert len(json.loads(made(api, run, "json", many))["item"]["capture"]["missing"]) == 1000


# The line in the transcript -----------------------------------------------------------------------------------------

HERE = (
    "Device report: about 40 s of sound missing, noticed here (the device went to sleep); "
    "it can be missing in short pieces, spread over the time before"
)
QUIET = "Device report: silence for 5 s (the microphone was muted)"


def test_what_is_missing_later_was_lost_after_the_place_before(api, run):
    """A device notices late, and many short holes look like a long one: so no export says that all of it is missing here."""
    text = made(
        api,
        run,
        "txt",
        report(gap(8000, 4000), gap(12_000, 1000, "microphone_muted", 4000), gap(16_000, 3000, "device_asleep", 4000)),
    )
    first = "Device report: about 4 s of sound missing, noticed here (the device went to sleep); "
    assert text.count(first + "it can be missing in short pieces, spread over the time before") == 1
    assert text.count("it can be missing in short pieces, spread between 00:00:08 and here") == 1
    assert "It can be missing in short pieces, spread between 00:00:08 and here." in text
    text = made(api, run, "txt", report(gap(8000, 4000), gap(16_000, 3000, "device_asleep", 4000)), locale="ms")
    assert "antara 00:00:08 dan tempat ini" in text and "bunyi kira-kira 3 s tiada, dikesan di sini" in text


def test_txt_has_a_line_at_the_place(api, run):
    text = made(api, run, "txt", report(gap(15_500, 40_000), gap(24_000, 5000, "microphone_muted", 40_000), gap(31_000, 40_000)))
    lines = [x for x in text.splitlines() if x.startswith("[00:")]
    assert [x[1:9] for x in lines] == ["00:00:00", "00:00:08", "00:00:15", "00:00:16", "00:00:24", "00:00:24", "00:00:31"]
    assert (
        lines[2] == f"[00:00:15] [{HERE}]"
        and lines[4] == f"[00:00:24] [{QUIET}]"
        and lines[6] == "[00:00:31] [" + HERE.replace("over the time before", "between 00:00:15 and here") + "]"
    )


def test_a_place_inside_a_passage_is_said_to_be_inside(api, run):
    lines = [x for x in made(api, run, "txt", report(gap(3000, 40_000))).splitlines() if x.startswith("[00:")]
    assert lines[1] == f"[00:00:03] [{HERE}; this is inside the passage above]"


@pytest.mark.parametrize("wide", [False, True])
def test_pdf_and_word_have_a_row_at_the_place(api, run, show, wide):
    more = {"rendition": translation()} if wide else {}
    item = told(api, report(gap(15_500, 40_000)))["item"]
    data = export(api, run, "pdf", item=item, **more)
    (show / f"capture-{wide}.pdf").write_bytes(data)
    picture_of(data, show / f"capture-{wide}.png")
    text = " ".join(text_of(data).split())
    assert text.index("00:00:08") < text.index(HERE) < text.index("Surat itu ditandatangani")
    document = Document(io.BytesIO(export(api, run, "docx", item=item, **more)))
    rows = [[c.text for c in row.cells] for row in document.tables[-1].rows]
    at = next(n for n, row in enumerate(rows) if HERE in row)
    assert rows[at] == ["00:00:15", *[HERE] * (len(rows[at]) - 1)] and rows[at + 1][0] == "00:00:16"


def test_a_document_that_writes_the_same_line_is_told_apart(api, run):
    given = told(api, report(gap(15_500, 40_000)))
    given["segments"][3]["text"], given["segments"][3]["words"] = f"[00:00:15] [{HERE}]", None
    text = export(api, run, "txt", item=given["item"], segments=given["segments"]).decode()
    assert text.count(f"\n[00:00:15] [{HERE}]\n") == 1 and rf"\[00:00:15\] \[{HERE}\]" in text


# Subtitles ----------------------------------------------------------------------------------------------------------


def spaced(api) -> list[dict]:
    """Two passages with a hole from 7 to 60 s, and the end of the file at 70 s."""
    given = base(api)["segments"][:2]
    for s, at in zip(given, (0, 60_000), strict=True):
        s.update(text="Saya nampak", start_ms=at, end_ms=at + 7000, flags=[])
        s["words"] = [{"t": "Saya", "s": at, "e": at + 3000}, {"t": "nampak", "s": at + 3000, "e": at + 7000}]
    return given


def subtitles(api, run, form: str, *missing: dict, **more) -> list[tuple]:
    given = told(api, report(*missing))
    given["item"]["duration_ms"] = 70_000
    text = export(api, run, form, item=given["item"], segments=spaced(api), **more).decode()
    if form == "vtt":
        text = re.sub(r"(\d\d:\d\d:\d\d)\.(\d{3})", r"\1,\2", text)
        blocks = [b for b in text.split("\n\n") if "-->" in b.split("\n")[0]]
        text = "\n\n".join(f"{n}\n{b}" for n, b in enumerate(blocks, 1)) + "\n"
    return [(round(a * 1000), round(b * 1000), " ".join(t.split())) for a, b, t in cues(text)]


@pytest.mark.parametrize("form", ["srt", "vtt"])
@pytest.mark.parametrize("name, at, own", [
    ("a hole", 20_000, (20_000, 25_000)),
    ("just before words", 57_500, (57_500, 60_000)),
    ("no room before the words", 59_500, None),
    ("inside words", 3000, None),
    ("the end", 69_900, (67_000, 70_000)),
    ("the first moment", 0, None),
])  # fmt: skip
def test_subtitles_keep_their_times(api, run, form, name, at, own):
    before = subtitles(api, run, form)
    found = subtitles(api, run, form, gap(at, 40_000))
    lines = [c for c in found if HERE in c[2]]
    assert len(lines) == 1 and f"[{HERE}]" in lines[0][2]
    if own:
        assert lines[0][:2] == own and [c for c in found if c not in lines] == before
    else:
        assert [c[:2] for c in found] == [c[:2] for c in before]
        assert (lines[0][0] == 60_000) == (at > 50_000)
    assert all(a[1] <= b[0] for a, b in zip(found, found[1:], strict=False))


def test_two_places_in_one_hole_have_a_cue_each(api, run):
    found = subtitles(api, run, "srt", gap(10_000, 40_000), gap(12_000, 5000, "microphone_muted"), gap(40_000, 40_000))
    assert [c[:2] for c in found if "Device report" in c[2]] == [(10_000, 12_000), (12_000, 17_000), (40_000, 45_000)]


@pytest.mark.parametrize("form", ["srt", "vtt"])
def test_translated_subtitles_have_the_line_too(api, run, form):
    lines = [{"segment_id": f"seg-{n}", "text": "I saw it", "edited": False} for n in range(2)]
    found = subtitles(
        api, run, form, gap(20_000, 40_000), rendition={"id": "r", "kind": "translation", "language": "en", "segments": lines}
    )
    assert [c[:2] for c in found if HERE in c[2]] == [(20_000, 25_000)]


def test_vtt_has_the_report_as_a_note(api, run):
    text = made(api, run, "vtt", report(gap(20_000, 400)))
    (note,) = [b for b in text.split("\n\n") if "What the recording device reported" in b]
    assert note.startswith("NOTE\n") and "-->" not in note and "Echoes did not measure it" in note
    assert "Device report: &lt; 1 s of sound missing, noticed here" in " ".join(text.split())


# The evidence pack --------------------------------------------------------------------------------------------------


def test_the_evidence_pack_has_the_report(api, run):
    item = told(api, report(gap(15_500, 40_000)))["item"]
    result = run("export", base(api, format="evidence_pack", item=item, statements=[statement()], evidence={}))
    files = {m["path"]: api.blobs[m["blob_id"]] for m in result["members"]}
    for name in ("transcript.pdf", "transcript.docx", "section-90a-particulars.pdf"):
        text = " ".join(shown(files[name], name.rsplit(".")[-1]).split())
        assert "What the recording device reported" in text and (HERE in text) == name.startswith("transcript")
    assert json.loads(files["transcript.json"])["item"]["capture"] == item["capture"]
