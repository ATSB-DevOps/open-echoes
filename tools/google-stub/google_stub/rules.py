"""Checks a request against the documented API and against what Echoes promises (store: false, everything inline)."""

from __future__ import annotations

import base64
import binascii

TRANSCRIBE = "gemini-transcribe-1"
TEXT = "gemini-helium"


class Refused(Exception):
    def __init__(self, status: int, code: str, message: str, headers: dict[str, str] | None = None):
        super().__init__(message)
        self.status, self.code, self.message, self.headers = status, code, message, headers or {}


# Fields of a create request. Those that would keep data at Google or reach outside are known but refused below.
_TOP = {
    "model", "input", "system_instruction", "generation_config", "response_format", "store", "safety_settings",
}  # fmt: skip
_NEVER = {
    "stream", "background", "previous_interaction_id", "tools", "environment", "webhook_config", "agent", "agent_config",
    "continuation_token", "cache_control", "labels", "service_tier",
}  # fmt: skip
_GENERATION = {
    "seed", "stop_sequences", "tool_choice", "thinking_level", "thinking_summaries", "max_output_tokens", "video_config",
    "transcription_config", "structured_speech_config",
}  # fmt: skip
_CONTENT = {
    "text": {"type", "text", "annotations"},
    "audio": {"type", "data", "uri", "mime_type", "channels", "sample_rate", "processing"},
    "image": {"type", "data", "uri", "mime_type", "resolution", "annotations"},
}
_MIME = {
    "audio": {f"audio/{x}" for x in ("wav", "mp3", "aiff", "aac", "ogg", "flac", "mpeg", "m4a", "l16", "opus", "alaw",
                                     "mulaw", "webm")},
    "image": {f"image/{x}" for x in ("png", "jpeg", "webp", "heic", "heif", "gif", "bmp", "tiff")},
}  # fmt: skip
_LANGUAGES = {
    "af",
    "am",
    "ar",
    "hy",
    "as",
    "az",
    "be",
    "bn",
    "bs",
    "bg",
    "rup",
    "my",
    "yue",
    "ca",
    "ceb",
    "km",
    "hr",
    "cs",
    "da",
    "nl",
    "en",
    "et",
    "fa",
    "fil",
    "fi",
    "fr",
    "gl",
    "ka",
    "de",
    "el",
    "gu",
    "ha",
    "he",
    "hi",
    "hu",
    "is",
    "id",
    "it",
    "ja",
    "jv",
    "kea",
    "kn",
    "kk",
    "ko",
    "ky",
    "lv",
    "ln",
    "lt",
    "mk",
    "ms",
    "ml",
    "mt",
    "cmn",
    "mr",
    "mn",
    "ne",
    "nb",
    "or",
    "pl",
    "pt",
    "pa",
    "ro",
    "ru",
    "sr",
    "sd",
    "sk",
    "sl",
    "es",
    "sw",
    "sv",
    "tg",
    "te",
    "th",
    "tr",
    "uk",
    "uz",
    "vi",
}


def _bad(message: str, code: str = "invalid_request") -> Refused:
    return Refused(400, code, message)


def _known(value: object, allowed: set[str], where: str) -> dict:
    if not isinstance(value, dict):
        raise _bad(f"'{where}' must be an object.")
    for name in value:
        if name not in allowed:
            raise _bad(f"Unknown parameter '{name}' at '{where}'.", "parameter_unknown")
    return value


def _content(value: object, where: str) -> dict:
    if not isinstance(value, dict) or value.get("type") not in _CONTENT:
        raise _bad(f"The value is not supported for 'type' at '{where}'. Supported values: 'text', 'audio', 'image'.")
    kind = value["type"]
    _known(value, _CONTENT[kind], where)
    if kind == "text":
        if not isinstance(value.get("text"), str):
            raise _bad(f"'text' is required at '{where}'.")
        return {"type": "text", "text": value["text"]}
    if value.get("uri"):
        raise _bad(f"'uri' at '{where}': Echoes must send media inline, never through the Files API.")
    if value.get("mime_type") not in _MIME[kind]:
        raise _bad(f"The value is not supported for 'mime_type' at '{where}'.")
    try:
        data = base64.b64decode(value.get("data") or "", validate=True)
    except (binascii.Error, TypeError):
        raise _bad(f"'data' at '{where}' is not valid base64.") from None
    if not data:
        raise _bad(f"'data' is required at '{where}'.")
    return {"type": kind, "data": data, "mime_type": value["mime_type"]}


