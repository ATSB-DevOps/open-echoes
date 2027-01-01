"""Repairs of the third review round: every file says by itself what is wrong with its source, its records and the audit log."""

import io
import json
import zipfile

import files
import pytest
from test_audit3 import shown
from test_render import base, export, statement, text_of, translation

from echoes_worker.render.labels import Labels

GOOD, BAD = {"valid": True, "problem": None, "broken_at": None}, {"valid": False, "problem": "shortened", "broken_at": None}
AT = "2026-12-25T03:00:00Z"
PASSED = {"checked_at": AT, "department": GOOD, "platform": GOOD}
FAILED = {**PASSED, "department": BAD}
WARNINGS = [
    {"id": "w1", "code": "media_incomplete", "serious": True, "params": {"expected_ms": 120_000, "decoded_ms": 74_000}},
    {"id": "w2", "code": "other_audio_tracks", "serious": False, "params": {"count": 1}},
]
PAPERS = ["pdf", "docx", "txt", "json", "section90a_pdf", "statement_pdf"]
SUBTITLES = ["srt", "vtt"]


def record(problems: int) -> dict:
    return {"seq": 4, "problems": [f"Problem number {n}." for n in range(1, problems + 1)], "not_checked": []}


def words(data: bytes, form: str) -> str:
    text = shown(data, form)
    if form == "json":
        text = " ".join(json.loads(text)["notices"])
    return " ".join(text.replace("NOTE", " ").split())


def quiet(api, run, form: str, **more) -> str:
    """An export of a source about which there is nothing to say."""
    context = {"statement": statement(language="en"), "evidence": {}, **more}
    return words(export(api, run, form, **context), form)


def says_all(text: str, form: str, problems: int) -> None:
    assert "the audit log failed its check" in text or "the audit log that this sheet relies on failed its check" in text
    assert "the records of this item contradict the audit log" in text
    if form == "srt":  # the picture has room for the fact only
        assert "Warnings about the source: 1." in text
        return
    assert "The recording is not complete" in text and "entries at the end are missing" in text
    assert "Problem number 1." in text and (f"Problem number {min(problems, 20)}." in text)
    assert "Problem number 21." not in text and ("And 1 more that are not listed here." in text) == (problems == 21)


# B-19, B-20: the same warnings in every format ------------------------------------------------------------------------


@pytest.mark.parametrize("problems", [1, 20, 21])
@pytest.mark.parametrize("form", [*PAPERS, *SUBTITLES])
def test_b20_every_format_carries_the_same_warnings(api, run, form, problems):
    says_all(quiet(api, run, form, audit_check=FAILED, record_check=record(problems), warnings=WARNINGS), form, problems)


@pytest.mark.parametrize("form", [*PAPERS, *SUBTITLES])
def test_b20_without_a_fault_no_format_warns(api, run, form):
    text = quiet(api, run, form, audit_check=PASSED, record_check=record(0), warnings=[])
    assert "NOT CONFIRMED" not in text and "Warnings about the source:" not in text and "FAILED" not in text


def test_b19_every_member_of_a_pack_carries_them_by_itself(api, run):
    more = {"evidence": {}, "statements": [statement(language="en")], "audit_check": FAILED, "record_check": record(21)}
    result = run("export", base(api, format="evidence_pack", warnings=WARNINGS, **more))
    assert len(result["members"]) == 5
    for member in result["members"]:
        form = member["path"].rpartition(".")[2]
        says_all(words(api.blobs[member["blob_id"]], form), form, 21)


def test_b19_the_sheet_in_a_pack_shows_the_check_of_the_log_like_the_single_one(api, run):
    more = {"evidence": {}, "audit_check": PASSED, "record_check": record(0)}
    result = run("export", base(api, format="evidence_pack", **more))
    [sheet] = [m for m in result["members"] if m["path"].startswith("section-90a")]
    for text in (text_of(api.blobs[sheet["blob_id"]]), text_of(export(api, run, "section90a_pdf", **more))):
        assert "Check of the audit log" in text and text.count("passed its check") == 2 and "NOT CONFIRMED" not in text


def test_a_sheet_without_a_check_says_so(api, run):
    text = " ".join(text_of(export(api, run, "section90a_pdf", evidence={})).split())
    assert "does not say whether the audit logs passed a check" in text and "whether the records of the item agree" in text
    found = {**record(0), "not_checked": ["model calls", "certificates"]}
    text = " ".join(text_of(export(api, run, "section90a_pdf", evidence={}, audit_check=PASSED, record_check=found)).split())
    assert "does not say whether" not in text and "model calls; certificates" in text


def test_b20_the_json_has_the_checks_as_data_near_its_schema(api, run):
    found = record(21)
    data = json.loads(export(api, run, "json", audit_check=FAILED, record_check=found, warnings=WARNINGS))
    assert list(data)[:4] == ["schema", "notices", "audit_check", "record_check"]
    assert data["audit_check"] == FAILED and data["record_check"] == found  # all of them, not only the first 20
    assert json.loads(export(api, run, "json"))["record_check"] is None  # nobody checked, which is not the same as no problems


