from threading import Thread

import httpx
import pytest

import server
from finder import mykad, spans


@pytest.mark.parametrize("separator", ["", "-", ".", " "])
def test_birthplace_and_calendar(separator):
    for region in range(100):
        value = separator.join(("000229", f"{region:02}", "1234"))
        valid = (
            1 <= region <= 68
            or region in {71, 72, 98, 99}
            or 74 <= region <= 79
            or 82 <= region <= 93
        )
        assert (spans(value, [])[0]["kind"] == "mykad") == valid
    assert not mykad("990229141234")
    assert not mykad("001300141234")


@pytest.mark.parametrize(
    "value",
    [
        "one two 34 double five six",
        "satu dua tiga empat dua kali lima enam",
        "一二三四五六七",
        "ஒன்று இரண்டு மூன்று நான்கு ஐந்து ஆறு ஏழு",
        "０１２３４５６７８９",
    ],
)
def test_spoken_figures(value):
    found = spans("😀 " + value, [])
    assert len(found) == 1
    assert found[0]["start"] == 2 and found[0]["end"] == 2 + len(value)
    assert found[0]["kind"] in {"account", "phone"}


def test_titles_and_overlaps():
    text = "Datuk Seri Ahmad bin Musa"
    hit = spans(text, [(0, len(text), 0.7)])[0]
    assert text[hit["start"] : hit["end"]] == "Ahmad bin Musa"
    assert spans("陈先生", [])[0]["end"] == 1
    assert not spans("saya", [(0, 4, 0.9)])
    assert spans("4111 1111 1111 1111", [])[0]["rule"] == "luhn"
    assert not spans("RM 1000000", [])


@pytest.mark.parametrize(
    ("text", "predicted", "names"),
    [
        ("Osman bin Che Man", "Osman bin Che Man", ["Osman bin Che Man"]),
        ("osman bin che man", "osman bin che man", ["osman bin che man"]),
        ("Lee Ke Xin", "Lee Ke Xin", ["Lee Ke Xin"]),
        ("Ada Chin", "Ada Chin", ["Ada Chin"]),
        ("Suresh, Bala, 3 May", "Suresh, Bala, 3 May", ["Suresh", "Bala"]),
        ("Suresh said Bala", "Suresh said Bala", ["Suresh", "Bala"]),
        ("Rosli Hakim", "Rosli Hakim", ["Rosli Hakim"]),
        ("the judge", "the judge", []),
        ("father in law", "father in law", []),
    ],
)
def test_a_name_is_neither_cut_nor_lost(text, predicted, names):
    at = text.index(predicted)
    assert [
        text[h["start"] : h["end"]]
        for h in spans(text, [(at, at + len(predicted), 0.5)])
    ] == names


@pytest.mark.parametrize(
    ("text", "found"),
    [
        ("the lorry had 6 wheels", []),
        ("the car took us 25 minutes", []),
        ("an MX 10 monitor", []),
        ("plate vb 7", ["vb 7"]),
        ("Kereta VBA 7", ["VBA 7"]),
        ("WD 4321 K", ["WD 4321 K"]),
        ("2500000 ringgit", []),
    ],
)
def test_counts_are_not_plates_or_accounts(text, found):
    assert [text[h["start"] : h["end"]] for h in spans(text, [])] == found


def test_auth_and_capacity(monkeypatch):
    monkeypatch.setattr(server, "secret", b"Bearer dummy", raising=False)
    with server.Server(("127.0.0.1", 0), server.Request) as http:
        thread = Thread(target=http.serve_forever, daemon=True)
        thread.start()
        try:
            with httpx.Client(
                base_url=f"http://127.0.0.1:{http.server_port}", trust_env=False
            ) as client:
                assert client.post("/find", json={}).status_code == 403
                client.headers["Authorization"] = "Bearer dummy"
                assert (
                    client.post("/find", json={"texts": [{}] * 1025}).status_code == 413
                )
                assert (
                    client.post(
                        "/find", json={"texts": [{"text": "a" * 64001}]}
                    ).status_code
                    == 413
                )
                for _ in range(5):
                    assert server.slots.acquire(False)
                try:
                    assert client.post("/find", json={}).status_code == 503
                finally:
                    for _ in range(5):
                        server.slots.release()
        finally:
            http.shutdown()
            thread.join()


