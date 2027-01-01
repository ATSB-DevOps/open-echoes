"""Faults found by the fourth independent audit, and the rules of contract section 25. Each test failed before its fix."""

from __future__ import annotations

import io
import json
import random
import re
import subprocess

import files
import numpy as np
import pypdfium2
import pytest
from conftest import Voice, wav
from docx import Document
from fake_api import unreadable
from openpyxl import Workbook, load_workbook
from openpyxl.comments import Comment
from pptx import Presentation
from pptx.util import Inches
from test_audit import read, serious, texts, warned
from test_audit2 import blocks, say, translated
from test_audit3 import copied, shown
from test_media_jobs import context
from test_render import base, export, statement, text_of, translation, usage_report
from test_unread import raw_pdf, widget

from echoes_worker.documents import ops as documents
from echoes_worker.documents.layer import compare as compare_layer
from echoes_worker.documents.pipeline import _told
from echoes_worker.documents.xlsx import _shown
from echoes_worker.speech import compare, segments
from echoes_worker.speech.words import normal


def other_version(segments: list[dict]) -> str:
    """The text somebody gets who takes the other reading everywhere."""
    out = []
    for segment in segments:
        for word in segment.get("words") or [{"t": segment["text"]}]:
            if word.get("alt") is not None:
                out.append(word["alt"])
            elif not word.get("alt_span"):
                out.append(word["t"])
    return " ".join(" ".join(out).split())


def edits(source: random.Random, words: list[str]) -> list[str]:
    """A version of a text with words taken out, put in and replaced."""
    out: list[str] = []
    for word in words:
        chance = source.random()
        if chance < 0.08:
            continue
        if chance < 0.16:
            out.append(f"tambah{source.randrange(1000)}")
        out.append(f"ganti{source.randrange(1000)}" if chance > 0.92 else word)
    return out


def some_words(source: random.Random, count: int) -> list[str]:
    return [
        source.choice(["wang", "tunai", "RM8,000", "saya", "tidak", "pernah", "bayar", "encik", "Lim", "pada", "12"])
        for _ in range(count)
    ]


# N1, N5, N6: a second request ---------------------------------------------------------------------------------------


def two_people(seconds: float) -> Voice:
    voice = Voice(1, glide=True).pause(0.5)
    who = 0
    while voice.seconds < seconds:
        voice.sentence(who).pause(0.6)
        who = 1 - who
    return voice


class Model:
    """Knows every word that was said, w0, w1, w2.., and gives those of the part it is sent, as `change` tells it to."""

    def __init__(self, api, voice: Voice, change=None):
        self.said = [(f"w{n}", round(start * 1000), who) for n, (_, start, who) in enumerate(voice.words)]
        self.asked: list[tuple[int, int]] = []
        self.change = change
        api.on_transcribe = self.answer

    def answer(self, meta: dict, _words: list, count: int) -> dict:
        low, high = meta["start_ms"], meta["start_ms"] + meta["duration_ms"]
        self.asked.append((low, high))
        words = [[text, start - low, f"spk:{who}"] for text, start, who in self.said if low <= start and start + 300 <= high]
        if self.change:
            words = self.change(words, len(self.asked))
        return {
            "model_call_id": f"call-{len(self.asked)}",
            "timing": "word",
            "words": [{"text": t, "start_ms": s, "end_ms": s + 300, "speaker": who, "language": "ms"} for t, s, who in words],
        }


def spoken(result: dict) -> list[dict]:
    return [w for s in result["segments"] for w in s["words"]]


def once_each(result: dict, model: Model) -> bool:
    return [w["t"] for w in spoken(result)] == [text for text, _, _ in model.said]


def test_n1_a_clock_that_stands_still_repeats_nothing(api, run):
    voice = two_people(150)
    still = lambda words, turn: [[t, 50_000 if turn == 1 and 50_000 < s < 90_000 else s, who] for t, s, who in words]  # noqa: E731
    model = Model(api, voice, still)
    result = run("ingest_media", context(api, voice.wav()))
    assert once_each(result, model) and len(model.asked) == 2
    times = {text: start for text, start, _ in model.said}
    assert all(abs(w["s"] - times[w["t"]]) < 700 for w in spoken(result))  # each word moved to where it was said
    assert {s["speaker"] for s in result["segments"]} == {"Speaker 1", "Speaker 2"} and warned(result) == {}
    assert not any("second_request" in s["flags"] for s in result["segments"])


