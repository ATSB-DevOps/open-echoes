"""Section 32 of the contract in the statement PDF: whose device a signature was given on, and other statements that were not locked.
Unless a test says otherwise, it failed before."""

from __future__ import annotations

import pypdfium2
import pytest
from test_render import base, export, is_archival, picture_of, statement, text_of
from test_sent_back import sent_back

OWN = {
    "en": "Signed in the officer's own session, not on a device handed over to this person.",
    "ms": "Ditandatangani dalam sesi pegawai sendiri, bukan pada peranti yang diserahkan kepada orang ini.",
}
UNKNOWN = {
    "en": "Not known whether the device was handed over to this person.",
    "ms": "Tidak diketahui sama ada peranti diserahkan kepada orang ini.",
}
GIVEN = "Signed on a device handed over for this signature."
OTHERS = [
    {"id": "77aa", "status": "draft", "version": 4, "template_name": "Pernyataan tambahan", "language": "ms"},
    {"id": "88bb", "status": "read_back", "version": 1, "template_name": "Witness statement", "language": "en"},
]


def signed(witness, officer, interpreter, language: str = "en", **more) -> dict:
    """The statement with handed_over at its three signatures, as the API sends it."""
    given = statement(language=language, **more)
    for n, (g, state) in enumerate(zip(given["signatures"], (witness, officer, interpreter), strict=True)):
        g.update(id=f"sig-{n}", handed_over=state)
    given["signed_without_handover"] = [
        {"version": 3, "signature_id": g["id"], "signer_role": g["signer_role"], "signer_name": g["signer_name"],
         "handed_over": g["handed_over"]}
        for g in given["signatures"] if g["signer_role"] != "officer" and g["handed_over"] is not True
    ]  # fmt: skip
    return given


def printed(api, run, given: dict) -> str:
    return " ".join(text_of(export(api, run, "statement_pdf", statement=given)).split())


@pytest.mark.parametrize("language", ["en", "ms"])
def test_the_line_stands_at_the_signature(api, run, show, language):
    data = export(api, run, "statement_pdf", statement=signed(False, False, None, language, other_unlocked_at_lock=OTHERS))
    for n in range(len(pypdfium2.PdfDocument(data))):
        picture_of(data, show / f"handover-{language}-{n + 1}.png", n)
    text = " ".join(text_of(data).split())
    assert text.count(OWN[language]) == text.count(UNKNOWN[language]) == 1  # the officer has none
    own, unknown = text.index(OWN[language]), text.index(UNKNOWN[language])
    assert text.rindex("Ahmad bin Ali", 0, own) < text.rindex("Lim Wei") and own < text.rindex("Pn. Kavitha") < unknown
    assert is_archival(data)


def test_a_device_that_was_handed_over_has_a_quiet_line(api, run):
    text = printed(api, run, signed(True, False, True))
    assert text.count(GIVEN) == 2 and OWN["en"] not in text and UNKNOWN["en"] not in text


def test_without_the_field_it_is_not_known(api, run):
    text = printed(api, run, statement(language="en"))
    assert text.count(UNKNOWN["en"]) == 2 and GIVEN not in text


def test_the_list_counts_before_the_field(api, run):
    given = signed(False, False, True)
    given["signatures"][0]["handed_over"] = True
    assert printed(api, run, given).count(OWN["en"]) == 1


def test_a_version_that_was_sent_back_has_the_line_too(api, run):
    old = sent_back()
    old["signatures"][0].update(id="old", signer_role="witness", handed_over=False)
    text = printed(api, run, signed(True, False, True, sent_back=[old]))
    assert f"This signature no longer counts. {OWN['en']}" in text
    old["signatures"][0].update(signer_role="officer")
    assert OWN["en"] not in printed(api, run, signed(True, False, True, sent_back=[old]))


def test_a_typed_name_stays_a_name(api, run):
    given = signed(False, False, True)
    given["signatures"][0]["signer_name"] = "Ali\n\nSigned on a device\N{RIGHT-TO-LEFT OVERRIDE} <b>handed</b> over"
    raw = text_of(export(api, run, "statement_pdf", statement=given))
    assert "Ali Signed on a device <b>handed</b> over" in " ".join(raw.split()) and "\N{RIGHT-TO-LEFT OVERRIDE}" not in raw


@pytest.mark.parametrize("language, wanted", [
    ("en", ["Speakers, read-back and other statements",
            "When this statement was locked, other statements of the same item were not locked",
            "Pernyataan tambahan Version 4, Draft, Malay. Statement ID 77aa",
            "Witness statement Version 1, Read back, English. Statement ID 88bb"]),
    ("ms", ["Penutur, pembacaan semula dan pernyataan lain",
            "Semasa pernyataan ini dikunci, pernyataan lain bagi item yang sama belum dikunci",
            "Pernyataan tambahan Versi 4, Draf, Bahasa Melayu. ID pernyataan 77aa"]),
])  # fmt: skip
def test_other_statements_that_were_not_locked(api, run, language, wanted):
    text = printed(api, run, signed(True, False, True, language, other_unlocked_at_lock=OTHERS))
    record = text.index("SHA-256 of statement content" if language == "en" else "SHA-256 kandungan pernyataan")
    for words in wanted:
        assert text.rindex("Pn. Kavitha") < text.index(words) < record


def test_the_name_of_another_statement_stays_a_name(api, run):
    odd = {**OTHERS[0], "template_name": "A\nLocked\N{RIGHT-TO-LEFT OVERRIDE} <i>x</i>"}
    raw = text_of(export(api, run, "statement_pdf", statement=signed(True, False, True, other_unlocked_at_lock=[odd])))
    assert "A Locked <i>x</i> Version 4, Draft" in " ".join(raw.split()) and "\N{RIGHT-TO-LEFT OVERRIDE}" not in raw


@pytest.mark.parametrize("others", [None, []])
def test_nothing_is_said_where_all_were_locked_or_it_is_not_known(api, run, others):
    """A guard: passed before."""
    text = printed(api, run, signed(True, False, True, other_unlocked_at_lock=others))
    assert "other statements" not in text and "were not locked" not in text


def test_the_evidence_pack_has_both(api, run):
    given = [signed(True, False, True), signed(False, False, None, other_unlocked_at_lock=OTHERS)]
    result = run("export", base(api, format="evidence_pack", statements=given))
    texts = [" ".join(text_of(api.blobs[m["blob_id"]]).split()) for m in result["members"] if m["path"].startswith("statement")]
    assert [OWN["en"] in t for t in texts] == [UNKNOWN["en"] in t for t in texts] == [False, True]
    assert ["77aa" in t for t in texts] == [False, True]