def test_dates_times_plates_and_passports():
    assert not spans("On 12 May 2026 at 10:30. RM 1200.", [])
    assert not spans("2026-12-29", [])
    for value, kind in (("WXY 1234", "plate"), ("A12345678", "passport")):
        hit = spans(value, [])[0]
        assert (hit["start"], hit["end"], hit["kind"]) == (0, len(value), kind)


def test_plate_context_and_boundaries():
    for s in (
        "was 35",
        "are 20",
        "dan 3 orang",
        "Act 709",
        "LOT 88",
        "up 12",
        "Q3",
        "A4",
        "USB 3",
        "Mac 2026",
        "KG 200",
        "Section AB123",
        "model XYZ 123",
        "abc 1234",
        "RM 1,250.50",
        "15, 16, 17, 18",
    ):
        assert not spans(s, [])
    for s, v in (
        ("plate w1", "w1"),
        ("kereta bxy 22", "bxy 22"),
        ("车牌W 5", "W 5"),
        ("வண்டி abc123", "abc123"),
        ("AB12", "AB12"),
        ("P567", "P567"),
        ("or 04 261 7788", "04 261 7788"),
        ("(03) 7956 2233", "(03) 7956 2233"),
    ):
        (h,) = spans(s, [])
        assert s[h["start"] : h["end"]] == v
        assert h["kind"] == ("phone" if "7788" in v or "2233" in v else "plate")


def test_people_and_titles():
    for s in (
        "He",
        "her",
        "Saya",
        "Kami",
        "I",
        "my wife",
        "My brother",
        "The witness",
        "The manager",
        "the driver",
        "boss saya",
        "kerani itu",
        "polis",
        "accountant",
        "我",
        "他",
        "警察",
        "经理",
        "员工",
        "அவர்",
        "நாங்கள்",
        "1234",
        "the officers",
        "my sisters",
        "12 March 2026",
    ):
        assert not spans(s, [(0, len(s), 0.9)])
    for s, v in (
        ("my wife Aminah", "Aminah"),
        ("Mr Baker", "Baker"),
        ("Dr Driver", "Driver"),
        ("陈小王先生", "陈小王"),
        ("pegawai Aziz itu", "Aziz"),
    ):
        (h,) = spans(s, [(0, len(s), 0.9)])
        assert s[h["start"] : h["end"]] == v


def test_speech_pauses_and_addresses():
    for s in (
        "kosong satu dua, tiga empat lima, enam tujuh lapan sembilan",
        "one er two. three em four uh five um six ah seven lah eight",
        "ahmad dot faizal at gmail dot com",
        "ali titik abu alias mail titik my",
        "lee underscore lim at the rate mail dot com",
        "li点ming艾特mail点cn",
    ):
        (h,) = spans(s, [])
        assert (h["start"], h["end"]) == (0, len(s))
        assert h["kind"] == ("email" if "mail" in s else "account")


def test_private_lru_and_batch_order():
    from collections import OrderedDict
    from unittest.mock import Mock

    from finder import Finder

    finder = Finder.__new__(Finder)
    finder.cache = OrderedDict()
    finder.key = b"test"
    finder.model = Mock()
    finder.model.inference.return_value = [[], []]
    assert finder.find(["longer", "longer", "x"]) == [[], [], []]
    assert finder.model.inference.call_args.args[0] == ["x", "longer"]
    oldest, newest = finder.cache
    assert len(oldest) == len(newest) == 32
    assert list(finder.cache.values()) == [[], []]
    finder.cache.update((n.to_bytes(32), []) for n in range(19998))
    finder.find(["longer"])
    finder.model.inference.assert_called_once()
    finder.model.inference.return_value = [[]]
    finder.find(["new"])
    assert len(finder.cache) == 20000
    assert oldest in finder.cache and newest not in finder.cache


def test_character_offsets():
    from finder import spaced

    source = "😀a陈明 ரவிஇடம்"
    text, offsets = spaced(source)
    assert " 陈  明 " in text
    assert "ரவி இடம்" in text
    for name in ("陈  明", "ரவி"):
        start = text.index(name)
        end = start + len(name)
        assert source[offsets[start] : offsets[end - 1] + 1] == name.replace(" ", "")
