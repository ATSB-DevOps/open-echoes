"""Deterministic answers in the shape that the request's JSON schema asks for."""

from __future__ import annotations

import json
import re

from .hearing import decode, first_ear, listen, second_ear

TAG = "[stub]"


def find_payload(texts: list[str]) -> dict:
    """The data object that a prompt carries: the JSON object in the text that has a known key, wherever it stands."""
    decoder = json.JSONDecoder()
    known = {"segments", "target_language", "language", "before"}
    best: dict = {}
    for text in texts:
        at = text.find("{")
        while at >= 0:
            try:
                value, end = decoder.raw_decode(text, at)
            except ValueError:
                at = text.find("{", at + 1)
                continue
            if isinstance(value, dict):
                value = value.get("input") if isinstance(value.get("input"), dict) else value
                if len(known & value.keys()) > len(known & best.keys()):
                    best = value
            at = text.find("{", end)
        # Segments may also stand in the prompt as a bare list.
        if "segments" not in best:
            match = re.search(r"\[\s*\{", text)
            if match:
                try:
                    value, _ = decoder.raw_decode(text, match.start())
                except ValueError:
                    continue
                if isinstance(value, list) and all(isinstance(v, dict) and "id" in v for v in value):
                    best = {**best, "segments": value}
    return best


def _resolve(schema: dict, root: dict) -> dict:
    while "$ref" in schema:
        node: object = root
        for step in schema["$ref"].removeprefix("#/").split("/"):
            node = node[step]  # type: ignore[index]
        schema = node  # type: ignore[assignment]
    for name in ("anyOf", "oneOf"):
        for option in schema.get(name) or []:
            if option.get("type") != "null":
                return _resolve(option, root)
    return schema


def _type(schema: dict) -> str:
    kind = schema.get("type")
    if isinstance(kind, list):
        kind = next((k for k in kind if k != "null"), "string")
    return kind or ("object" if "properties" in schema else "string")


def _fields(schema: dict, key: str, root: dict) -> dict | None:
    """Properties of the items of the array `key`, or None when the schema has no such array."""
    array = _resolve(root.get("properties", {}).get(key, {}), root) if schema is root else {}
    if _type(array) != "array":
        return None
    return _resolve(array.get("items") or {}, root).get("properties", {})


def _filler(schema: dict, root: dict, name: str = "") -> object:
    schema = _resolve(schema, root)
    if schema.get("enum"):
        return schema["enum"][0]
    kind = _type(schema)
    if kind == "object":
        return {k: _filler(v, root, k) for k, v in (schema.get("properties") or {}).items()}
    if kind == "array":
        return [_filler(schema.get("items") or {}, root, name) for _ in range(max(1, schema.get("minItems", 1)))]
    if kind in ("integer", "number"):
        return 0
    if kind == "boolean":
        return False
    return "en" if "language" in name else f"{TAG} {name}"


def _time(seconds: float, name: str, schema: dict) -> object:
    if _type(schema) == "string":
        return f"{seconds:.3f}s"
    value = seconds * 1000 if "ms" in name.lower() else seconds
    return round(value) if _type(schema) == "integer" else round(value, 3)


def _utterances(audio: bytes, key: str, fields: dict) -> dict:
    """Structured transcription by the general model: whole utterances with rough times."""
    words = second_ear(listen(decode(audio)))
    groups: list[list] = []
    for word in words:
        if groups and groups[-1][-1].voice == word.voice and word.start - groups[-1][-1].end < 0.9 and len(groups[-1]) < 25:
            groups[-1].append(word)
        else:
            groups.append([word])
    labels: dict[int, str] = {}
    out = []
    for number, group in enumerate(groups):
        text = " ".join(w.text for w in group)
        entry = {}
        for name, spec in fields.items():
            low = name.lower()
            if "text" in low or "transcript" in low:
                entry[name] = f"{TAG} {text}" if number == 0 else text
            elif "start" in low:
                entry[name] = _time(round(group[0].start, 1), name, spec)
            elif "end" in low:
                entry[name] = _time(round(group[-1].end, 1), name, spec)
            elif "speaker" in low:
                entry[name] = labels.setdefault(group[0].voice, f"S{len(labels) + 1}")
            elif "lang" in low:
                entry[name] = "ta" if number % 2 == 0 else "en"
            else:
                entry[name] = _filler(spec, {}, name)
        out.append(entry)
    return {key: out}


def _short(text: str, most: int = 140) -> str:
    text = re.sub(re.escape(TAG) + r"\s*", "", text)
    return text if len(text) <= most else text[: most - 1] + "…"


def _facts(segments: list[dict]) -> list[dict]:
    patterns = (
        ("person", r"\[PERSON_\d+[A-Z]+\]"),
        ("money", r"\b(?:RM|USD|MYR)\s?[\d,.]*\d"),
        ("date", r"\b\d{1,2}[/ .-](?:\d{1,2}|[A-Z][a-z]+)[/ .-]\d{2,4}\b"),
        ("person", r"\b(?:Encik|Puan|Mr|Ms|Dr|Tan Sri|Dato'?)\.? [A-Z][\w']+(?: [A-Z][\w']+)*"),
        ("organisation", r"\b[A-Z][\w&]+(?: [A-Z][\w&]+)* (?:Sdn\.? Bhd|Berhad|Bank|Ltd)\b"),
    )
    found: dict[tuple[str, str], list[str]] = {}
    for segment in segments:
        for kind, pattern in patterns:
            for hit in re.findall(pattern, segment["text"]):
                found.setdefault((kind, hit), []).append(segment["id"])
    if not found and segments:
        found[("statement", _short(segments[0]["text"], 60))] = [segments[0]["id"]]
    return [{"type": k, "text": f"{TAG} {t}", "segment_ids": list(dict.fromkeys(ids))} for (k, t), ids in found.items()]