def test_n1_a_clock_that_jumps_repeats_nothing(api, run):
    voice = two_people(200)
    late = lambda words, turn: [[t, s + 30_000 if turn == 1 and s > 80_000 else s, who] for t, s, who in words]  # noqa: E731
    model = Model(api, voice, late)
    result = run("ingest_media", context(api, voice.wav()))
    assert once_each(result, model)
    times = {text: start for text, start, _ in model.said}
    for segment in result["segments"]:
        for word in segment["words"]:
            assert abs(word["s"] - times[word["t"]]) < 700 or "no_timing" in segment["flags"]
    assert {s["speaker"] for s in result["segments"]} == {"Speaker 1", "Speaker 2"}


def test_n1_n5_n6_words_of_a_second_request_are_marked_and_keep_their_speakers(api, run):
    voice = two_people(150)
    model = Model(api, voice, lambda words, turn: [w for w in words if turn > 1 or w[1] < 60_000])  # an answer that was cut short
    result = run("ingest_media", context(api, voice.wav()))
    assert once_each(result, model)
    assert {s["speaker"] for s in result["segments"]} == {"Speaker 1", "Speaker 2"} and warned(result) == {}
    for segment in result["segments"]:
        assert ("second_request" in segment["flags"]) == (segment["start_ms"] >= 60_000)
    (_, _), (start, end) = model.asked
    assert 40_000 <= start <= 45_500 and end >= 149_000  # 15 seconds of what is known before the hole


def test_n1_the_stretch_is_sent_with_context_on_both_sides(api, run):
    voice = two_people(150)
    model = Model(api, voice, lambda words, turn: [w for w in words if turn > 1 or not 60_000 < w[1] < 90_000])
    result = run("ingest_media", context(api, voice.wav()))
    assert once_each(result, model)
    assert model.asked[1][0] <= 45_500 and model.asked[1][1] >= 104_500


def test_n1_a_sentence_said_twice_stays_twice(api, run):
    voice = two_people(150)
    same = {text: f"w{n % 40}" for n, (text, _, _) in enumerate(Model(api, voice).said)}  # the same forty words over and over
    model = Model(api, voice, lambda words, turn: [
        [same[t], s, who] for t, s, who in words if turn > 1 or not 60_000 < s < 90_000])  # fmt: skip
    result = run("ingest_media", context(api, voice.wav()))
    assert [w["t"] for w in spoken(result)] == [same[text] for text, _, _ in model.said]


def test_n1_what_cannot_be_placed_raises_a_doubt(api, run):
    voice = two_people(150)
    strange = lambda words, turn: [  # noqa: E731
        [t if turn == 1 else f"lain{t}", s, who] for t, s, who in words if turn > 1 or not 60_000 < s < 90_000]  # fmt: skip
    model = Model(api, voice, strange)
    result = run("ingest_media", context(api, voice.wav()))
    assert "join_uncertain" in serious(result)
    assert {text for text, start, _ in model.said if not 60_000 < start < 90_000} <= {w["t"] for w in spoken(result)}


def test_low_words_with_one_time_say_so(api, run):
    voice = two_people(40)
    model = Model(api, voice, lambda words, _: [[t, 20_000 if 20_000 < s < 24_000 else s, who] for t, s, who in words])
    result = run("ingest_media", context(api, voice.wav()))
    assert once_each(result, model)
    assert any("no_timing" in s["flags"] for s in result["segments"] if s["start_ms"] <= 20_000 <= s["end_ms"])


# The step back that the fourth round had made: a faint voice between loud ones ---------------------------------------


def test_a_faint_voice_in_a_phone_call_is_heard_alone(api, run, tmp_path):
    """The audit's call: 30 seconds of a voice 22 dB below the rest. A model that has the loud context as well misses it."""
    voice = Voice(4, glide=True).pause(0.5)
    while voice.seconds < 50:
        voice.sentence(0).pause(0.6)
    start = voice.seconds
    while voice.seconds < start + 30:
        voice.sentence(1, gain=0.3 * 0.08).pause(0.6)
    end = voice.seconds
    while voice.seconds < end + 60:
        voice.sentence(0).pause(0.6)
    (tmp_path / "call.wav").write_bytes(voice.wav())
    subprocess.run(
        ["ffmpeg", "-v", "error", "-y", "-i", tmp_path / "call.wav", "-ar", "8000", "-ac", "1", "-c:a", "aac", "-b:a", "24k",
         "-f", "3gp", tmp_path / "call.3gp"], check=True)  # fmt: skip
    result = run("ingest_media", context(api, (tmp_path / "call.3gp").read_bytes(), "call.3gp"))
    faint = [s for s in result["segments"] if start * 1000 - 300 < s["start_ms"] < end * 1000]
    true = [word for word, at, _ in voice.words if start <= at < end]
    assert sum(len(s["words"]) for s in faint) >= 0.8 * len(true)
    assert all("second_request" in s["flags"] and "new_speaker_label" in s["flags"] for s in faint)
    assert (
        serious(result) == {"faint_words_unsure"} and len(api.heard) == 3
    )  # the whole call, the stretch with context, the stretch alone
    alone = api.heard[2]
    assert alone["start_ms"] >= start * 1000 - 1500 and alone["start_ms"] + alone["duration_ms"] <= end * 1000 + 1500


