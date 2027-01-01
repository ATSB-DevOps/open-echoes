"""Section 31 of the contract in exports: marks that went, speakers named afterwards, a dropped interpreter, two warnings of the
API, pauses, and the length that the worker reports. Unless a test says otherwise, it failed before."""

from __future__ import annotations

import re
from pathlib import Path

import pypdfium2
import pytest
from test_capture import gap, made, report
from test_render import base, export, is_archival, picture_of, statement, text_of

from echoes_worker.speech import audio

HEAD = {"en": "Changes about speakers and the read-back", "ms": "Perubahan tentang penutur dan pembacaan semula"}


def removed(**more) -> dict:
    return {
        "block_id": "b9", "segment_ids": ["seg-1"], "by": {"id": "p", "name": "Nurul Aina"}, "at": "2026-12-21T06:30:00Z",
        "version": 2, "how": "block_removed", "moved_to": ["b3", "b2"], "confirmed": True, **more,
    }  # fmt: skip


def named(**more) -> dict:
    return {
        "segment_id": "seg-1", "block_ids": ["b2"], "speaker": "Speaker 2", "version": 3,
        "by": {"id": "q", "name": "Lim Wei"}, "at": "2026-12-21T07:00:00Z", **more,
    }  # fmt: skip


def printed(api, run, language: str = "en", **more) -> str:
    return " ".join(text_of(export(api, run, "statement_pdf", statement=statement(language=language, **more))).split())


@pytest.mark.parametrize("language, wanted", [
    ("en", ["Read back without an interpreter, although version 2 was read back through one.",
            "A mark for words of an unknown speaker was removed", "The part of the statement that rested on these words was deleted.",
            "Place of the words 00:00:08–00:00:15", "21 Dec 2026, 14:30:00 (UTC+08:00) by Nurul Aina, version 2",
            "To Q2, item 3. The mark went with them.", "Somebody had confirmed the part with these words.",
            "A speaker was named afterwards", "Named as Pn. Devi (Speaker 2)",
            "21 Dec 2026, 15:00:00 (UTC+08:00) by Lim Wei, version 3", "Used in Q2"]),
    ("ms", ["Dibacakan semula tanpa jurubahasa, walaupun versi 2 dibacakan melalui jurubahasa.",
            "Tanda bagi perkataan penutur yang tidak diketahui telah dibuang", "Tempat perkataan 00:00:08–00:00:15",
            "21 Dis 2026, 14:30:00 (UTC+08:00) oleh Nurul Aina, versi 2", "Ke S2, perkara 3. Tanda itu turut berpindah.",
            "Penutur dinamakan kemudian", "Dinamakan sebagai Pn. Devi (Speaker 2)", "Digunakan dalam S2"]),
])  # fmt: skip
def test_the_part_stands_after_the_signatures(api, run, show, language, wanted):
    given = statement(language=language, interpreter_dropped=[2], marks_removed=[removed()], speaker_named=[named()])
    data = export(api, run, "statement_pdf", statement=given)
    for n in range(len(pypdfium2.PdfDocument(data))):
        picture_of(data, show / f"traces-{language}-{n + 1}.png", n)
    text = " ".join(text_of(data).split())
    record = text.index("SHA-256 of statement content" if language == "en" else "SHA-256 kandungan pernyataan")
    assert text.rindex("Pn. Kavitha") < text.index(HEAD[language]) < record
    part = text[text.index(HEAD[language]) : record]
    for words in wanted:
        assert words in part, words
    assert not any(code in part for code in ("b9", "b2", "b3", "seg-", "block_removed"))
    assert is_archival(data)


def test_several_versions_with_an_interpreter(api, run):
    assert "although versions 2, 4 were read back through one." in printed(api, run, interpreter_dropped=[2, 4])


def test_a_link_that_went_and_words_that_went_nowhere(api, run):
    text = printed(api, run, marks_removed=[removed(block_id="b1", how="link_removed", moved_to=[], confirmed=False)])
    assert "The link from a part of the statement to these words was removed: Q1." in text
    assert "Echoes did not find them in another part of the statement." in text and "Somebody had confirmed" not in text