def _input(value: object) -> list[dict]:
    if isinstance(value, str) and value:
        return [{"type": "text", "text": value}]
    if isinstance(value, dict):
        value = [value]
    if not isinstance(value, list) or not value:
        raise _bad("'input' is required.")
    out = []
    for n, entry in enumerate(value):
        if isinstance(entry, dict) and entry.get("type") in ("user_input", "model_output"):
            step = _known(entry, {"type", "content", "id"}, f"input[{n}]")
            out += [_content(c, f"input[{n}].content[{k}]") for k, c in enumerate(step.get("content") or [])]
        else:
            out.append(_content(entry, f"input[{n}]"))
    return out


def _transcription(value: object) -> dict:
    where = "generation_config.transcription_config"
    config = _known(value, {"language_codes", "custom_vocabulary", "mode"}, where)
    for code in config.get("language_codes") or []:
        if not isinstance(code, str) or code.split("-")[0] not in _LANGUAGES:
            raise _bad(f"Language code '{code}' is not supported by {TRANSCRIBE}.")
    if len(config.get("custom_vocabulary") or []) > 1000:
        raise _bad("'custom_vocabulary' supports at most 1000 terms.")
    mode = config.get("mode", "verbatim")
    if isinstance(mode, str):
        mode = {"type": mode}
    _known(mode, {"type", "timestamp_granularities", "diarization_mode", "source_text"}, f"{where}.mode")
    if mode.get("type") not in ("verbatim", "smart"):
        raise _bad(f"The value is not supported for 'type' at '{where}.mode'.")
    if mode["type"] == "smart":
        raise _bad("Echoes must use verbatim mode, never smart mode.")
    if "source_text" in mode:
        raise _bad("'source_text' is only supported in smart mode.")
    grains = mode.get("timestamp_granularities") or []
    if any(g != "word" for g in grains):
        raise _bad("The value is not supported for 'timestamp_granularities'. Supported values: 'word'.")
    if mode.get("diarization_mode") not in (None, "speaker"):
        raise _bad("The value is not supported for 'diarization_mode'. Supported values: 'speaker'.")
    return {"words": bool(grains), "speakers": mode.get("diarization_mode") == "speaker"}


def _format(value: object) -> dict | None:
    if value is None:
        return None
    if isinstance(value, list):
        if len(value) != 1:
            raise _bad("Only one text response format is supported here.")
        value = value[0]
    spec = _known(value, {"type", "mime_type", "schema"}, "response_format")
    if spec.get("type") != "text":
        raise _bad("The value is not supported for 'type' at 'response_format'.")
    if spec.get("mime_type") not in (None, "application/json", "text/plain"):
        raise _bad("The value is not supported for 'mime_type' at 'response_format'.")
    if spec.get("schema") is not None:
        if spec.get("mime_type") != "application/json":
            raise _bad("'schema' is only applicable when mime_type is application/json.")
        if not isinstance(spec["schema"], dict):
            raise _bad("'schema' must be an object.")
    return spec


def check(body: object) -> dict:
    """The request in a simple form, or Refused with the documented error shape."""
    if not isinstance(body, dict):
        raise _bad("The request body must be a JSON object.")
    for name in body:
        if name in _NEVER:
            raise _bad(f"Echoes must not use '{name}'.")
        if name not in _TOP:
            raise _bad(f"Unknown parameter '{name}'.", "parameter_unknown")
    if body.get("store") is not False:
        raise _bad('Echoes must send "store": false with every request.')
    model = body.get("model")
    if model not in (TRANSCRIBE, TEXT):
        raise Refused(404, "model_not_found", f"The model '{model}' was not found.")
    content = _input(body.get("input"))
    config = _known(body.get("generation_config") or {}, _GENERATION, "generation_config")
    if config.get("thinking_level") not in (None, "minimal", "low", "medium", "high", "xhigh"):
        raise _bad("The value is not supported for 'thinking_level' at 'generation_config'.")
    if body.get("system_instruction") is not None and not isinstance(body["system_instruction"], str):
        raise _bad("'system_instruction' must be a string.")
    out: dict = {"model": model, "content": content, "format": _format(body.get("response_format")), "asr": None}
    audio = [c for c in content if c["type"] == "audio"]
    if model == TRANSCRIBE:
        if len(audio) != 1 or len(content) != 1:
            raise _bad(f"{TRANSCRIBE} takes exactly one audio input.")
        if out["format"] is not None:
            raise _bad(f"{TRANSCRIBE} does not support 'response_format'.")
        out["asr"] = _transcription(config.get("transcription_config") or {})
    elif "transcription_config" in config:
        raise _bad(f"'transcription_config' is not supported by {TEXT}.")
    return out