def structured(request: dict, faults: set[str]) -> object:
    schema = (request["format"] or {}).get("schema") or {}
    texts = [c["text"] for c in request["content"] if c["type"] == "text"]
    media = next((c for c in request["content"] if c["type"] != "text"), None)
    if media and media["type"] == "audio":
        for key in schema.get("properties") or {}:
            fields = _fields(schema, key, schema)
            if fields:
                return _utterances(media["data"], key, fields)
    payload = find_payload(texts)
    segments = [s for s in payload.get("segments") or [] if isinstance(s, dict) and "id" in s and "text" in s]
    out = _filler(schema, schema)
    if not isinstance(out, dict):
        return out
    if media and media["type"] == "image" and "description" in out:
        return {"kind": "content", "title": f"{TAG} Picture", "description": f"{TAG} A test picture."}
    if media and media["type"] == "image" and "blocks" in out:
        size = len(media["data"])
        out["blocks"] = [{"text": f"{TAG} Text read from a picture"}, {"text": f"{TAG} The picture has {size} bytes"}]
        out["language"] = "en"
        return out
    if "segments" in out:
        out["segments"] = [{"id": s["id"], "text": f"{TAG} {_short(s['text'], 100_000)}"} for s in segments]
        for line in out["segments"]:
            code = r"\[[A-Z]+_\d+[A-Z]*\]"
            if "copy" in faults:
                line["text"] = line["text"].removeprefix(TAG + " ")
            if "drop_code" in faults:
                line["text"] = re.sub(code, "", line["text"], count=1)
            if "double_code" in faults:
                line["text"] = re.sub(code, r"\g<0>\g<0>", line["text"], count=1)
            if "change_code" in faults:
                line["text"] = re.sub(code, "[PERSON_999Z]", line["text"], count=1)
            if "invent_code" in faults:
                line["text"] += " [PHONE_999999]"
        if "missing" in faults:
            out["segments"] = out["segments"][:-1]
    if "points" in out:
        chosen = segments[:: max(1, -(-len(segments) // 6))]
        out["points"] = [{"text": f"{TAG} {_short(s['text'])}", "segment_ids": [s["id"]]} for s in chosen]
    if "entities" in out:
        out["entities"] = _facts(segments)
    if "gaps" in out:
        out["gaps"] = [{"question": f"{TAG} Who approved the payment?", "why": f"{TAG} No name was given."}]
    if "blocks" in out and "points" not in out:
        style = payload.get("style", "qa")
        blocks = []
        if style == "qa":
            for a, b in zip(segments[::2], segments[1::2], strict=False):
                blocks.append(
                    {"type": "qa", "question": f"{TAG} {_short(a['text'], 2000)}", "answer": f"{TAG} {_short(b['text'], 2000)}",
                     "segment_ids": [a["id"], b["id"]]}
                )  # fmt: skip
        if style != "qa" or not blocks:
            blocks = [{"type": "para", "text": f"{TAG} {_short(s['text'], 2000)}", "segment_ids": [s["id"]]} for s in segments]
        out["blocks"] = blocks
    if "invented" in faults:
        for key in ("points", "entities", "blocks"):
            for entry in out.get(key) or []:
                entry["segment_ids"] = ["s999999"]
    return out


def transcript(request: dict) -> dict:
    """Content of gemini-transcribe-1: text with word_info annotations, positions counted in UTF-8 bytes."""
    words = first_ear(listen(decode(request["content"][0]["data"])))
    if not words:
        return {"type": "text", "text": ""}
    labels: dict[int, str] = {}
    malay = {"saya", "bekerja", "sebagai", "akauntan", "pada", "bulan", "dipindahkan", "ke", "akaun", "surat", "itu", "tanpa",
             "daripada", "lembaga", "pengarah", "kedua", "tuan", "betul", "selepas", "mesyuarat", "semalam", "asal"}  # fmt: skip
    text = ""
    notes = []
    entries = [
        (TAG, words[0].start, words[0].start, words[0].voice),
        *((w.text, w.start, w.end, w.voice) for w in words),
    ]
    for word, start, end, voice in entries:
        text += " " if text else ""
        first = len(text.encode())
        text += word
        note = {"type": "word_info", "text": word, "start_index": first, "end_index": len(text.encode())}
        note["language_code"] = "ms-MY" if word in malay else "en-US"
        if request["asr"]["words"]:
            note["start_offset"], note["end_offset"] = f"{start:.3f}s", f"{end:.3f}s"
        if request["asr"]["speakers"]:
            note["speaker"] = labels.setdefault(voice, f"spk:{len(labels)}")
        notes.append(note)
    return {"type": "text", "text": text, "annotations": notes}