@pytest.mark.parametrize("second", [False, True])
def test_a_stretch_is_sent_alone_once_and_only_when_nothing_came_before(api, run, second):
    voice = two_people(150)
    whole = Model(api, voice)
    first = whole.answer
    for limit, calls in ((90_000, 2), (60_000, 3), (0, 3)):  # the longest request that still finds the words
        whole.asked.clear()

        def answer(meta, words, count, limit=limit):
            out = first(meta, words, count)
            low = meta["start_ms"]
            if meta["duration_ms"] > limit:
                out["words"] = [w for w in out["words"] if not 60_000 < low + w["start_ms"] < 90_000]
            return out

        api.on_transcribe = answer
        result = run("ingest_media", context(api, voice.wav(), second_opinion=second))
        assert len(whole.asked) == calls * (2 if second else 1)
        if limit:
            assert once_each(result, whole) and set(warned(result)) == ({"faint_words_unsure"} if calls == 3 else set())
        else:
            assert serious(result) == {"speech_without_words"}


def test_music_is_not_sent_alone(api, run):
    voice = Voice(1).pause(0.5)
    while voice.seconds < 150:
        voice.sentence(0).pause(0.4)
    model = Model(api, voice, lambda words, turn: [w for w in words if turn == 1 and not 60_000 < w[1] < 90_000])
    result = run("ingest_media", context(api, voice.wav()))
    assert len(model.asked) == 2 and serious(result) == set() and "sound_without_words" in warned(result)


# N2: two microphones ------------------------------------------------------------------------------------------------


def test_n2_the_other_voice_in_a_channel_is_not_sent_again(api, run):
    near = [Voice(1, glide=True), Voice(2, glide=True)]
    for turn in range(6):
        for n, voice in enumerate(near):
            until = 30 * (turn + 1)
            while voice.seconds < until - 1.5 and turn % 2 == n:
                voice.sentence(n, words=4)
            voice.pause(max(0.0, until - voice.seconds))
    length = min(len(v.samples()) for v in near)
    a, b = (v.samples()[:length].astype(np.float32) for v in near)
    noise = np.random.default_rng(3).standard_normal((length, 2)) * 20
    leak = 10 ** (-25 / 20)
    both = np.stack([a + leak * b, b + leak * a], axis=1) + noise
    asked = []
    api.on_transcribe = lambda meta, words, count: asked.append(meta["duration_ms"])
    result = run("ingest_media", context(api, wav(both.astype(np.int16))))
    assert {s["speaker"] for s in result["segments"]} == {"Channel 1", "Channel 2"}
    assert len(asked) == 2 and warned(result) == {}


# N4: music ----------------------------------------------------------------------------------------------------------


def test_n4_music_is_mentioned_and_speech_is_serious(api, run):
    for glide, code in ((False, "sound_without_words"), (True, "speech_without_words")):
        voice = Voice(1, glide).pause(0.5)
        while voice.seconds < 120:
            voice.sentence(0).pause(0.4)
        api.on_transcribe = lambda meta, words, count: {
            "model_call_id": "c", "timing": "word", "words": [
                {"text": f"w{n}", "start_ms": n * 400, "end_ms": n * 400 + 300, "speaker": "s", "language": "ms"}
                for n in range(100) if meta["start_ms"] == 0 and meta["duration_ms"] > 100_000]}  # fmt: skip
        result = run("ingest_media", context(api, voice.wav()))
        ((start, end),) = warned(result)[code]["ranges"]
        assert 38_000 < start < 43_000 and end > 115_000
        assert serious(result) == ({code} if glide else set())


# Second model -------------------------------------------------------------------------------------------------------


def test_the_second_model_keeps_its_words(api, run):
    voice = two_people(12)
    model = Model(api, voice)
    first = model.answer

    def answer(meta, words, count):
        out = first(meta, words, count)
        if meta["pass"] == "second":
            out["words"][4]["text"] = "lain"
            del out["words"][8]
        return out

    api.on_transcribe = answer
    result = run("ingest_media", context(api, voice.wav(), second_opinion=True))
    marked = {w["t"]: (w.get("alt"), w.get("alt_from")) for w in spoken(result) if w.get("d")}
    assert marked == {"w4": ("lain", "second_model"), "w8": ("", "second_model")}


def compared(first: list[str], second: list[str], turn: int = 1000) -> list[dict]:
    """The segments made of what two models heard. The speaker changes after so many words."""
    words = say(" ".join(first), 0)
    for at, word in enumerate(words):
        word.speaker = f"Speaker {at // turn % 2 + 1}"
    compare.mark(words, say(" ".join(second), 0))
    return sorted(segments.build(words, np.zeros(10)), key=lambda s: (s["start_ms"], s["end_ms"]))


