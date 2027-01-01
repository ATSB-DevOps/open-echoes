import json
from collections import Counter
from pathlib import Path

from finder import Finder


def test_rates():
    model = Finder()
    rows = [
        json.loads(line)
        for line in Path(__file__).with_name("examples.jsonl").read_text().splitlines()
    ]
    assert len(rows) >= 400
    negatives = errors = 0
    found = model.find([r[1] for r in rows])
    counts = Counter()
    for (lang, text, k, value), hits in zip(rows, found, strict=True):
        if k != "name":
            negatives += 1
            errors += sum(h["kind"] == "name" for h in hits)
        counts[lang, k, "total"] += 1
        for h in hits:
            got = "card" if h["kind"] == "account" and k == "card" else h["kind"]
            counts[
                lang,
                got,
                "hit" if got == k and text[h["start"] : h["end"]] == value else "false",
            ] += 1
    for lang in ("ms", "en", "zh", "ta", "mixed"):
        print(
            lang,
            [
                (
                    k,
                    counts[lang, k, "hit"],
                    counts[lang, k, "total"],
                    counts[lang, k, "false"],
                )
                for k in ("name", "phone", "mykad", "email", "card", "plate", "account")
            ],
            flush=True,
        )
    assert all(
        counts[l, k, "hit"] == 10
        for l, _, _, _ in rows
        for k in ("phone", "mykad", "email", "card")
    )
    print("false name hits", errors, "on", negatives, "lines without names")
    assert errors * 100 <= 3 * negatives
    for lang in ("ms", "en", "zh", "ta"):
        assert counts[lang, "name", "hit"] >= 40 * (
            0.93 if lang in ("ms", "en") else 0.85
        )


def speech():
    for line in Path(__file__).with_name("speech.txt").read_text().splitlines():
        if line.startswith("# "):
            lang = line[2:]
            continue
        parts = line.split("|")
        assert len(parts) in (1, 3)
        expected = (
            None
            if len(parts) == 1
            else (len(parts[0]), len(parts[0]) + len(parts[1]), "name")
        )
        yield lang, "".join(parts), expected


def test_speech():
    rows = list(speech())
    assert len({t for _, t, _ in rows}) == len(rows)
    results = Finder().find([t for _, t, _ in rows])
    counts = Counter()
    for i, ((lang, _, expected), hits) in enumerate(zip(rows, results, strict=True)):
        actual = [(h["start"], h["end"], h["kind"]) for h in hits]
        if expected:
            counts[lang, "names"] += 1
            counts[lang, "right"] += expected in actual
            counts[lang, "extra"] += len(actual) - int(expected in actual)
        else:
            counts[lang, "ordinary"] += 1
            counts[lang, "changed"] += bool(actual)
        if actual != ([expected] if expected else []):
            print(i, lang, expected, actual)
    limits = {"ms": 93, "en": 93, "zh": 90, "ta": 85, "mixed": 85}
    for lang in limits:
        print(
            lang,
            *(
                counts[lang, k]
                for k in ("names", "right", "extra", "ordinary", "changed")
            ),
        )
    for lang, rate in limits.items():
        assert counts[lang, "names"] >= 30 and counts[lang, "ordinary"] >= 40
        assert counts[lang, "right"] * 100 >= rate * counts[lang, "names"]
    assert sum(counts[l, "changed"] for l in limits) * 100 <= 5 * sum(
        counts[l, "ordinary"] for l in limits
    )