@pytest.mark.parametrize("form", SUBTITLES)
def test_the_warning_of_subtitles_changes_no_time_and_no_words(api, run, form):
    def cues(text: str) -> list[str]:
        return [part.split("\n", 1)[-1] if form == "srt" else part for part in text.strip().split("\n\n") if "-->" in part]

    plain, warned = (cues(export(api, run, form, **more).decode()) for more in ({}, {"audit_check": FAILED, "warnings": WARNINGS}))
    stamps = [[c.split("\n")[0] for c in one] for one in (plain, warned)]
    assert set(stamps[0]) <= set(stamps[1]) and len(stamps[1]) <= len(stamps[0]) + 1
    assert plain[-1] == warned[-1]


@pytest.mark.parametrize("form", ["pdf", "docx", "txt", "srt", "vtt"])
def test_lines_with_other_numbers_are_marked_in_an_exported_translation(api, run, form):
    rendition = translation()
    # The second one was written by a person since, and what a person wrote is not checked.
    rendition["numbers_differ"] = ["seg-0", "seg-2"]
    text = " ".join(shown(export(api, run, form, rendition=rendition), form).split())
    assert text.count("[numbers differ]") == 1 or form == "pdf" and "numbers differ" in text
    assert 'Lines marked "numbers differ"' in text
    clean = " ".join(shown(export(api, run, form, rendition=translation()), form).split())
    assert "numbers differ" not in clean


# Translated files ------------------------------------------------------------------------------------------------------


def everything_in(data: bytes, form: str) -> str:
    """All text of a file, with remarks and notes."""
    if form not in ("docx", "xlsx", "pptx"):
        return " ".join((text_of(data) if data.startswith(b"%PDF") else data.decode()).split())
    parts = zipfile.ZipFile(io.BytesIO(data))
    return " ".join(parts.read(n).decode() for n in parts.namelist() if n.endswith(".xml"))


def small(form: str) -> bytes:
    from test_round1 import small_files

    if form == "pdf":
        return files.pdf(["The meeting begins in the large room."])
    return {name.rpartition(".")[2]: data for name, data in small_files().items()}[form]


@pytest.mark.parametrize("form", ["docx", "xlsx", "pptx", "html", "txt", "md", "srt", "vtt", "pdf"])
def test_a_translated_file_carries_the_warnings_about_its_source(api, run, form):
    from test_audit2 import translated

    data = small(form)
    warnings = [{"id": "w1", "code": "encoding_guessed", "serious": True, "params": {"charset": "windows-1252"}, "note": "Seen it"}]
    told = everything_in(translated(api, run, data, f"a.{form}", warnings=warnings)[0], form)
    if form in SUBTITLES:
        assert "Warnings about the source: 1." in told and "Amaran tentang sumber: 1." in told
    else:
        assert "windows-1252" in told
    assert "Warnings about the source" not in everything_in(translated(api, run, data, f"a.{form}", warnings=[])[0], form)


@pytest.mark.parametrize("form", ["txt", "srt"])
def test_a_translated_file_names_the_places_whose_numbers_differ(tmp_path, form):
    from echoes_worker.documents import textfiles
    from echoes_worker.documents.ops import rewrite

    source = tmp_path / f"a.{form}"
    source.write_text("Paid 250.\n" if form == "txt" else "1\n00:00:02,000 --> 00:00:04,000\nPaid 250.\n")
    [unit] = textfiles.units(textfiles.parts_of(str(source), form)[0])
    for odd in ([unit.locator], []):
        target = source.with_name(f"out.{form}")
        rewrite(str(source), form, {unit.locator: "Dibayar 520."}, "ms", str(target), [], odd=odd)
        text = " ".join(target.read_text().split())
        said = "[numbers differ / nombor berbeza]" in text if form == "srt" else "The numbers in these places" in text
        assert said == bool(odd) and "Dibayar 520." in text


# B-18: the certificate of a disposal is the only source of its paper ---------------------------------------------------


def test_b18_each_field_of_the_disposal_comes_from_what_the_certificate_says(api, run):
    item = {
        "id": "11111111-2222-4333-8444-555555555555", "kind": "document", "classification": "secret",
        "classification_label": {"en": "Secret level", "ms": "Tahap rahsia"}, "sha256": "ab" * 32, "size": 4_194_304,
        "created_at": "2026-01-02T03:04:00Z",
    }  # fmt: skip
    disposal = {
        "reason": "Retention ended", "disposed_at": "2026-12-20T03:00:00Z", "disposed_by": "Admin", "retention_until": "2026-11-30T00:00:00Z",
        "segments": 17, "blobs": 5, "renditions": 3, "statements": 2, "key_destroyed": True, "files_removed": True,
    }  # fmt: skip
    context = {
        "format": "disposal_certificate", "item": item, "disposal": disposal, "audit_check": PASSED, "locale": "en",
        "timezone": "Asia/Kuala_Lumpur", "organisation": "Contoh", "department": "Unit", "generated_at": AT, "generated_by": "Lim",
        "app_version": "0.1.0",
    }  # fmt: skip
    text = " ".join(text_of(api.blobs[run("export", context)["blob_id"]]).split())
    for wanted in (item["id"], "Secret level", "4.0 MB", "2 Jan 2026", "30 Nov 2026", "20 Dec 2026", "17", "Retention ended"):
        assert wanted in text, wanted
    assert "abab" in text and "Document" in text


@pytest.mark.parametrize("locale", ["en", "ms"])
def test_the_new_sentences_exist_in_both_languages(locale):
    say = Labels(locale)
    for problem in ("entry_changed", "shortened", "no_checkpoint", "checkpoint_missing", "not_checked"):
        assert say(f"log_{problem}")