@pytest.mark.parametrize("turn", [1000, 7])
def test_taking_the_second_model_everywhere_gives_its_text(turn):
    for seed in range(300):
        source = random.Random(seed)
        first = some_words(source, 60)
        second = edits(source, first)
        out = compared(first, second, turn)
        assert not any(unreadable(s["words"]) for s in out)
        assert other_version(out) == " ".join(second), seed


def test_extra_words_stand_with_the_next_word():
    (segment,) = compared(["dibayar", "segera"], ["dibayar", "RM3,000", "segera"])
    assert [(w["t"], w.get("alt")) for w in segment["words"]] == [("dibayar", None), ("segera", "RM3,000 segera")]


def test_extra_words_behind_the_last_word_can_be_another_persons():
    whole = compared(["dibayar", "segera"], ["dibayar", "segera", "tunai"])
    assert [(s["text"], s["speaker"] is None, "second_model_only" in s["flags"]) for s in whole][1] == ("tunai", True, True)
    assert not any(w.get("d") for w in whole[0]["words"])


def test_a_point_in_a_number_counts():
    assert normal("RM8,000") == normal("rm8000") == normal("RM8,000,") and normal("RM80.00") != normal("RM8,000")
    (segment,) = compared(["bayar", "RM80.00", "sahaja"], ["bayar", "RM8,000", "sahaja"])
    assert segment["words"][1]["alt"] == "RM8,000"


@pytest.mark.parametrize("known", [True, False])
def test_what_the_second_model_heard_in_a_hole_does_not_come_twice(api, run, known):
    """The first model stops early. The second one heard those words, so they stood in its reading until the first one had them."""
    voice = two_people(150)
    whole = Model(api, voice)
    first = whole.answer
    said = [text for text, _, _ in whole.said]

    def answer(meta, words, count):
        out = first(meta, words, count)
        if meta["pass"] == "second":
            out["words"] = [{**w, "text": "lain" if w["text"] == said[20] else w["text"]} for w in out["words"]]
            if not known and meta["duration_ms"] < 140_000:
                out["words"] = []
        elif meta["duration_ms"] >= 140_000:
            out["words"] = [w for w in out["words"] if not 60_000 < w["start_ms"] < 90_000]
        return out

    api.on_transcribe = answer
    result = run("ingest_media", context(api, voice.wav(), second_opinion=True))
    assert once_each(result, whole)
    if known:
        assert {w["t"]: w["alt"] for w in spoken(result) if "alt" in w} == {said[20]: "lain"}
        assert other_version(result["segments"]) == " ".join(["lain" if t == said[20] else t for t in said])
    assert not any("second_model_only" in s["flags"] for s in result["segments"])
    assert "second_model_heard_more" not in warned(result)


def test_a_long_other_reading_is_shortened_and_kept_in_full(api, run):
    voice = two_people(12)
    model = Model(api, voice)
    first = model.answer
    long = [f"perkataan{n}" for n in range(40)]

    def answer(meta, words, count):
        out = first(meta, words, count)
        if meta["pass"] == "second":
            out["words"][6:6] = [{**out["words"][6], "text": t} for t in long]
        return out

    api.on_transcribe = answer
    result = run("ingest_media", context(api, voice.wav(), second_opinion=True))
    (word,) = [w for w in spoken(result) if w.get("alt") is not None]
    assert word["t"] == "w6" and len(word["alt"]) <= 200 and "…" in word["alt"] and word["d"]
    (apart,) = [s for s in result["segments"] if "second_model_only" in s["flags"]]
    assert apart["text"] == " ".join(long) and all(w["d"] for w in apart["words"])


# N3: searchable scans -----------------------------------------------------------------------------------------------

LAYER = ["Saya menerima RM 3,000.00 daripada Encik Lim", "pada hari Isnin 12 Mac 2025 di pejabat."]


def test_n3_one_line_for_each_disagreement(api, run):
    api.on["ocr"] = blocks("Saya menerima RM 8,000.00 daripada Encik Lim", "pada hari Isnin 12 Mac 2025 di pejabat.", "LULUS")
    result = read(api, run, copied(LAYER), "a.pdf", "application/pdf")
    first, second, stamp = result["segments"]
    assert first["text"] == "Saya menerima RM 8,000.00 daripada Encik Lim" and not second.get("words")
    (word,) = [w for w in first["words"] if w.get("d")]
    assert (word["t"], word["alt"], word["alt_from"]) == ("8,000.00", "3,000.00", "text_layer")
    assert stamp["words"][0]["alt"] == "" and stamp["words"][0]["d"]