def test_what_is_gone_since_is_said_to_be_gone(api, run):
    marks = [
        removed(block_id="x1", how="link_removed", moved_to=["b1", "x2"], segment_ids=["x3"]),
        removed(how="from_the_future"),
    ]
    text = printed(api, run, marks_removed=marks, speaker_named=[named(segment_id="x4", block_ids=["x5", "x6"], by=None)])
    assert "to these words was removed: a part that is no longer in the statement." in text
    assert (
        "To Q1, a part that is no longer in the statement." in text
        and "Used in a part that is no longer in the statement" in text
    )
    assert text.count("No longer in the transcript under this number.") == 2
    assert "This export cannot explain how." in text and "from_the_future" not in text and "None" not in text


def test_a_name_that_somebody_typed_stays_one_name(api, run):
    people = [{"label": "Speaker 2", "name": "Ali\n\nUsed in Q1\N{RIGHT-TO-LEFT OVERRIDE}<b>", "role": "witness"}]
    given = statement(language="en", speaker_named=[named()])
    text = " ".join(text_of(export(api, run, "statement_pdf", statement=given, speakers=people)).split())
    assert "Named as Ali Used in Q1<b> (Speaker 2)" in text


@pytest.mark.parametrize("empty", [None, []])
def test_nothing_is_printed_without_changes(api, run, empty):
    """A guard: passed before."""
    text = printed(api, run, interpreter_dropped=empty, marks_removed=empty, speaker_named=empty)
    assert HEAD["en"] not in text and "without an interpreter" not in text and "removed" not in text


def test_the_evidence_pack_has_them(api, run):
    result = run("export", base(api, format="evidence_pack", statements=[
        statement(language="en"), statement(language="en", marks_removed=[removed()], speaker_named=[named()], interpreter_dropped=[1]),
    ]))  # fmt: skip
    texts = [text_of(api.blobs[m["blob_id"]]) for m in result["members"] if m["path"].startswith("statement")]
    assert [HEAD["en"] in " ".join(t.split()) for t in texts] == [False, True]


# Warnings that the API raises ---------------------------------------------------------------------------------------


def serious(code: str, **params) -> list[dict]:
    return [{"id": "w", "code": code, "serious": True, "params": params, "acknowledged_by": None}]


EARLIER = {"earlier": 2, "missing": 3, "missing_ms": 85_000, "ended_by_itself": True, "report_given": False}


@pytest.mark.parametrize("form", ["txt", "pdf", "docx", "section90a_pdf", "statement_pdf"])
def test_an_interruption_reported_for_an_earlier_upload(api, run, form):
    more = {"statement": statement(language="en")} if form == "statement_pdf" else {}
    text = " ".join(made(api, run, form, None, warnings=serious("earlier_interruption_reported", **EARLIER), **more).split())
    text = re.sub(r" Suruhanjaya Contoh CONFIDENTIAL Echoes · \S+ Page \d+ of \d+", "", text)  # the sentence goes over two pages
    assert "was uploaded before (times: 2). At that time the recording device reported an interruption" in text
    assert "sound is missing or silent (places where this was noticed: 3, together about 1 min 25 s)." in text
    assert "The recording ended by itself, nobody stopped it." in text
    assert "This time the file came without any report of the device." in text


def test_an_interruption_reported_for_an_earlier_upload_in_other_cases(api, run):
    given = {**EARLIER, "missing": 0, "missing_ms": 0, "report_given": True}
    text = made(api, run, "txt", None, warnings=serious("earlier_interruption_reported", **given))
    assert (
        "did not measure: the recording ended by itself" in text and "came with a different report." in text and "0 s" not in text
    )
    text = made(api, run, "txt", None, warnings=serious("earlier_interruption_reported", **EARLIER), locale="ms")
    assert (
        "pernah dimuat naik sebelum ini (bilangan kali: 2)" in text and "tidak diukur oleh Echoes: ada bunyi yang hilang" in text
    )
    assert "Rakaman terhenti sendiri" in text and "tanpa sebarang laporan peranti" in text


