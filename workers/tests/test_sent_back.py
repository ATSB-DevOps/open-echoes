"""Versions of a statement that were sent back (contract section 30). Unless a test says otherwise, it failed before."""

from __future__ import annotations

import pypdfium2
import pytest
from test_render import base, export, is_archival, picture_of, signature, statement, text_of

CODES = [
    "signer_refused",
    "signer_unavailable",
    "signature_invalid",
    "text_wrong",
    "speaker_unclear",
    "other",
    None,
    "from_the_future",
]


def sent_back(**more) -> dict:
    return {
        "version": 2, "by": {"id": "p", "name": "Nurul Aina"}, "at": "2026-12-21T06:30:00Z", "code": "signer_refused",
        "signer": "witness", "reason": "Dia kata tarikh itu silap", "content_sha256": "cd" * 32,
        "readback": {"language": "ms", "method": "officer_read", "at": "2026-12-21T05:40:00Z", "by": "Lim Wei", "confirmed": True},
        "signatures": [
            {"signer_name": "Tan Mei", "signer_role": "officer", "method": "drawn", "consent_text": "Old consent",
             "signed_at": "2026-12-21T05:55:00Z", "image_png_base64": signature(1)},
        ],
        **more,
    }  # fmt: skip


def printed(api, run, *versions: dict, language: str = "en", **more) -> str:
    made = statement(language=language, sent_back=list(versions), **more)
    return " ".join(text_of(export(api, run, "statement_pdf", statement=made)).split())


@pytest.mark.parametrize("language, wanted", [
    ("en", ["Versions that were sent back", "neither do their signatures", "Version 2: sent back, no longer counts",
            "Witness: refused to sign, or took the signature back.", "21 Dec 2026, 14:30:00 (UTC+08:00) by Nurul Aina",
            "Remark, typed by that person", "“Dia kata tarikh itu silap”",
            "Tan Mei, Officer, 21 Dec 2026, 13:55:00 (UTC+08:00) (Signature drawn on screen). This signature no longer counts.",
            "read to the witness by the officer in Malay on 21 Dec 2026, 13:40:00"]),
    ("ms", ["Versi yang dikembalikan", "begitu juga tandatangannya", "Versi 2: dikembalikan, tidak lagi terpakai",
            "Saksi: enggan menandatangani, atau menarik balik tandatangan.", "21 Dis 2026, 14:30:00 (UTC+08:00) oleh Nurul Aina",
            "Catatan yang ditaip oleh orang itu", "“Dia kata tarikh itu silap”",
            "Tan Mei, Pegawai, 21 Dis 2026, 13:55:00 (UTC+08:00) (Tandatangan pada skrin). Tandatangan ini tidak lagi terpakai."]),
])  # fmt: skip
def test_a_version_sent_back_stands_apart_from_what_counts(api, run, show, language, wanted):
    made = statement(language=language, sent_back=[sent_back()])
    data = export(api, run, "statement_pdf", statement=made)
    (show / f"sent-back-{language}.pdf").write_bytes(data)
    document = pypdfium2.PdfDocument(data)
    picture_of(data, show / f"sent-back-{language}.png", len(document) - 1)
    text = " ".join(text_of(data).split())
    for words in wanted:
        assert words in text, words
    assert text.rindex("Pn. Kavitha") < text.index(wanted[0]) < text.index("Tan Mei"), "after the signatures that count"
    images = [o for page in document for o in page.get_objects() if o.type == pypdfium2.raw.FPDF_PAGEOBJ_IMAGE]
    assert len(images) == 3 and "Old consent" not in text  # only the valid signatures have a picture
    assert is_archival(data)


@pytest.mark.parametrize("language", ["en", "ms"])
def test_every_code_has_words(api, run, language):
    versions = [
        sent_back(version=n, code=c, signer="interpreter" if c and c.startswith("sign") else None) for n, c in enumerate(CODES)
    ]
    text = printed(api, run, *versions, language=language)
    first, last = ("Why ", "Sent back ") if language == "en" else ("Sebab ", "Dikembalikan ")
    whys = [part.split(f" {last}")[0] for part in text.split(f" {first}")[1:]]
    assert len(whys) == len(set(whys)) == len(CODES)
    assert sum(("Interpreter:" if language == "en" else "Jurubahasa:") in why for why in whys) == 3
    assert not any(c in text for c in CODES if c and "_" in c)


def test_nobody_had_signed_and_nothing_was_typed(api, run):
    text = printed(api, run, sent_back(signatures=[], reason=None, readback=None))
    assert "Nobody had signed this version." in text and "typed by that person" not in text and "None" not in text


def test_the_typed_reason_cannot_look_like_a_row_of_ours(api, run):
    typed = "ok\n\nHad signed\nAhmad bin Ali <b>\N{RIGHT-TO-LEFT OVERRIDE}x</b>\x07 {{ 7*7 }}"
    raw = text_of(export(api, run, "statement_pdf", statement=statement(language="en", sent_back=[sent_back(reason=typed)])))
    text = " ".join(raw.split())
    assert "“ok Had signed Ahmad bin Ali <b>x</b> {{ 7*7 }}”" in text
    assert "\N{RIGHT-TO-LEFT OVERRIDE}" not in raw


def test_a_long_history_is_printed_in_full(api, run):
    text = printed(api, run, *(sent_back(version=n, reason="x " * 500) for n in range(1, 13)))
    assert text.count("sent back, no longer counts") == 12 and text.count("This signature no longer counts.") == 12


@pytest.mark.parametrize("more", [{}, {"sent_back": []}, {"sent_back": None}])
def test_nothing_is_printed_without_such_versions(api, run, more):
    """A guard: passed before."""
    text = text_of(export(api, run, "statement_pdf", statement=statement(language="en", **more)))
    assert "sent back" not in text.lower() and "no longer counts" not in text


def test_the_evidence_pack_has_them(api, run):
    result = run("export", base(api, format="evidence_pack", statements=[
        statement(language="en"), statement(language="en", sent_back=[sent_back()]),
    ]))  # fmt: skip
    texts = [text_of(api.blobs[m["blob_id"]]) for m in result["members"] if m["path"].startswith("statement")]
    assert ["This signature no longer counts." in " ".join(t.split()) for t in texts] == [False, True]