def test_n3_what_the_copier_alone_has_says_so(api, run):
    api.on["ocr"] = blocks("Saya menerima RM 3,000.00 daripada Encik Lim")  # an answer that was cut short
    result = read(api, run, copied(LAYER), "a.pdf", "application/pdf")
    whole, rest = result["segments"]
    assert "text_layer_only" not in whole["flags"] and "text_layer_only" in rest["flags"]
    assert "Isnin" in rest["text"] and all(w["d"] for w in rest["words"])


def test_taking_the_copier_everywhere_gives_its_text():
    lines = lambda texts: [{"text": t, "locator": f"page1/p{n}", "flags": []} for n, t in enumerate(texts, 1)]  # noqa: E731
    for seed in range(300):
        source = random.Random(seed)
        model = [some_words(source, 12) + [f"baris{n}"] for n in range(6)]
        copier = [[f"mula{n}", *edits(source, line), f"akhir{n}"] for n, line in enumerate(model)]
        model = [[f"mula{n}", *line, f"akhir{n}"] for n, line in enumerate(model)]
        out = compare_layer(lines([" ".join(x) for x in model]), lines([" ".join(x) for x in copier]), _told)
        assert [s["text"] for s in out if "text_layer_only" not in s["flags"]] == [" ".join(x) for x in model]
        assert other_version(out) == " ".join(" ".join(x) for x in copier), seed


# N7: tracked changes ------------------------------------------------------------------------------------------------


def changed_docx(*paragraphs: list[tuple[str, str]]) -> bytes:
    """Each paragraph is a list of (what, text) with what: "", "ins", "del", "moveFrom" or "moveTo"."""
    body = ""
    for number, parts in enumerate(paragraphs):
        body += "<w:p>"
        for at, (what, text) in enumerate(parts):
            tag = "delText" if what == "del" else "t"
            run = f'<w:r><w:{tag} xml:space="preserve">{text}</w:{tag}></w:r>'
            body += f'<w:{what} w:id="{number * 100 + at}" w:author="A">{run}</w:{what}>' if what else run
        body += "</w:p>"
    document = Document()
    out = io.BytesIO()
    document.save(out)
    whole = f'<?xml version="1.0"?><w:document xmlns:w="{files.W}"><w:body>{body}</w:body></w:document>'
    return files.replace(out.getvalue(), {"word/document.xml": whole.encode()})


def test_n7_tracked_changes_keep_what_stood_there_before(api, run):
    data = changed_docx(
        [("", "Saya "), ("del", "tidak "), ("", "menerima "), ("del", "RM3,000"), ("ins", "RM8,000"), ("", " daripada Lim.")],
        [("", "dibayar segera")],
        [("del", "Perenggan ini dibuang.")],
    )
    result = read(api, run, data, "a.docx")
    first, second, gone = result["segments"]
    assert first["text"] == "Saya menerima RM8,000 daripada Lim." and "disagreement" in first["flags"] and not second.get("words")
    assert {w["t"]: w["alt"] for w in first["words"] if "alt" in w} == {"menerima": "tidak menerima", "RM8,000": "RM3,000"}
    assert all(w["alt_from"] == "tracked_change" for w in first["words"] if "alt" in w)
    assert gone["words"][0]["alt"] == "Perenggan ini dibuang." and "dibuang" not in gone["text"]
    assert warned(result)["tracked_changes"] == {"count": 4} and "tracked_changes" in serious(result)


def test_taking_the_text_before_the_changes_everywhere_gives_the_earlier_version(tmp_path):
    source = random.Random(5)
    paragraphs, before, now = [], [], []
    for number in range(60):
        parts = []
        for word in some_words(source, 12):
            kind = source.choice(["", "", "", "ins", "del", "moveFrom", "moveTo"])
            parts.append((kind, f"{word}, " if source.random() < 0.2 else f"{word} "))
        paragraphs.append([("", f"nombor{number} "), *parts])
        before.append(" ".join(t.strip() for k, t in paragraphs[-1] if k in ("", "del", "moveFrom")))
        now.append(" ".join(t.strip() for k, t in paragraphs[-1] if k in ("", "ins", "moveTo")))
    path = tmp_path / "a.docx"
    path.write_bytes(changed_docx(*paragraphs))
    found = documents.extract(str(path), "a.docx", "", str(tmp_path))["segments"]
    assert [" ".join(s["text"].split()) for s in found] == now
    assert [other_version([s]) for s in found] == before


