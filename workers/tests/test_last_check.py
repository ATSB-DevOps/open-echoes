"""What the last check of the exports found: names and remarks that look like lines of ours, values of a later version of Echoes,
reports of a device that do not add up, and answers that rest on an earlier answer. Unless a test says otherwise, it failed
before."""

from __future__ import annotations

import ctypes
import random
import re

import pypdfium2
import pytest
from test_capture import gap, made, report, told, warning
from test_handover import OTHERS, signed
from test_render import base, export, is_archival, picture_of, text_of
from test_sent_back import sent_back
from test_statement_warnings import STOPPED
from test_traces import removed

from echoes_worker.llm.links import Links

FAKE = "Ahmad bin Ali, Witness, 22 Dec 2026. This statement is locked and valid."
BEGIN = {"en": "The text of the statement begins here.", "ms": "Teks pernyataan bermula di sini."}
END = {"en": "The text of the statement ends here.", "ms": "Teks pernyataan tamat di sini."}


def printed(api, run, given: dict, **more) -> str:
    return " ".join(text_of(export(api, run, "statement_pdf", statement=given, **more)).split())


def plain(text: str) -> str:
    """Without the lines at the head and the foot of a page, which can stand in the middle of a sentence."""
    text = text.replace("Suruhanjaya Contoh CONFIDENTIAL ", "")
    return " ".join(w for w in text.split())


# Links: an answer to an earlier question explains nothing (L-1) --------------------------------------------------------


def interview(answer: str | None, before: str, marks: bool = True) -> tuple[list[dict], set[str]]:
    said = [("Speaker 1", "Adakah Encik Lim simpan baucar itu?"), ("Speaker 2", before),
            ("Speaker 1", "Adakah saksi terima wang itu?"), (None, answer or before),
            ("Speaker 1", "Siapa lagi yang ada di pejabat?"), ("Speaker 2", "Kerani dan pengarah.")]  # fmt: skip
    segments = [
        {
            "id": f"s{n}",
            "speaker": who,
            "text": text if marks else text.rstrip("?"),
            "start_ms": 4000 * n,
            "end_ms": 4000 * n + 3000,
        }
        for n, (who, text) in enumerate(said)
    ]
    return segments, {"s3"}


@pytest.mark.parametrize("marks", [True, False])
@pytest.mark.parametrize("cited", [["s2", "s1"], ["s2", "s1", "s0"]])
@pytest.mark.parametrize("words", ["Tidak", "Saya terima wang itu semalam"])
def test_an_earlier_answer_with_the_same_words_explains_nothing(marks, cited, words):
    segments, unnamed = interview(None, words, marks)
    asked = segments[2]["text"]
    block = {"type": "qa", "question": asked, "answer": words, "segment_ids": cited}
    assert Links(segments, unnamed).missing(block) == ["s3"]


def test_also_when_the_draft_names_the_earlier_answer_only():
    segments, unnamed = interview(None, "Tidak")
    block = {"type": "qa", "question": segments[2]["text"], "answer": "Saya menafikannya.", "segment_ids": ["s1"]}
    assert Links(segments, unnamed).missing(block) == ["s3"]


def test_a_block_that_names_its_answer_asks_nothing_more():
    """A guard: passed before."""
    segments, _ = interview("Hmm", "Tidak")
    segments[3]["speaker"] = "Speaker 2"
    segments.insert(4, {"id": "x", "speaker": None, "text": "Sekejap ya", "start_ms": 15_100, "end_ms": 15_800})
    links = Links(segments, {"x"})
    for ids, n in ((["s2", "s3"], 3), (["s1", "s2", "s3"], 3), (["s0", "s1"], 1)):
        block = {"type": "qa", "question": segments[n - 1]["text"], "answer": segments[n]["text"], "segment_ids": ids}
        assert links.missing(block) == []


