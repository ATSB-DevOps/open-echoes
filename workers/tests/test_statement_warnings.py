"""Serious warnings about the source in the statement PDF. Unless a test says otherwise, it failed before."""

from __future__ import annotations

import pypdfium2
import pytest
from test_audit import ALERTS
from test_render import base, export, is_archival, picture_of, statement, text_of

HEAD = {"en": "Warnings about the source", "ms": "Amaran tentang sumber"}
SIGNED = {
    "en": "not the words that the witness confirmed and signed. They are not part of the signed statement.",
    "ms": "bukan kata-kata yang disahkan dan ditandatangani oleh saksi. Ia bukan sebahagian daripada pernyataan yang ditandatangani.",
}
STOPPED = {
    "id": "w9", "code": "recording_interrupted", "serious": True, "acknowledged_by": None,
    "params": {"missing": 2, "missing_ms": 85_000, "ended_by_itself": True},
}  # fmt: skip
CAPTURE = {
    "reported_by": "device", "started_at": "2026-12-20T01:00:00Z", "ended_at": "2026-12-20T02:12:01Z", "ended_by": "itself",
    "reason": "microphone_lost", "missing_ms": 85_000,
    "missing": [{"start_ms": 8000, "end_ms": 73_000, "at_ms": 8000, "reason": "crashed"},
                {"start_ms": 81_000, "end_ms": 101_000, "at_ms": 16_000, "reason": "microphone_muted"}],
}  # fmt: skip


def confirmed(language: str) -> dict:
    made = statement(language=language)
    made["readback"]["confirmed"] = True
    return made


def printed(api, run, warnings: list | None, made: dict | None = None, **more) -> str:
    given = base(api, **more)
    data = export(api, run, "statement_pdf", item=given["item"], statement=made or statement(language="en"), warnings=warnings)
    return " ".join(text_of(data).split())


@pytest.mark.parametrize("language", ["en", "ms"])
def test_the_warnings_stand_between_the_signatures_and_the_record(api, run, show, language):
    item = {**base(api)["item"], "capture": CAPTURE}
    made = confirmed(language)
    # The person who exports reads the other language. The document has that of the statement.
    more = {"item": item, "warnings": [*ALERTS, STOPPED], "locale": "ms" if language == "en" else "en"}
    data = export(api, run, "statement_pdf", statement=made, **more)
    (show / f"statement-warnings-{language}.pdf").write_bytes(data)
    for n in range(len(pypdfium2.PdfDocument(data))):
        picture_of(data, show / f"statement-warnings-{language}-{n + 1}.png", n)
    text = " ".join(text_of(data).split())
    record = text.index("SHA-256 of statement content" if language == "en" else "SHA-256 kandungan pernyataan")
    head = text.index(HEAD[language])
    assert text.rindex("Pn. Kavitha") < head < text.index(SIGNED[language]) < record
    part = text[head:record]
    for wanted in {
        "en": ("could be read. Acknowledged by Nurul Aina on 21 Dec 2026, 12:05:00 (UTC+08:00). “Checked with the officer”",
               "Two parts of the recording overlap but do not agree at: 00:08:00.", "Not acknowledged yet.", "from_the_future",
               "The recording device reported this.", "missing (places where this was noticed: 1, together about 1 min 05 s)",
               "microphone was muted (number: 1, together 20 s)", "The recording ended by itself"),
        "ms": ("dapat dibaca. Diambil maklum oleh Nurul Aina pada 21 Dis 2026, 12:05:00 (UTC+08:00). “Checked with the officer”",
               "Belum diambil maklum.", "Peranti rakaman melaporkan perkara ini.", "yang hilang (tempat ia dikesan: 1, jumlah kira-kira 1 min 05 s)",
               "Rakaman terhenti sendiri"),
    }[language]:  # fmt: skip
        assert wanted in part, wanted
    assert ("Column names" if language == "en" else "Nama lajur") not in text  # only for information
    assert "00:00:08 in the file" not in text and "crashed" not in text and "ranap" not in text  # no list of stretches
    assert is_archival(data)


def test_the_words_are_those_of_the_transcript(api, run):
    transcript = export(api, run, "txt", warnings=ALERTS).decode()
    lines = [line[2:] for line in transcript.splitlines() if line.startswith("! ")]
    text = printed(api, run, ALERTS)
    assert len(lines) == 3 and all(line in text for line in lines)


def test_it_does_not_claim_that_the_witness_confirmed(api, run):
    text = printed(api, run, ALERTS)  # the read-back of this one does not say so
    assert "This record does not say that the witness confirmed it." in text
    assert "not the words that the witness signed. They are not part of the signed statement." in text


def test_a_statement_that_nobody_signed_does_not_speak_of_signed_words(api, run):
    text = printed(api, run, ALERTS, statement(language="en", status="draft", locked_at=None, signatures=[], readback=None))
    assert HEAD["en"] in text and "not the words of the statement. They are not part of the statement." in text
    assert "confirmed and signed" not in text


@pytest.mark.parametrize("warnings", [None, [], [ALERTS[2]]])
def test_nothing_is_printed_without_serious_warnings(api, run, warnings):
    """A guard: passed before."""
    text = printed(api, run, warnings)
    assert HEAD["en"] not in text and "drawn up from" not in text


def test_the_evidence_pack_has_them_in_every_statement(api, run):
    result = run("export", base(api, format="evidence_pack", warnings=[STOPPED], statements=[
        confirmed("en"), confirmed("ms"),
    ]))  # fmt: skip
    texts = [" ".join(text_of(api.blobs[m["blob_id"]]).split()) for m in result["members"] if m["path"].startswith("statement")]
    assert len(texts) == 2
    for text, language in zip(texts, ("en", "ms"), strict=True):
        assert HEAD[language] in text and SIGNED[language] in text