def test_a_long_deletion_is_kept_in_full(api, run):
    long = " ".join(f"perkataan{n}" for n in range(60))
    result = read(api, run, changed_docx([("", "Awal "), ("del", long + " "), ("", "akhir.")]), "a.docx")
    place, apart = result["segments"]
    (word,) = [w for w in place["words"] if "alt" in w]
    assert word["t"] == "akhir." and len(word["alt"]) <= 200 and "…" in word["alt"]
    assert " ".join(w["alt"] for w in apart["words"]) == long and all(len(w["alt"]) <= 200 for w in apart["words"])


def test_control_signs_never_reach_the_other_reading(api, run):
    data = changed_docx([("", "Awal "), ("del", "satu</w:delText><w:tab/><w:br/><w:delText>dua "), ("", "akhir.")])
    result = read(api, run, data, "a.docx")
    assert [w["alt"] for w in result["segments"][0]["words"] if "alt" in w] == ["satu dua akhir."]


# Excel and PowerPoint -----------------------------------------------------------------------------------------------


@pytest.mark.parametrize("value,form,said,full", [
    (20.994, '_("RM"* #,##0.00_);_("RM"* \\(#,##0.00\\);_("RM"* "-"??_);_(@_)', "RM 20.99", "RM 20.994"),
    (2.675, "0.00", "2.68", "2.675"), (8000, "#,##0.00", "8,000.00", None), (0.0625, "0%", "6%", "6.25%"),
    (1234567, "#,##0,", "1,235", "1234567"), (12.5, "0000", "0013", "12.5"), (1, '"Ya";;"Tidak"', "Ya", "1"),
    (12345.6, "0.00E+00", "1.23E+04", "12345.6"), (5, ";;;", "5", None), (5, "@", "5", None), (0.1 + 0.2, "0.00", "0.30", None),
    (850101145555, "000000-00-0000", "850101-14-5555", None),
])  # fmt: skip
def test_numbers_read_as_excel_shows_them(value, form, said, full):
    assert _shown(value, form) == (said, full)


def workbook() -> bytes:
    book = Workbook()
    sheet = book.active
    sheet.title = "Bayaran"
    for row in range(1, 10):
        sheet.append([f"Penerima {row}", row * 1.111, f"nota {row}"])
        sheet.cell(row, 2).number_format = "0.00"
    sheet["B2"].comment = Comment("Angka ini dipersoalkan", "Farid")
    sheet["H40"].comment = Comment("Di sel kosong", "Farid")
    for row in (4, 5, 6):
        sheet.row_dimensions[row].hidden = True
    sheet.column_dimensions["C"].hidden = True
    book.create_sheet("Kosong").sheet_state = "hidden"
    secret = book.create_sheet("Nota dalaman")
    secret["A1"], secret.sheet_state = "Jangan dedahkan", "veryHidden"
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


def test_hidden_parts_and_comments_of_a_workbook_are_read_and_named(api, run):
    result = read(api, run, workbook(), "a.xlsx")
    places = [s["locator"] for s in result["segments"]]
    at = places.index("Bayaran!B2")
    assert places[at + 1] == "Bayaran!B2/comment1" and result["segments"][at + 1]["text"] == "Angka ini dipersoalkan"
    assert "Bayaran!H40/comment1" in places and "Jangan dedahkan" in texts(result) and "Penerima 5" in texts(result)
    assert warned(result)["hidden_content"] == {"places": ["sheet1/rows4-6", "sheet1/columns3", "sheet3"]}
    assert "hidden_content" in serious(result) and "comments_skipped" not in warned(result)
    (word,) = result["segments"][at]["words"]
    assert (word["t"], word["alt"], word["alt_from"]) == ("2.22", "2.222", "stored_value") and "d" not in word


def test_a_translated_workbook_says_what_it_hides(api, run):
    data, result = translated(api, run, workbook(), "a.xlsx")
    assert "hidden_content" in serious(result) and load_workbook(io.BytesIO(data))["Nota dalaman"].sheet_state == "veryHidden"


def test_hidden_slides_are_named(api, run):
    deck = Presentation()
    for number in range(3):
        slide = deck.slides.add_slide(deck.slide_layouts[6])
        slide.shapes.add_textbox(Inches(1), Inches(1), Inches(4), Inches(1)).text_frame.text = f"Slaid {number + 1}"
    deck.slides[1]._element.set("show", "0")
    out = io.BytesIO()
    deck.save(out)
    result = read(api, run, out.getvalue(), "a.pptx")
    assert warned(result)["hidden_content"] == {"places": ["slide2"]} and "Slaid 2" in texts(result)


# Forms --------------------------------------------------------------------------------------------------------------


