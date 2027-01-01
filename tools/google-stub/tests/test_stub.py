"""The stub must refuse what Google or Echoes would refuse, and answer in the documented shape."""

from __future__ import annotations

import base64
import io
import json
import threading
import time
import urllib.error
import urllib.request
import wave

import numpy as np
import pytest

from google_stub.server import serve

RATE = 16_000


@pytest.fixture(scope="module")
def base():
    server = serve()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{server.server_address[1]}"
    server.shutdown()


@pytest.fixture(autouse=True)
def fresh(base):
    post(base, {}, path="/_stub/reset")


def post(base, body, path="/v1beta/interactions", key="test-key"):
    data = body if isinstance(body, bytes) else json.dumps(body).encode()
    headers = {"Content-Type": "application/json", **({"x-goog-api-key": key} if key else {})}
    request = urllib.request.Request(base + path, data=data, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=60) as answer:
            raw, status, head = answer.read(), answer.status, answer.headers
    except urllib.error.HTTPError as refused:
        raw, status, head = refused.read(), refused.code, refused.headers
    try:
        return status, json.loads(raw), head
    except ValueError:
        return status, raw, head


def sound(*tones: tuple[int, float]) -> str:
    pieces = [np.zeros(RATE // 2)]
    for pitch, seconds in tones:
        pieces += [np.sin(2 * np.pi * pitch * np.arange(int(RATE * seconds)) / RATE) * 9000, np.zeros(RATE // 10)]
    out = io.BytesIO()
    with wave.open(out, "wb") as fh:
        fh.setnchannels(1)
        fh.setsampwidth(2)
        fh.setframerate(RATE)
        fh.writeframes(np.concatenate(pieces).astype("<i2").tobytes())
    return base64.b64encode(out.getvalue()).decode()


def speech(audio: str, words: bool = True, speakers: bool = True, **config) -> dict:
    """The request of crates/api/src/broker/google.rs, transcribe_body."""
    mode: dict = {"type": "verbatim"}
    if words:
        mode["timestamp_granularities"] = ["word"]
    if speakers:
        mode["diarization_mode"] = "speaker"
    return {
        "model": "gemini-transcribe-1",
        "store": False,
        "input": [{"type": "audio", "data": audio, "mime_type": "audio/wav"}],
        "generation_config": {"transcription_config": {"mode": mode, **config}},
    }


def obj(**props) -> dict:
    return {"type": "object", "properties": props, "required": list(props)}


def many(item: dict) -> dict:
    return {"type": "array", "items": item}


TEXT = {"type": "string"}
SHAPES = {
    "translate": obj(segments=many(obj(id=TEXT, text=TEXT))),
    "summary": obj(points=many(obj(text=TEXT, segment_ids=many(TEXT)))),
    "extract": obj(entities=many(obj(type=TEXT, text=TEXT, segment_ids=many(TEXT))), gaps=many(obj(question=TEXT, why=TEXT))),
    "statement": obj(
        blocks=many(
            obj(
                type={"type": "string", "enum": ["qa", "para"]},
                question=TEXT,
                answer=TEXT,
                text=TEXT,
                segment_ids=many(TEXT),
            )
        )
    ),
    "describe_picture": obj(kind=TEXT, title=TEXT, description=TEXT),
    "ocr": obj(blocks=many(obj(text=TEXT)), language=TEXT),
    "transcribe": obj(entries=many(obj(start=TEXT, end=TEXT, speaker=TEXT, language=TEXT, text=TEXT))),
}


def ask(shape: str, payload: object, media: dict | None = None) -> dict:
    """The request of crates/api/src/broker/google.rs, text_body."""
    content = [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}, *([media] if media else [])]
    return {
        "model": "gemini-helium",
        "store": False,
        "system_instruction": "Do the work.",
        "input": content,
        "response_format": {"type": "text", "mime_type": "application/json", "schema": SHAPES[shape]},
        "generation_config": {"thinking_level": "low", "max_output_tokens": 65536},
    }


def output(answer: dict) -> dict:
    assert answer["status"] == "completed" and answer["object"] == "interaction"
    step = next(s for s in answer["steps"] if s["type"] == "model_output")
    return json.loads(step["content"][0]["text"])


SEGMENTS = [{"id": f"s{n}", "text": f"Encik Ali membayar RM{n},000 pada 3 Mac 2024."} for n in range(1, 6)]
SOUND = sound((250, 0.3), (300, 0.3), (700, 0.3))


def test_words_have_times_speakers_and_byte_positions(base):
    status, answer, _ = post(base, speech(SOUND))
    content = answer["steps"][-1]["content"][0]
    words = content["annotations"]
    assert status == 200 and content["text"].startswith("[stub] ") and len(words) == 4
    raw = content["text"].encode()
    assert all(raw[w["start_index"] : w["end_index"]].decode() == w["text"] for w in words)
    assert [w["speaker"] for w in words] == ["spk:0", "spk:0", "spk:0", "spk:1"]
    assert abs(float(words[1]["start_offset"][:-1]) - 0.5) < 0.03 and words[1]["start_offset"].endswith("s")
    assert answer["usage"]["total_tokens"] == answer["usage"]["total_input_tokens"] + answer["usage"]["total_output_tokens"]
    assert post(base, speech(SOUND))[1]["steps"] == answer["steps"]


def test_silence_gives_no_words(base):
    assert post(base, speech(sound()))[1]["steps"][-1]["content"][0] == {"type": "text", "text": ""}


def test_the_general_model_transcribes_in_turns(base):
    audio = {"type": "audio", "data": SOUND, "mime_type": "audio/wav"}
    entries = output(post(base, ask("transcribe", {"languages_expected": ["ta"]}, audio))[1])["entries"]
    assert [set(e) for e in entries] == [{"start", "end", "speaker", "language", "text"}] * 2
    assert entries[0]["text"].startswith("[stub] ") and entries[0]["speaker"] != entries[1]["speaker"]


def test_only_the_general_model_hears_the_fourth_voice(base):
    data = sound((250, 0.3), (2725, 0.3), (700, 0.3))
    first = post(base, speech(data))[1]["steps"][-1]["content"][0]
    assert first["text"] == "[stub] Mac kedua" and [w["speaker"] for w in first["annotations"]] == ["spk:0", "spk:0", "spk:1"]
    audio = {"type": "audio", "data": data, "mime_type": "audio/wav"}
    entries = output(post(base, ask("transcribe", {"languages_expected": ["en"]}, audio))[1])["entries"]
    assert [e["text"] for e in entries] == ["[stub] Mac", "yes", "kedua"] and len({e["speaker"] for e in entries}) == 3


def test_each_purpose_answers_in_its_shape(base):
    translated = output(post(base, ask("translate", {"target_language": "English (en)", "before": [], "segments": SEGMENTS}))[1])
    assert [s["id"] for s in translated["segments"]] == [s["id"] for s in SEGMENTS]
    assert all("[stub]" in s["text"] for s in translated["segments"])
    ids = {s["id"] for s in SEGMENTS}
    for shape, key in (("summary", "points"), ("extract", "entities"), ("statement", "blocks")):
        answer = output(post(base, ask(shape, {"language": "ms", "style": "qa", "segments": SEGMENTS}))[1])
        assert answer[key] and all(entry["segment_ids"] and set(entry["segment_ids"]) <= ids for entry in answer[key])
    image = {"type": "image", "data": base64.b64encode(b"png").decode(), "mime_type": "image/png"}
    assert "[stub]" in output(post(base, ask("ocr", {"task": "Copy"}, image))[1])["blocks"][0]["text"]
    picture = output(post(base, ask("describe_picture", {"language": "English (en)"}, image))[1])
    assert picture["kind"] == "content" and "[stub]" in picture["title"] and "[stub]" in picture["description"]


def test_formatting_markers_survive(base):
    marked = [{"id": "s1", "text": "a ⟦1⟧b⟦/1⟧ c ⟦2/⟧"}]
    text = output(post(base, ask("translate", {"target_language": "en", "segments": marked}))[1])["segments"][0]["text"]
    assert text.endswith("a ⟦1⟧b⟦/1⟧ c ⟦2/⟧")


def without(body: dict, key: str) -> dict:
    return {k: v for k, v in body.items() if k != key}


GOOD = ask("translate", {"target_language": "en", "segments": SEGMENTS})
SAID = speech(SOUND)
REFUSED = {
    "no store": (without(GOOD, "store"), 400, "invalid_request"),
    "store true": ({**GOOD, "store": True}, 400, "invalid_request"),
    "store as text": ({**GOOD, "store": "false"}, 400, "invalid_request"),
    "unknown field": ({**GOOD, "temprature": 1}, 400, "parameter_unknown"),
    "temperature is not in this API": ({**GOOD, "generation_config": {"temperature": 0}}, 400, "parameter_unknown"),
    "unknown field in content": ({**GOOD, "input": [{"type": "text", "text": "x", "lang": "en"}]}, 400, "parameter_unknown"),
    "stream": ({**GOOD, "stream": True}, 400, "invalid_request"),
    "background": ({**GOOD, "background": True}, 400, "invalid_request"),
    "memory of earlier calls": ({**GOOD, "previous_interaction_id": "x"}, 400, "invalid_request"),
    "tools": ({**GOOD, "tools": [{"type": "google_search"}]}, 400, "invalid_request"),
    "kept in a cache": ({**GOOD, "cache_control": {"type": "ephemeral"}}, 400, "invalid_request"),
    "labels": ({**GOOD, "labels": {"case": "14"}}, 400, "invalid_request"),
    "service tier": ({**GOOD, "service_tier": "flex"}, 400, "invalid_request"),
    "no input": (without(GOOD, "input"), 400, "invalid_request"),
    "unknown model": ({**GOOD, "model": "gemini-0"}, 404, "model_not_found"),
    "schema without json": ({**GOOD, "response_format": {"type": "text", "schema": {}}}, 400, "invalid_request"),
    "file by address": (
        {**SAID, "input": [{"type": "audio", "uri": "https://a.test/x", "mime_type": "audio/flac"}]}, 400, "invalid_request",
    ),
    "bad base64": ({**SAID, "input": [{"type": "audio", "data": "%%%", "mime_type": "audio/flac"}]}, 400, "invalid_request"),
    "bad mime": ({**SAID, "input": [{"type": "audio", "data": "AAAA", "mime_type": "video/mp4"}]}, 400, "invalid_request"),
    "tamil hint": (speech(SOUND, language_codes=["ta-IN"]), 400, "invalid_request"),
    "smart mode": (speech(SOUND, mode={"type": "smart"}), 400, "invalid_request"),
    "too many terms": (speech(SOUND, custom_vocabulary=["x"] * 1001), 400, "invalid_request"),
    "text for the speech model": ({**SAID, "input": "hello"}, 400, "invalid_request"),
    "speech settings for the text model": ({**GOOD, "generation_config": SAID["generation_config"]}, 400, "invalid_request"),
    "not json": (b"{", 400, "invalid_request"),
}  # fmt: skip


@pytest.mark.parametrize("name", list(REFUSED))
def test_wrong_requests_are_refused(base, name):
    body, status, code = REFUSED[name]
    got, answer, _ = post(base, body)
    assert (got, answer["error"]["code"]) == (status, code)
    assert set(answer["error"]) == {"code", "message"}


def test_speaker_labels_stop_at_fifteen_minutes(base):
    long = sound(*[(250, 0.3)] * 3, (0, 900))
    assert post(base, speech(long))[0] == 400
    assert post(base, speech(long, speakers=False))[0] == 200


def test_keys(base):
    assert post(base, GOOD, key=None)[0] == 401
    assert post(base, GOOD, key="invalid-key")[1]["error"]["code"] == "authentication"
    assert post(base, GOOD, key="forbidden-key")[1]["error"]["code"] == "permission_denied"
    assert post(base, GOOD, path="/v1beta/interactions?key=abc", key=None)[0] == 404


def test_faults_on_demand(base):
    def order(**fault):
        assert post(base, fault, path="/_stub/faults")[0] == 200

    order(fault="429", retry_after=7, times=2)
    for _ in range(2):
        status, answer, head = post(base, GOOD)
        assert (status, answer["error"]["code"], head["Retry-After"]) == (429, "rate_limit_exceeded", "7")
    assert post(base, GOOD)[0] == 200
    order(fault="500", model="gemini-transcribe-1")
    assert post(base, GOOD)[0] == 200
    assert post(base, SAID)[0] == 500
    order(fault="slow", delay_ms=400)
    began = time.monotonic()
    assert post(base, GOOD)[0] == 200 and time.monotonic() - began >= 0.4
    order(fault="malformed")
    with pytest.raises(ValueError):
        output(post(base, GOOD)[1])
    order(fault="garbage")
    assert isinstance(post(base, GOOD)[1], bytes)
    order(fault="missing")
    assert len(output(post(base, GOOD)[1])["segments"]) == 4
    order(fault="incomplete")
    assert post(base, GOOD)[1]["status"] == "incomplete"
    order(fault="invented")
    assert output(post(base, ask("summary", {"segments": SEGMENTS}))[1])["points"][0]["segment_ids"] == ["s999999"]


def test_faults_by_words_in_the_text(base):
    once = ask("translate", {"target_language": "en", "segments": [{"id": "s1", "text": "Hello stub:429"}]})
    assert [post(base, once)[0] for _ in range(2)] == [429, 200]
    always = ask("translate", {"target_language": "en", "segments": [{"id": "s1", "text": "Hello stub:500!"}]})
    assert [post(base, always)[0] for _ in range(2)] == [500, 500]


def test_the_request_list_holds_no_content(base):
    post(base, GOOD)
    post(base, without(GOOD, "store"))
    with urllib.request.urlopen(base + "/_stub/requests", timeout=10) as answer:
        text = answer.read().decode()
    assert [i["status"] for i in json.loads(text)["items"]] == [200, 400]
    assert "Encik" not in text
