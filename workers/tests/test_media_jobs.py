"""Whole recordings through the real pipeline, with generated sound and a recogniser that listens to it."""

from __future__ import annotations

import json
import subprocess

import numpy as np
import pytest
from conftest import Voice, wav
from fake_api import Reply


def context(api, data: bytes, name: str = "rakaman.wav", hints=(), **options) -> dict:
    return {
        "item": api.item(data, name, "audio/wav", kind="audio"),
        "source_blob_id": api.blob(data),
        "language_hints": list(hints),
        "options": {"diarize": True, "second_opinion": False, **options},
    }


def words_of(result: dict) -> list[str]:
    return [w["t"] for s in result["segments"] for w in s["words"]]


def talk(minutes: float, seed: int = 1) -> Voice:
    voice = Voice(seed).pause(0.5)
    while voice.seconds < minutes * 60:
        voice.sentence(0).pause(0.6).sentence(1, words=6).pause(1.5)
    return voice


@pytest.fixture(scope="module")
def long_talk() -> tuple[Voice, bytes]:
    voice = talk(21)
    return voice, voice.wav()


def test_long_recording_keeps_every_word_once_and_in_order(api, run, long_talk):
    voice, data = long_talk
    result = run("ingest_media", context(api, data))
    assert len(api.heard) == 3
    assert words_of(result) == [w[0] for w in voice.words]
    starts = [w["s"] for s in result["segments"] for w in s["words"]]
    assert max(abs(a - b[1] * 1000) for a, b in zip(starts, voice.words, strict=True)) < 60
    # Both people speak in each overlap here, so the labels are carried over and nothing is flagged.
    names = {0: "Speaker 1", 1: "Speaker 2"}
    spoken_by = [s["speaker"] for s in result["segments"] for _ in s["words"]]
    assert spoken_by == [names[w[2]] for w in voice.words]
    assert all(s["flags"] == [] for s in result["segments"])
    assert result["languages"] == ["ms"]
    assert abs(result["duration_ms"] - voice.seconds * 1000) < 50
    assert all(0 <= p <= 1 for p in result["peaks"])
    assert abs(len(result["peaks"]) * result["step_ms"] - result["duration_ms"]) <= result["step_ms"]
    assert {b["stage"] for b in api.beats} >= {"transcribing"}


def test_speaker_who_is_silent_at_the_cut_becomes_a_new_flagged_label(api, run):
    voice = Voice(3).pause(0.5)
    while voice.seconds < 14 * 60:
        # Around the cut near minute 8 only the second person speaks.
        speaker = 1 if 6.5 * 60 < voice.seconds < 9.5 * 60 else int(voice.random.integers(0, 2))
        voice.sentence(speaker).pause(1.4)
    result = run("ingest_media", context(api, voice.wav()))
    flagged = {s["speaker"] for s in result["segments"] if "new_speaker_label" in s["flags"]}
    assert flagged == {"Speaker 3"}
    assert len({s["speaker"] for s in result["segments"]}) == 3
    assert words_of(result) == [w[0] for w in voice.words]


def test_tamil_hint_gives_segment_times_and_flags(api, run):
    result = run("ingest_media", context(api, talk(0.5).wav(), hints=["ta", "en"]))
    assert api.heard[0]["language_hints"] == ["ta", "en"]
    assert result["segments"]
    for segment in result["segments"]:
        assert "no_timing" in segment["flags"]
        assert {(w["s"], w["e"]) for w in segment["words"]} == {(segment["start_ms"], segment["end_ms"])}
    assert result["languages"] == ["ta"]


def test_long_tamil_recording_keeps_every_word(api, run):
    voice = talk(13, seed=5)
    result = run("ingest_media", context(api, voice.wav(), hints=["ta"]))
    assert len(api.heard) == 2
    assert words_of(result) == [w[0].replace("invoice", "invois") for w in voice.words]


def test_second_opinion_marks_the_words_on_which_models_disagree(api, run):
    voice = Voice().pause(0.5)
    for pitch in (100, 125, 675, 150, 175):  # 675 Hz is "invoice", which the second model mishears
        voice.say(pitch)
    result = run("ingest_media", context(api, voice.wav(), second_opinion=True, diarize=False))
    assert [h["pass"] for h in api.heard] == ["primary", "second"]
    segment = result["segments"][0]
    assert [w["t"] for w in segment["words"] if w.get("d")] == ["invoice"]
    assert segment["flags"] == ["disagreement"]
    assert segment["model_call_id"] == "call-1" and segment["second_model_call_id"] == "call-2"
    assert segment["speaker"] is None