def test_a_form_value_with_several_lines_appears_once(tmp_path):
    drawn = "Perjalanan ke Pulau Pinang", "untuk siasatan kes 14/2025"
    value = "\\n".join(drawn)
    data = raw_pdf([widget(0, f"/FT /Tx /Ff 4096 /T (cat) /V ({value})")])
    page = documents.pdf.read_pdf

    def with_the_text(path):  # some programs also write the lines on the page, or beside it
        pages = page(path)
        top = round(pages[0]["size"][1]) - 620  # the field is 200 wide and 20 high
        pages[0]["paragraphs"] += [
            {"text": drawn[0], "box": [102, top + 2, 280, top + 9], "hidden": False},
            {"text": drawn[1], "box": [102, top + 11, 280, top + 18], "hidden": False},
            {"text": " ".join(drawn), "box": [34_000, 700, 34_300, 712], "hidden": False},
            {"text": "Perjalanan ke Pulau Pinang", "box": [100, 100, 300, 112], "hidden": False},
        ]
        for part in pages[0]["paragraphs"]:
            part |= {"before": part["text"], "covert": []}
        return pages

    path = tmp_path / "a.pdf"
    path.write_bytes(data)
    with pytest.MonkeyPatch.context() as patch:
        patch.setattr(documents.pdf, "read_pdf", with_the_text)
        found = [s["text"] for s in documents.extract(str(path), "a.pdf", "application/pdf", str(tmp_path))["segments"]]
    assert sum("untuk siasatan" in t for t in found) == 1
    assert found.count("Perjalanan ke Pulau Pinang") == 1  # the same words elsewhere on the page are the page's own


# Exports ------------------------------------------------------------------------------------------------------------


def disputed(api) -> list[dict]:
    segments = base(api)["segments"]
    text = "Dia membayar RM 8,000.00 sahaja kepada Lim"
    words = [{"t": t, "s": 100 * n, "e": 100 * n + 90} for n, t in enumerate(text.split())]
    words[2] |= {"d": True, "alt": "RM 3,000.00", "alt_from": "second_model"}
    words[3] |= {"d": True, "alt_span": True}
    words[4] |= {"d": True, "alt": "", "alt_from": "text_layer"}
    words[6] |= {"alt": "Lim Wei", "alt_from": "somewhere_new"}
    segments[0] = {**segments[0], "text": text, "words": words, "flags": ["disagreement", "second_request", "a_flag_of_tomorrow"]}
    return segments


@pytest.mark.parametrize("form", ["pdf", "docx", "txt", "srt", "vtt"])
def test_exports_print_the_other_reading_once_in_place(api, run, form):
    text = shown(export(api, run, form, segments=disputed(api)), form)
    text = " ".join(re.sub(r"(?m)^(\d+$|[\d:,.]+ -->.*$)|<v [^>]*>", "", text).split())
    text = text.replace("‹RM 8,000.00›", "RM 8,000.00")  # plain text has signs around several words
    assert (
        "RM 8,000.00 [second model: RM 3,000.00] sahaja [copier text: nothing here] kepada Lim [other reading: Lim Wei]" in text
    )
    assert text.count("RM 3,000.00") == 1


@pytest.mark.parametrize("form", ["pdf", "docx", "txt"])
def test_flags_are_said_and_an_unknown_one_is_not_dropped(api, run, form):
    text = " ".join(shown(export(api, run, form, segments=disputed(api)), form).split())
    assert "heard at the second try" in text and "carries a mark that this export cannot explain" in text


def test_the_other_reading_is_not_lost_when_the_text_was_edited(api, run):
    segments = disputed(api)
    segments[0]["text"] = "Dia bayar tunai"
    text = " ".join(shown(export(api, run, "txt", segments=segments), "txt").split())
    assert "Dia bayar tunai RM 8,000.00 [second model: RM 3,000.00]" in text


def test_the_new_warnings_have_words(api, run):
    warnings = [
        {
            "code": "hidden_content",
            "serious": True,
            "params": {"places": ["sheet3", "sheet1/rows4-6", "sheet1/columns3", "slide7"]},
        },
        {"code": "tracked_changes", "serious": True, "params": {"count": 4}},
        {"code": "sound_without_words", "serious": False, "params": {"ranges": [[60_000, 120_000]]}},
    ]
    english = " ".join(shown(export(api, run, "section90a_pdf", warnings=warnings), "pdf").split())
    assert "sheet 3; sheet 1, rows 4–6; sheet 1, columns 3; slide 7" in english
    assert "settled: 4" in english and "steady tones" in english
    malay = " ".join(shown(export(api, run, "section90a_pdf", warnings=warnings, locale="ms"), "pdf").split())
    assert "helaian 1, baris 4–6" in malay and "perubahan yang dijejak" in malay


@pytest.mark.parametrize("form", ["pdf", "docx", "txt"])
def test_all_detected_languages_are_listed(api, run, form):
    more = base(api)
    more["item"]["languages"] = ["ms", "zh", "en", "hi"]
    text = " ".join(shown(export(api, run, form, item=more["item"]), form).split())
    row = text[text.index("Languages") : text.index("Languages") + 90]
    assert all(name in row for name in ("Malay", "Chinese", "English", "Hindi", "Tamil"))