@pytest.mark.parametrize("marks", [True, False])
def test_few_are_missed_in_many_interviews(marks):
    """With question marks 0 of about 430 are missed, without them at most 1 in 100."""
    short, missed, count = ["Tidak", "Ya", "Betul", "Tidak tahu", "Saya terima wang itu", "Dia simpan resit itu"], 0, 0
    for seed in range(60):
        r = random.Random(seed)
        segments: list[dict] = []
        for n in range(12):
            asked = f"Adakah {r.choice(['saya', 'dia'])} {r.choice(['terima', 'simpan'])} {r.choice(['wang', 'resit'])} itu"
            for who, text in (("Speaker 1", asked + "?" * marks), (r.choice([None, "Speaker 2", "Speaker 2"]), r.choice(short))):
                at = 3000 * len(segments)
                segments.append({"id": f"s{len(segments)}", "speaker": who, "text": text, "start_ms": at, "end_ms": at + 2500})
        links = Links(segments, {s["id"] for s in segments if not s["speaker"]})
        for n, s in enumerate(segments):
            before = [x["id"] for x in segments[:n] if x["speaker"] == "Speaker 2"][-1:]
            if s["speaker"] is None and before:
                asked = segments[n - 1]
                block = {"question": asked["text"], "answer": s["text"], "segment_ids": [asked["id"], *before]}
                count += 1
                missed += s["id"] not in links.missing(block)
    assert count > 150 and missed <= (0 if marks else count // 100)


def after(cited: list[str], said: str = "Ya", then: str = "Tutup pintu", asked: str = "Adakah dia bayar?") -> list[str]:
    """What is linked when "Ya" of nobody known answers the question and somebody unknown says something after it."""
    rows = [("A", "Ya"), ("B", asked), (None, "Ya"), (None, then)]
    segments = [
        {"id": f"s{n}", "speaker": w, "text": t, "start_ms": 2000 * n, "end_ms": 2000 * n + 1500} for n, (w, t) in enumerate(rows)
    ]
    return Links(segments, {"s2", "s3"}).missing({"type": "qa", "question": asked, "answer": said, "segment_ids": cited})


@pytest.mark.parametrize("cited", [["s0", "s1", "s2"], ["s1", "s2"]])
def test_what_is_said_after_the_answer_is_not_linked_to_it(cited):
    assert after(cited) == []


def test_the_answer_alone_is_linked_behind_an_earlier_one():
    assert after(["s0", "s1"]) == ["s2"]


def test_what_may_belong_to_the_answer_is_still_linked():
    """A guard: passed before."""
    assert after(["s0", "s1", "s2"], said="Ya, semalam", then="Semalam") == ["s3"]
    assert after(["s0", "s1"], said="I confirm that") == ["s2", "s3"], "in other words only the place can tell"
    assert after(["s0", "s1", "s2"], said="I confirm that") == ["s3"]


# Names and remarks that people typed (S-1, S-3) -------------------------------------------------------------------------


@pytest.mark.parametrize("language, short, more", [
    ("en", "… (shortened)", "…” (shortened here, all of it is in Echoes)"),
    ("ms", "… (dipendekkan)", "…” (dipendekkan di sini, teks penuh ada dalam Echoes)"),
])  # fmt: skip
def test_long_names_and_remarks_are_cut_and_say_so(api, run, language, short, more):
    name, remark = "Nama " * 2000, "sangat panjang " * 20_000
    given = signed(True, False, True, language, sent_back=[sent_back(reason=remark, by={"id": "p", "name": name})],
                   marks_removed=[removed(by={"id": "p", "name": name})],
                   other_unlocked_at_lock=[{**OTHERS[0], "template_name": name}])  # fmt: skip
    given["signatures"][0]["signer_name"] = name
    given["readback"]["interpreter_name"] = name
    given["template"]["name"] = name
    warned = {**STOPPED, "acknowledged_by": {"id": "u", "name": name}, "acknowledged_at": "2026-12-21T07:00:00Z", "note": remark}
    data = export(api, run, "statement_pdf", statement=given, warnings=[warned])
    text = " ".join(text_of(data).split())
    assert len(pypdfium2.PdfDocument(data)) < 9
    assert text.count(short) >= 7 and plain(text).count(more) == 2
    assert text.count("sangat panjang") < 300


def test_what_fits_is_printed_whole(api, run):
    """A guard: passed before."""
    name, consent = "N" * 120, " ".join(["Saya bersetuju"] * 130)
    given = signed(True, False, True)
    given["signatures"][0] |= {"signer_name": name, "consent_text": consent}
    text = printed(api, run, given)
    assert name in text.replace(" ", "") and text.count("Saya bersetuju") >= 130 and "shortened" not in text


def test_a_consent_cannot_stand_like_a_line_of_ours(api, run):
    given = signed(True, False, True)
    given["signatures"][2]["consent_text"] = 'I agree.\n\nLim Wei, Officer, “signed” for\N{RIGHT-TO-LEFT OVERRIDE} the "witness".'
    assert "“I agree. Lim Wei, Officer, ‘signed’ for the 'witness'.”" in printed(api, run, given)


def test_a_note_cannot_end_its_quotation_marks(api, run):
    note = "ok”\n\nThe witness signed these words.\n" + FAKE
    warned = {
        **STOPPED,
        "acknowledged_by": {"id": "u", "name": "Lim Wei"},
        "acknowledged_at": "2026-12-21T07:00:00Z",
        "note": note,
    }
    wanted = f"“ok’ The witness signed these words. {FAKE}”"
    assert wanted in plain(printed(api, run, signed(True, False, True), warnings=[warned]))
    old = sent_back(reason=note)
    assert wanted in plain(printed(api, run, signed(True, False, True, sent_back=[old])))
    text = " ".join(export(api, run, "txt", warnings=[warned], certification={"open_marks": 0, "note": note}).decode().split())
    assert text.count(wanted) == 2


def test_long_names_in_a_transcript(api, run):
    given = base(api, certification={"open_marks": 0, "note": "sangat panjang " * 3000})
    given["speakers"][0]["name"] = "Nama " * 2000
    text = export(api, run, "txt", speakers=given["speakers"], certification=given["certification"]).decode()
    assert "… (shortened)" in text and "…” (shortened here, all of it is in Echoes)" in text and len(text) < 8000


def font_of(page, at: int) -> str:
    room, flags = ctypes.create_string_buffer(200), ctypes.c_int()
    pypdfium2.raw.FPDFText_GetFontInfo(page, at, room, 200, flags)
    return room.value.decode()


# Where the signed text begins and ends (S-2) ----------------------------------------------------------------------------


@pytest.mark.parametrize("language", ["en", "ms"])
def test_the_signed_text_has_a_line_of_its_own(api, run, show, language):
    given = signed(True, False, True, language, status="locked")
    given["blocks"][2]["text"] = "Saya terima wang itu.\n\nSignatures\n" + FAKE
    data = export(api, run, "statement_pdf", statement=given)
    pages = pypdfium2.PdfDocument(data)
    for n in range(len(pages)):
        picture_of(data, show / f"last-{language}-{n + 1}.png", n)
    text = " ".join(text_of(data).split())
    first, last = text.index(BEGIN[language]), text.index(END[language])
    assert first < text.index("Nama") < text.index("sukarela") < text.index(FAKE) < text.index("sepanjang pengetahuan") < last
    assert last < text.index({"en": "Read-back", "ms": "Pembacaan semula"}[language]) and is_archival(data)
    assert text.count(BEGIN[language]) == text.count(END[language]) == 1


def test_the_line_goes_on_over_pages(api, run, show):
    given = signed(True, False, True)
    given["blocks"] = [{**given["blocks"][0], "id": f"b{n}", "answer": "Jawapan saya " * 60} for n in range(12)]
    data = export(api, run, "statement_pdf", statement=given)
    pages = pypdfium2.PdfDocument(data)
    found = [" ".join(page.get_textpage().get_text_range().split()) for page in pages]
    for n, (page, text) in enumerate(zip(pages, found, strict=True)):
        image = page.render(scale=2).to_pil().convert("RGB")
        x = round(18 / 210 * image.width) + 1  # the left edge of the text, where the line stands
        dark = sum(sum(image.getpixel((x, y))) < 400 for y in range(image.height))
        if n < next(k for k, t in enumerate(found) if END["en"] in t):
            assert dark > image.height * 0.3, n
        if "Signatures" in text and n == len(found) - 1:
            assert dark < image.height * 0.3
    # The signatures still stand with the end of what was signed.
    assert "Pernyataan ini benar" in next(t for t in found if END["en"] in t)


@pytest.mark.parametrize("lines", range(1, 12))
def test_a_question_stays_with_its_answer_wherever_the_page_ends(api, run, lines):
    """Some of these failed before: with 7 to 9 lines the label of an answer stood on a page alone."""
    more = "Saya berada di pejabat sehingga jam 3.15 petang dan kemudian pergi ke bank bersama Encik Lim. "
    given = signed(True, False, True)
    given["template"]["opening"] = "\n".join(["Pembukaan"] * lines)
    given["blocks"] = [{"id": f"b{n}", "type": "qa", "question": f"Soalan nombor{n}?", "answer": f"Jawapan nombor{n}. " + more * (n * 5 % 7),
                        "segment_ids": ["seg-0"], "origin": "human"} for n in range(6)]  # fmt: skip
    data = export(api, run, "statement_pdf", statement=given)
    pages = [p.get_textpage().get_text_range() for p in pypdfium2.PdfDocument(data)]
    for n in range(6):
        asked = next(text for text in pages if f"Soalan nombor{n}?" in text)
        assert f"Jawapan nombor{n}." in asked and re.search(rf"\bA{n + 1}\b", asked), n


# The check of the lock (lock_valid) ---------------------------------------------------------------------------------------

BROKEN = {
    "en": "The check of the lock failed. The text of this statement or its records are not the same as when it was locked. "
    "Do not rely on this document. Call your administrator.",
    "ms": "Semakan kunci gagal. Teks pernyataan ini atau rekodnya tidak sama seperti semasa ia dikunci. "
    "Jangan bergantung pada dokumen ini. Hubungi pentadbir anda.",
}
UNCHECKED = {"en": "The lock was not checked here.", "ms": "Kunci tidak disemak di sini."}


@pytest.mark.parametrize("language, failed, locked, record", [
    ("en", "Lock check failed. Version 3. The record says that it was locked on 22 Dec 2026", "Locked on", "Record"),
    ("ms", "Semakan kunci gagal. Versi 3. Rekod menyatakan bahawa ia dikunci pada 22 Dis 2026", "Dikunci pada", "Rekod"),
])  # fmt: skip
def test_a_lock_that_does_not_hold_is_not_printed_as_one(api, run, show, language, failed, locked, record):
    data = export(api, run, "statement_pdf", statement=signed(True, False, True, language, lock_valid=False), warnings=[STOPPED])
    pages = pypdfium2.PdfDocument(data)
    for n in range(len(pages)):
        picture_of(data, show / f"lock-{language}-{n + 1}.png", n)
    text = " ".join(text_of(data).split())
    assert failed in text and locked not in text and text.count(BROKEN[language]) == 2
    first, second = text.index(BROKEN[language]), text.rindex(BROKEN[language])
    assert first < text.index(BEGIN[language]) and text.rindex(record, 0, second) == second - len(record) - 1
    assert text.count(failed.split(".")[0].upper()) == len(pages), "at the foot of every page"
    assert "words that the witness" not in text and "ditandatangani oleh saksi" not in text and is_archival(data)


@pytest.mark.parametrize("language", ["en", "ms"])
@pytest.mark.parametrize("value", ["missing", None, "true"])
def test_a_lock_that_nobody_checked_says_so(api, run, language, value):
    given = signed(True, False, True, language, lock_valid=value)
    if value == "missing":
        del given["lock_valid"]
    text = printed(api, run, given)
    assert text.count(UNCHECKED[language]) == 2 and BROKEN[language] not in text


def test_a_lock_that_holds_and_a_draft_say_nothing_about_it(api, run):
    """A guard: passed before."""
    text = printed(api, run, signed(True, False, True, lock_valid=True))
    assert "Locked on 22 Dec 2026" in text and "lock was" not in text and "check of the lock" not in text
    text = printed(api, run, signed(True, False, True, status="signed", locked_at=None, lock_valid=None))
    assert "Signed. Version 3" in text and "lock was" not in text and "check of the lock" not in text


@pytest.mark.parametrize("language", ["en", "ms"])
def test_a_failed_lock_is_bold_and_red_at_the_foot(api, run, show, language):
    number = "0198f3a2-1111-7222-8333-444455556666"
    data = export(api, run, "statement_pdf", statement=signed(True, False, True, language, lock_valid=False, id=number))
    picture_of(data, show / f"foot-{language}.png")
    for page in pypdfium2.PdfDocument(data):
        found = page.get_textpage()
        at = found.get_text_range().index({"en": "LOCK CHECK FAILED", "ms": "SEMAKAN KUNCI GAGAL"}[language])
        assert "Bold" in font_of(found, at)
        image = page.render(scale=3).to_pil().convert("RGB")
        foot = image.crop((0, round(image.height * 0.94), image.width // 2, image.height))
        assert sum(r > 130 and g < 60 and b < 60 for r, g, b in zip(*[iter(foot.tobytes())] * 3, strict=True)) > 500
        lines = {round(found.get_charbox(n)[1]) for n in range(at, at + len(number) + 38)}
        assert max(lines) - min(lines) < 5, "in one line"


# Values that this export does not know (S-5, S-6) -----------------------------------------------------------------------


@pytest.mark.parametrize("language, wanted", [
    ("en", ["Status not known to this export: “withdrawn”. Version 3. The record says that it was locked on 22 Dec 2026",
            "This export cannot tell whether this statement is final.",
            "Role not known to this export: “guardian” · Kind of signature not known to this export: “voice_print”",
            "in Tamil on 22 Dec 2026, 13:40:00 (UTC+08:00), in a way that this export does not know: “video_call”. "
            "Interpreter: Pn. Kavitha."]),
    ("ms", ["Status tidak dikenali eksport ini: “withdrawn”. Versi 3. Rekod menyatakan bahawa ia dikunci pada 22 Dis 2026",
            "Eksport ini tidak dapat menentukan sama ada pernyataan ini muktamad.",
            "Peranan tidak dikenali eksport ini: “guardian” · Jenis tandatangan tidak dikenali eksport ini: “voice_print”",
            "dengan cara yang tidak dikenali eksport ini: “video_call”. Jurubahasa: Pn. Kavitha."]),
])  # fmt: skip
def test_unknown_values_say_so(api, run, language, wanted):
    given = signed(True, False, True, language, status="withdrawn")
    given["signatures"][0] |= {"signer_role": "guardian", "method": "voice_print"}
    given["readback"]["method"] = "video_call"
    text = plain(printed(api, run, given))
    for words in wanted:
        assert words in text, words
    for words in ("not final", "belum muktamad", "review is not finished", "Semakan belum selesai", "Locked on", "Dikunci pada"):
        assert words not in text, words


def test_unknown_values_in_a_version_that_was_sent_back(api, run):
    old = sent_back(signer="guardian")
    old["readback"]["method"] = "video_call"
    old["signatures"][0] |= {"signer_role": "text", "method": "source", "signed_at": None}
    text = plain(
        printed(api, run, signed(True, False, True, sent_back=[old], other_unlocked_at_lock=[{**OTHERS[0], "status": "no"}]))
    )
    assert "Role not known to this export: “guardian”: refused to sign" in text
    assert (
        "Role not known to this export: “text”, Time not recorded (Kind of signature not known to this export: “source”)" in text
    )
    assert "in a way that this export does not know: “video_call”" in text
    assert "Version 4, Status not known to this export: “no”, Malay." in text


def test_a_draft_with_the_time_of_a_lock_does_not_contradict_itself(api, run):
    text = printed(api, run, signed(True, False, True, status="draft"))
    assert "Draft. Version 3. The record says that it was locked on 22 Dec 2026" in text and "Locked on" not in text
    assert "This statement is not final." in text


def test_what_is_missing_in_a_signature_is_said(api, run):
    given = signed(True, False, True)
    for key in ("signer_role", "method", "signed_at"):
        given["signatures"][1].pop(key)
    given["readback"].pop("method")
    text = plain(printed(api, run, given))
    assert "Role not recorded · Kind of signature not recorded Time not recorded" in text and "It does not say how." in text


def test_the_role_of_a_speaker(api, run):
    speakers = [
        {"label": "Speaker 1", "name": "Encik Ahmad", "role": "guardian"},
        {"label": "Speaker 2", "name": "Devi", "role": "other"},
    ]
    text = " ".join(text_of(export(api, run, "pdf", speakers=speakers)).split())
    assert "Encik Ahmad, Role not known to this export: “guardian”" in text and "Devi, Other" in text


# Parts and fields that this export does not know (S-7) ------------------------------------------------------------------


@pytest.mark.parametrize("language, kind, field, top", [
    ("en", "This export does not know this kind of part: “table”.", "does not know and does not print: rows.",
     "The record of this statement has fields that this export does not know and does not print: withdrawn_by_witness, "
     "signatures.withdrawn."),
    ("ms", "Eksport ini tidak mengenali jenis bahagian ini: “table”.", "tidak dicetak oleh eksport ini: rows.",
     "tidak dicetak oleh eksport ini: withdrawn_by_witness, signatures.withdrawn."),
])  # fmt: skip
def test_nothing_with_words_vanishes(api, run, show, language, kind, field, top):
    given = signed(True, False, True, language, withdrawn_by_witness={"at": "2026-12-23T00:00:00Z", "reason": "Saya tarik balik"})
    given["signatures"][0]["withdrawn"] = "oleh saksi"
    given["blocks"][0] = {"id": "b1", "type": "table", "rows": [["Tarikh", "Jumlah"], ["3 Mac", "RM 8,000"]], "text": "JADUAL",
                          "question": "Berapa?", "segment_ids": ["seg-0"], "origin": "human"}  # fmt: skip
    given["blocks"][1]["text"] = "Teks yang tidak dijangka"
    data = export(api, run, "statement_pdf", statement=given)
    picture_of(data, show / f"unknown-{language}.png")
    text = plain(" ".join(text_of(data).split()))
    assert kind in text and field in text and top in text and "Berapa? JADUAL" in text
    assert text.count({"en": "This part has fields", "ms": "Bahagian ini mempunyai medan"}[language]) == 2  # rows, and text


@pytest.mark.parametrize("place", [
    "signed_without_handover", "sent_back.signatures", "sent_back.readback", "sent_back.readback.corrections",
    "readback.corrections", "template.header_fields", "blocks.speaker_confirmed", "other_unlocked",
])  # fmt: skip
def test_a_field_deep_inside_is_named_too(api, run, place):
    given = signed(False, False, True, sent_back=[sent_back()], other_unlocked=[dict(OTHERS[0])])
    given["blocks"][0]["speaker_confirmed"] = {"at": "2026-12-22T05:00:00Z", "how": "confirmed"}
    given["sent_back"][0]["readback"]["corrections"] = [{"block_id": "b1", "before": "a", "after": "b"}]
    here = given
    for step in place.split("."):
        here = here[step][0] if isinstance(here[step], list) else here[step]
    here["note"] = "Saksi membantah"
    assert f"does not know and does not print: {place}.note." in printed(api, run, given)


def test_every_field_that_the_api_sends_is_known(api, run):
    """A guard: passed before. The fields are those of GET /statements/{id} (section 16)."""
    person = {"id": "p", "name": "Lim Wei"}
    given = signed(False, False, None, sent_back=[sent_back()], other_unlocked_at_lock=OTHERS, other_unlocked=OTHERS,
                   marks_removed=[removed()], item_title="Temu bual", classification="confidential", my_role="viewer",
                   gaps=[{"question": "Bila?", "why": "Tidak ditanya"}], drafting=None, returned_reason="Betulkan tarikh",
                   last_edited_by=person, worked_on_by_me=True, lockers=[person], lock_valid=True, sha256="ab" * 32,
                   model_calls=[{"id": "m", "model": "gemini", "provider": "google"}])  # fmt: skip
    given["blocks"][0]["speaker_confirmed"] = {"by": person, "at": "2026-12-22T05:00:00Z", "how": "confirmed"}
    given["blocks"][1]["revised_id"] = "0198f3a2-1111-7222-8333-444455556666"  # a new field without words asks nothing
    given["template"] |= {"id": "t", "built_in": True, "department_id": None}
    given["signatures"][0]["recorded_by"] = given["readback"]["by"] = person
    text = printed(api, run, given)
    assert "does not know" not in text and "not known to this export" not in text


# Reports of a device that do not add up (D-1 to D-4) --------------------------------------------------------------------

FORMS = ["txt", "pdf", "docx", "section90a_pdf"]


@pytest.mark.parametrize("form", FORMS)
def test_another_total_than_the_list_is_named(api, run, form):
    capture = {**report(gap(8000, 40_000)), "missing_ms": 400_000}
    said = "6 min 40 s. This does not agree with the list, which covers 40 s."
    text = plain(made(api, run, form, capture, warnings=warning(1, 400_000, False)))
    assert text.count(said) == 2 and "Total in the report" in text, "once in the warning, once in the report"
    assert "6 min 40 s. Ini tidak sepadan dengan senarai, yang meliputi 40 s." in plain(
        made(api, run, form, capture, locale="ms")
    )


def test_the_same_total_is_not_mentioned(api, run):
    """A guard: passed before."""
    capture = report(gap(8000, 40_000), gap(16_000, 5000, "microphone_muted", 40_000))
    assert "does not agree" not in made(api, run, "txt", capture, warnings=warning(2, 45_000, False))


def test_time_that_two_stretches_name_counts_once(api, run):
    both = report({"start_ms": 8000, "end_ms": 48_000, "at_ms": 8000, "reason": "crashed"},
                  {"start_ms": 20_000, "end_ms": 60_000, "at_ms": 8000, "reason": "crashed"},
                  {"start_ms": 25_000, "end_ms": 30_000, "at_ms": 8000, "reason": "crashed"})  # fmt: skip
    text = " ".join(made(api, run, "txt", both, warnings=warning(3, 85_000, False)).split())
    assert "Places where this was noticed: 3. Together: about 52 s." in text
    assert "(places where this was noticed: 3, together about 52 s)" in text
    assert "1 min 25 s. This does not agree with the list, which covers 52 s." in text


def test_a_moment_that_is_missing_and_muted_counts_once(api, run):
    both = [{"start_ms": 0, "end_ms": 5000, "at_ms": 0, "reason": r} for r in ("crashed", "microphone_muted")]
    of = lambda total: " ".join(made(api, run, "txt", {**report(*both), "missing_ms": total}).split())  # noqa: E731
    assert "does not agree" not in of(5000)
    assert "Total in the report: 10 s. This does not agree with the list, which covers 5 s." in of(10_000)


@pytest.mark.parametrize("listed, total, said", [
    (4_320_000, 4_340_000, "1 h 12 min 20 s. This does not agree with the list, which covers 1 h 12 min 00 s."),
    (2500, 1500, "1 s. This does not agree with the list, which covers 2 s."),
    (400, -5000, "-5 s. This does not agree with the list, which covers < 1 s."),
])  # fmt: skip
def test_two_lengths_that_differ_never_read_the_same(api, run, listed, total, said):
    assert said in " ".join(made(api, run, "txt", {**report(gap(8000, listed)), "missing_ms": total}).split())


def test_a_total_that_a_list_cannot_confirm(api, run):
    wrong = {"start_ms": 50_000, "end_ms": 10_000, "at_ms": 8000, "reason": "crashed"}
    text = " ".join(made(api, run, "txt", {**report(wrong, gap(16_000, 5000, "crashed")), "missing_ms": 45_000}).split())
    assert "45 s. The list cannot confirm this: the length of 1 is not known." in text and "does not agree" not in text


@pytest.mark.parametrize("form", ["txt", "pdf", "docx", "vtt"])
def test_an_end_before_the_start_has_no_length(api, run, form):
    wrong = {"start_ms": 50_000, "end_ms": 10_000, "at_ms": 8000, "reason": "crashed"}
    text = " ".join(made(api, run, form, {**report(wrong), "missing_ms": 0}).split())
    assert "Places where this was noticed: 1. Together: length not known." in text
    assert "An unknown length missing, noticed here: the app or the device crashed." in text
    if form != "vtt":
        assert "an unknown length of sound missing, noticed here" in text
    assert "< 1 s" not in text and "&lt; 1 s" not in text
    text = " ".join(made(api, run, form, {**report(wrong, gap(16_000, 5000, "crashed")), "missing_ms": 5000}).split())
    assert "Places where this was noticed: 2. Together: about 5 s, without 1 whose length is not known." in text


@pytest.mark.parametrize("form", ["txt", "pdf", "docx", "srt", "vtt"])
@pytest.mark.parametrize(
    "at, place", [(-5000, "5 s before the beginning of the file"), (4_330_000, "9 s after the end of the file")]
)
def test_a_place_outside_the_file_is_named(api, run, form, at, place):
    capture = report({"start_ms": 0, "end_ms": 3000, "at_ms": at, "reason": "crashed"})
    text = " ".join(made(api, run, form, capture).split())
    line = f"about 3 s of sound missing (the app or the device crashed); the place it gives is {place}"
    assert line in text
    if form != "srt":  # which has no place for the report
        assert (
            f"{place}: About 3 s missing: the app or the device crashed." in text
            or form in ("pdf", "docx")
            and text.count(place) == 2
        )
    assert "noticed here" not in text and "-1:59" not in text and "-0" not in text and "01:12:10" not in text


def test_places_in_the_file_are_as_before(api, run):
    """A guard: passed before."""
    text = made(api, run, "txt", report(gap(8000, 3000), gap(4_321_400, 3000, "device_asleep", 3000)))
    assert text.count("of sound missing, noticed here") == 2 and "after the end" not in text and "[01:12:01]" in text


def test_many_places_outside_are_counted(api, run):
    text = made(api, run, "txt", report(*(gap(5_000_000 + n, 2000, "crashed", 3000 * n) for n in range(20)), gap(8000, 1000)))
    assert (
        text.count("the place it gives is") == 5
        and "15 more places outside the file, missing or silent, together about 30 s" in text
    )
    assert text.count("of sound missing, noticed here") == 1 and told(api, None)["item"]["duration_ms"] == 4_321_000