def test_second_opinion_that_fails_is_not_left_out_silently(api, run):
    def answer(meta, words, count):
        if meta["pass"] == "second":
            raise Reply(502, "model_error", "The model failed.")
        return None

    api.on_transcribe = answer
    assert run.fails("ingest_media", context(api, talk(0.2).wav(), second_opinion=True))["retryable"]


def test_one_microphone_per_person_uses_the_channels(api, run):
    left, right = Voice(1).pause(0.5), Voice(2).pause(0.5)
    for _ in range(6):
        left.sentence(0)
        right.pause(left.seconds - right.seconds + 0.5)
        right.sentence(1)
        left.pause(right.seconds - left.seconds + 0.5)
    a, b = left.samples(), right.samples()
    size = max(len(a), len(b))
    both = np.stack([np.pad(a, (0, size - len(a))), np.pad(b, (0, size - len(b)))], axis=1)
    result = run("ingest_media", context(api, wav(both)))
    assert {s["speaker"] for s in result["segments"]} == {"Channel 1", "Channel 2"}
    assert all(h["diarize"] is False for h in api.heard)
    said = {c: [w["t"] for s in result["segments"] if s["speaker"] == c for w in s["words"]] for c in ("Channel 1", "Channel 2")}
    assert said == {"Channel 1": [w[0] for w in left.words], "Channel 2": [w[0] for w in right.words]}


def test_ordinary_stereo_is_not_split(api, run):
    one = talk(0.4).samples()
    both = np.stack([one, (one * 0.7).astype(np.int16)], axis=1)
    result = run("ingest_media", context(api, wav(both)))
    assert {s["speaker"] for s in result["segments"]} == {"Speaker 1", "Speaker 2"}


def test_quiet_speech_is_flagged(api, run):
    result = run("ingest_media", context(api, Voice().pause(0.5).sentence(0, gain=0.004).wav()))
    assert [s["flags"] for s in result["segments"]] == [["low_audio"]]


def test_silence_is_not_sent_to_the_model(api, run):
    result = run("ingest_media", context(api, wav(np.zeros(16_000 * 20, dtype=np.int16))))
    assert api.heard == [] and result["segments"] == []


@pytest.mark.parametrize("codec", ["mpeg4", "libx264"])
def test_video_gets_a_playable_version_without_metadata(api, run, tmp_path, codec):
    sound = tmp_path / "s.wav"
    sound.write_bytes(Voice().pause(0.4).sentence(0).wav())
    film = tmp_path / "in.mkv"
    subprocess.run(
        ["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=10:duration=3", "-i", str(sound),
         "-c:v", codec, "-pix_fmt", "yuv420p", "-c:a", "aac", "-metadata", "title=SECRET-TITLE", str(film)],
        check=True,
    )  # fmt: skip
    result = run("ingest_media", context(api, film.read_bytes(), "a.mkv"))
    made = api.uploads[result["playback_blob_id"]]
    assert made["mime"] == "video/mp4" and made["kind"] == "playback" and made["name"] == "playback.mp4"
    out = tmp_path / "out.mp4"
    out.write_bytes(api.blobs[result["playback_blob_id"]])
    probe = subprocess.run(
        ["ffprobe", "-loglevel", "error", "-of", "json", "-show_streams", "-show_format", str(out)],
        capture_output=True,
        check=True,
    ).stdout
    assert b"SECRET-TITLE" not in probe
    assert [s["codec_name"] for s in json.loads(probe)["streams"]] == ["h264", "aac"]
    assert len(words_of(result)) == 8


def test_video_without_sound_and_damaged_files_are_refused(api, run, tmp_path):
    film = tmp_path / "mute.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=d=1", str(film)], check=True)
    assert run.fails("ingest_media", context(api, film.read_bytes()))["code"] == "no_audio"
    assert run.fails("ingest_media", context(api, b"not a recording at all" * 50))["code"] == "media_unreadable"


def test_a_playlist_cannot_make_ffmpeg_open_other_files(api, run, tmp_path):
    secret = tmp_path / "secret.wav"
    secret.write_bytes(Voice().sentence(0).wav())
    for data in (
        f"#EXTM3U\n#EXT-X-TARGETDURATION:5\n#EXTINF:5,\n{secret}\n#EXT-X-ENDLIST\n".encode(),
        f"ffconcat version 1.0\nfile '{secret}'\n".encode(),
    ):
        assert run.fails("ingest_media", context(api, data))["code"] == "media_unreadable"
    assert api.heard == []


def test_a_changed_source_file_is_refused(api, run):
    data = Voice().sentence(0).wav()
    bad = context(api, data)
    bad["item"]["sha256"] = "0" * 64
    failure = run.fails("ingest_media", bad)
    assert failure["code"] == "source_hash_mismatch" and not failure["retryable"]