# The model is told --------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("kind,purpose,more", [
    ("translate", "translate", {"target_language": "en"}), ("summary", "summary", {"language": "en"}),
    ("extraction", "extract", {"language": "en"}), ("statement_draft", "statement_draft", {"language": "en", "style": "qa"}),
])  # fmt: skip
def test_the_model_is_told_which_words_are_in_dispute(api, run, kind, purpose, more):
    segments = [
        {"id": "a", "speaker": "Speaker 1", "text": "Dia bayar RM 8,000.00 sahaja", "disputed": ["RM 8,000.00"]},
        {"id": "b", "speaker": "Speaker 1", "text": "Itu semua yang berlaku", "disputed": []},
    ]
    run(kind, {"item": api.item(b"x", "a.wav"), "segments": segments, **more})
    sent = api.purpose_calls(purpose)[0]["segments"]
    assert sent[0]["disputed"] == ["RM 8,000.00"] and "disputed" not in sent[1]
    assert "3,000" not in json.dumps(api.purpose_calls(purpose))


def test_a_translated_file_tells_the_model_as_well(api, run):
    data = changed_docx([("", "Saya "), ("del", "tidak pernah "), ("ins", "telah "), ("", "menerima wang")])
    translated(api, run, data, "a.docx")
    (line,) = api.purpose_calls("translate")[0]["segments"]
    assert line["disputed"] == ["telah"] and "pernah" not in json.dumps(api.purpose_calls("translate"))


# Smaller things -----------------------------------------------------------------------------------------------------


def cue_times(text: str) -> list[tuple[int, int]]:
    stamp = r"(\d+):(\d\d):(\d\d)[,.](\d{3})"
    out = []
    for found in re.finditer(f"{stamp} --> {stamp}", text):
        n = [int(x) for x in found.groups()]
        out.append(tuple(((h * 60 + m) * 60 + s) * 1000 + ms for h, m, s, ms in (n[:4], n[4:])))
    return out


@pytest.mark.parametrize("first", ["00:00:00,400", "00:00:01,200", "00:00:03,000"])
def test_low_the_notice_never_lies_over_the_first_words(api, run, first):
    data = f"1\n{first} --> 00:00:04,000\nSelamat pagi semua\n\n2\n00:00:05,000 --> 00:00:06,000\nTerima kasih\n".encode()
    text = translated(api, run, data, "a.srt")[0].decode()
    times = cue_times(text)
    assert "Machine translation" in text and all(a[1] <= b[0] for a, b in zip(times, times[1:], strict=False))


@pytest.mark.parametrize("form", ["srt", "vtt"])
def test_low_the_notice_of_exported_subtitles_never_lies_over_the_first_words(api, run, form):
    times = cue_times(export(api, run, form, rendition=translation()).decode())
    assert all(a[1] <= b[0] for a, b in zip(times[:1], times[1:2], strict=True))


@pytest.mark.parametrize("count", range(6, 15))
def test_low_a_question_stays_with_its_answer_and_signatures_with_the_statement(api, run, count):
    long = "Saya berada di pejabat sehingga jam 3.15 petang dan kemudian pergi ke bank bersama Encik Lim. "
    qa = [{"id": f"b{n}", "type": "qa", "question": f"Soalan nombor{n}?", "answer": f"Jawapan nombor{n}. " + long * (n * 5 % 7),
           "segment_ids": ["seg-0"], "origin": "human"} for n in range(count)]  # fmt: skip
    data = export(api, run, "statement_pdf", statement=statement(blocks=qa))
    pages = [p.get_textpage().get_text_range() for p in pypdfium2.PdfDocument(data)]
    for n in range(count):
        asked = next(i for i, text in enumerate(pages) if f"Soalan nombor{n}?" in text)
        assert f"Jawapan nombor{n}." in pages[asked], n
    signed = [text for text in pages if "bersetuju menandatangani" in text]
    assert "sepanjang pengetahuan" in signed[0] and all("ID pernyataan 5c1f" in " ".join(t.split()) for t in signed)


def test_low_a_report_with_very_many_rows_points_to_the_excel_file(api, run):
    report = usage_report("pdf")
    report["report"]["sections"][0]["rows"] = [
        {"d": f"Jabatan {n}", "n": n, "t": 1000, "p": 0.5, "l": None} for n in range(20_000)]  # fmt: skip
    result = run("report", report)
    text = " ".join(text_of(api.blobs[result["blob_id"]]).split())
    assert "20,000 rows" in text and "The Excel file of this report has all of them" in text
    assert "Jabatan 2999" in text and "Jabatan 3000 " not in text
