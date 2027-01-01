import json

from google_stub.answers import structured


def test_codes():
    payload = {"segments": [{"id": "s1", "text": "[PERSON_1A] left"}]}
    schema = {"type": "object", "properties": {"segments": {"type": "array"}}}
    request = {"format": {"schema": schema}, "content": [{"type": "text", "text": json.dumps(payload)}]}
    for fault, expected in [
        ("copy", "[PERSON_1A] left"),
        ("drop_code", " left"),
        ("double_code", "[PERSON_1A][PERSON_1A] left"),
        ("change_code", "[PERSON_999Z] left"),
        ("invent_code", "[PERSON_1A] left [PHONE_999999]"),
    ]:
        assert structured(request, {"copy", fault})["segments"][0]["text"] == expected