@pytest.mark.parametrize("locale, reported, measured, pauses, wanted", [
    ("en", 1_740_000, 600_000, True, "The recording device reported a length of 29 min 00 s, but Echoes measured 10 min 00 s. The file is "
     "shorter than the device says by 19 min 00 s. Sound may be missing. Not acknowledged"),
    ("en", 600_000, 720_000, False, "The file is longer than the device says by 2 min 00 s. The device did not say whether the recording"),
    ("ms", 1_740_000, 600_000, True, "Peranti rakaman melaporkan tempoh 29 min 00 s, tetapi Echoes mengukur 10 min 00 s. Fail ini lebih pendek"),
    ("ms", 600_000, 720_000, False, "lebih panjang daripada laporan peranti sebanyak 2 min 00 s. Peranti tidak menyatakan sama ada"),
])  # fmt: skip
def test_the_length_that_the_device_reported(api, run, locale, reported, measured, pauses, wanted):
    params = {"reported_ms": reported, "measured_ms": measured, "pauses_known": pauses}
    assert wanted in made(api, run, "txt", None, warnings=serious("recording_length_differs", **params), locale=locale)


def test_the_worker_does_not_raise_what_the_api_raises():
    """A guard: passed before."""
    codes = ("earlier_interruption_reported", "recording_length_differs", "recording_interrupted")
    root = Path(audio.__file__).parents[1]
    having = {p.relative_to(root).as_posix() for p in root.rglob("*.py") if any(code in p.read_text() for code in codes)}
    assert having <= {"render/alerts.py"}


# The report of the device -------------------------------------------------------------------------------------------


@pytest.mark.parametrize("form", ["txt", "pdf", "docx", "section90a_pdf", "vtt"])
def test_a_pause_is_not_missing_sound(api, run, form):
    text = " ".join(made(api, run, form, {**report(reason=None), "paused_ms": 65_000}).replace(": ", " ").split())
    assert "Paused by a person Together 1 min 05 s. This is not missing sound." in text
    assert "The device reports nothing missing." in text


@pytest.mark.parametrize("paused", [{}, {"paused_ms": None}, {"paused_ms": 0}])
def test_without_a_pause_nothing_is_said(api, run, paused):
    """A guard: passed before."""
    text = made(api, run, "txt", {**report(gap(16_000, 2000)), **paused})
    assert "Paused" not in text and "What the recording device reported" in text


# The length ---------------------------------------------------------------------------------------------------------

SOUND = ["-f", "lavfi", "-i", "sine=frequency=300:sample_rate=44100:duration=12.3"]
FILMED = ["-f", "lavfi", "-i", "testsrc=size=160x120:rate=10:duration=20", *SOUND]
FORMATS = {
    "a.wav": [], "a.mp3": [], "bare.mp3": ["-q:a", "6", "-write_xing", "0"], "a.flac": [], "a.opus": ["-c:a", "libopus"],
    "a.webm": ["-c:a", "libopus"], "live.webm": ["-c:a", "libopus", "-live", "1"], "a.aac": ["-c:a", "aac"], "a.m4a": ["-c:a", "aac"],
    "a.wma": ["-c:a", "wmav2"], "a.3gp": ["-c:a", "aac", "-ar", "16000"], "a.ts": ["-c:a", "aac"], "a.caf": [], "a.aiff": [],
    "late.mkv": ["-c:a", "libopus", "-output_ts_offset", "600"], "film.mp4": ["-c:v", "mpeg4", "-c:a", "aac"],
}  # fmt: skip


@pytest.mark.parametrize("name", FORMATS)
def test_the_length_is_that_of_the_decoded_sound(tmp_path, name):
    """A guard: passed before. The API compares this length with the report of the device."""
    import subprocess

    target = tmp_path / name
    source = FILMED if name.startswith("film") else SOUND
    subprocess.run(["ffmpeg", "-loglevel", "error", *source, *FORMATS[name], str(target)], check=True)
    work = tmp_path / "work"
    work.mkdir()
    samples = audio.decode(target, audio.probe(target, work, lambda: None), work, lambda: None)
    assert abs(len(samples) * 1000 // audio.RATE - 12_300) <= 60
