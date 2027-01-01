"""Faults found by the seventh round of the independent audit in the worker, as classes: replaced text in a PDF, the section of a
number format, signs of a choice whose answers are translated, fixed amounts said twice, and occurrences counted twice. The cases
are made by chance (contract section 36). ECHOES_SEED and ECHOES_ROUNDS try others and more."""

from __future__ import annotations

import random

import pytest
from test_audit import read, serious, texts
from test_audit2 import translated
from test_made_documents import extract
from test_round1 import segments_of, web
from test_round5_worker import FORMATS
from test_round6_worker import ROUNDS, SEED, book, codes, drawn, written

from echoes_worker.figures import numbers_differ

# PDF: C-51 ---------------------------------------------------------------------------------------------------------------

WORDS = ["Tidak", "Setuju", "PAID", "VOID", "NO", "OK", "Bersalah", "Ali", "Lulus", "Gagal"]


WAYS = {90: "0 1 -1 0 300 -30", 180: "-1 0 0 -1 380 190", 270: "0 -1 1 0 100 230"}


def turned(content: str, way: int) -> str:
    return f"q {WAYS[way]} cm {content} Q "


def text(words: str, x: float, y: float, size: float, font: int = 1, letters: bool = False) -> str:
    if letters and font == 3:  # each by itself; Courier is 0.6 wide
        return "".join(text(c, x + 0.6 * size * n, y, size, font) for n, c in enumerate(words))
    return f"BT 0 g /F{font} {size:g} Tf {x:.2f} {y:.2f} Td ({words}) Tj ET "


def said(r: random.Random) -> str:
    return r.choice([str(r.randrange(100, 99999)), f"RM{r.randrange(100, 9999)}", f"{r.randrange(1, 99)}.{r.randrange(10, 99)}", r.choice(WORDS)])


def shown(result: dict, hidden: bool) -> str:
    some = [s["text"] for s in result["segments"] if ("hidden_in_file" in (s.get("flags") or [])) == hidden and "Rekod" not in s["text"]]
    return "".join("".join(some).split())


def test_c51_text_that_another_one_took_the_place_of_is_told_apart(tmp_path):
    r, wrong = random.Random(SEED), []
    for n in range(ROUNDS):
        old, new = said(r), said(r)
        while set(old) & set(new) == set(old) or old in new:
            new = said(r)
        size, font = r.choice([8, 9, 11, 12, 16, 24]), r.choice([1, 2, 3, 4])
        other = size * r.choice([1, 1, 1, 0.6, 0.8, 1.3, 1.8])
        x, y = 60, 90
        dx, dy = r.choice([(0, 0), (0, 0), (r.uniform(-0.8, 0.8) * size, r.uniform(-0.25, 0.25) * size)])
        cover = r.choice(["1 g", "1 1 1 rg", "0.9 g"]) + f" {x - 3} {y - 0.35 * size:.2f} {len(old) * size + 6:.2f} {1.5 * size:.2f} re f "
        first = text(old, x, y, size, font, r.random() < 0.3)
        second = text(new, x + dx, y + dy, other, r.choice([font, font, 1, 2, 3, 4]), r.random() < 0.3)
        between = r.choice(["", text("Rekod", 250, 150, 9)])
        way = r.choice([0, 0, 0, 90, 180, 270])
        if way:  # at the edge of the paper
            data = drawn(text("Rekod keputusan", 20, 170, 9) + turned(first + cover + second, way))
        else:
            data = drawn(text("Rekod keputusan", 20, 170, 9) + first + between + cover + second)
        result = extract(tmp_path, data, "pdf")
        if shown(result, False) != new or shown(result, True) != old or "marks_not_decided" not in codes(result) or not result["images"]:
            wrong.append((n, way, old, new, size, other, round(dx, 1), round(dy, 1), first[:90], second[:90], [(s["text"], s.get("flags")) for s in result["segments"]], codes(result)))
    print(f"{ROUNDS} replaced texts, {len(wrong)} wrong")
    assert not wrong, [str(w) for w in wrong[:5]]


def test_text_that_is_drawn_twice_to_look_bold_is_one_text_and_not_named(tmp_path):
    r, wrong = random.Random(SEED), []
    for _ in range(ROUNDS):
        words, size, font = said(r), r.choice([8, 11, 12, 16]), r.choice([1, 2, 3, 4])
        letters, by = r.random() < 0.4, r.uniform(0.005, 0.05) * size
        times = "".join(text(words, 60 + by * k, 90, size, font, letters) for k in range(r.choice([2, 2, 3])))
        below = f"Rekod {said(r)}"
        result = extract(tmp_path, drawn(times + text(below, 60, 90 - size * r.uniform(1.0, 1.4), size, font)), "pdf")
        if result["warnings"] or " ".join(texts(result)) != f"{words} {below}":
            wrong.append((words, size, font, letters, round(by, 2), texts(result), codes(result)))
    print(f"{ROUNDS} bold texts, {len(wrong)} wrong")
    assert not wrong, [str(w) for w in wrong[:5]]


# Excel: C-50, C-53 -------------------------------------------------------------------------------------------------------

PLAIN = [["0", "#,##0.00", '"RM"#,##0', "General", '_-"RM"* #,##0_-', "0.0"], ["-0", "(0)", "-#,##0.00", '\\(0\\)', '-"RM"#,##0', '_("RM"* \\(#,##0.00\\)'],
         ['"-"', '"-"??', '_-* "-"??_-', "??0", "0", "0.00", "-", '_("RM"* "-"??_)']]  # fmt: skip


def section(r: random.Random, which: int, word: str) -> tuple[str, bool]:
    """A part of a format and whether it is a plain one there. Each odd one has a word of its own."""
    if r.random() < 0.5:
        return r.choice(PLAIN[which]), True
    return r.choice([f'"{word} "0', f'0" {word}"', f'"{word}"', f'"{word} "#,##0.00', f'[Red]"{word} "0', f'"{word} "??0', f'* "{word} "0_)']), False


def test_c50_only_the_part_that_excel_uses_is_looked_at(tmp_path):
    r, wrong = random.Random(SEED), []
    for _ in range(0, ROUNDS, 100):
        cases = []
        for n in range(100):
            count = r.choice([1, 2, 3, 3, 4])
            parts = [section(r, which, f"W{which}{r.choice('ABC')}") for which in range(min(count, 3))]
            form = ";".join([p for p, _ in parts] + (["@"] if count == 4 else []))
            value = r.choice([0, 0, r.randrange(1, 9999), -r.randrange(1, 9999), r.randrange(100, 9999) / 100])
            at = 1 if value < 0 and count > 1 else 2 if value == 0 and count > 2 else 0
            cases.append((form, value, at, parts))
        result = extract(tmp_path, book([(form, value, None) for form, value, *_ in cases]), "xlsx")
        cells = {int(s["locator"].rpartition("!A")[2]): s for s in result["segments"]}
        for n, (form, value, at, parts) in enumerate(cases, 1):
            one = cells[n]
            flagged = "compare_with_original" in (one.get("flags") or [])
            stored = [one["text"], *(w["alt"] for w in one.get("words") or [] if w.get("alt"))]
            words = {w for w in one["text"].split() if w.lstrip("-")[:1] == "W"}
            part, plain = parts[at]
            dash = "-" in part and "0" not in part
            good = flagged != plain and len(words) == (not plain) and all(w.lstrip("-") in part for w in words)
            if plain:
                good = good and (one["text"].replace("RM", "").strip() == "-" if dash else abs(float(one["text"].replace("RM", "").replace(",", "").replace(" ", "")) - value) < 0.6)
            else:
                good = good and any(f"{value:g}" == t or t == f"{abs(value):g}" for w in stored for t in w.replace(",", "").split())
            if not good:
                wrong.append((form, value, one["text"], one.get("words"), one.get("flags")))
    print(f"{ROUNDS} formats, {len(wrong)} wrong")
    assert not wrong, wrong[:8]


@pytest.mark.parametrize("form, value, shows, named", [
    ('_("RM"* #,##0.00_);_("RM"* \\(#,##0.00\\);_("RM"* "-"??_);_(@_)', 0, "RM -", False), ('"LULUS "0;[Red](0);"-"??', 0, "-", False), ('"PAID "0;-0;??0', 0, "0", False), ('0;"-"', -500, "-", True), ('0;"-"', -100, "-", True), ('0;-0;"-"', 0, "-", False),
    ('"-"', 500, "-", True), ("0;-0;.", 0, ".", True), ("#,###", 0, "0", True), ('0;"/"', -5, "/", True), ('0;"-"0', -5, "-5", False), ('0;-0;"-"??', 7, "7", False),
])  # fmt: skip
def test_c53_a_bare_dash_is_plain_only_for_zero(api, run, form, value, shows, named):
    result = read(api, run, book([(form, value, None)]), "a.xlsx")
    assert texts(result) == [shows] and ("cells_not_decided" in serious(result)) == named
    if named and shows != str(value):
        assert result["segments"][0]["words"][0]["alt"] == str(value)


# Signs of a choice: C-36 -------------------------------------------------------------------------------------------------

YES = [("Saya setuju", ["I agree", "I do agree"]), ("Saya bersetuju", ["I agree"]), ("Setuju", ["Agree", "Agreed"]), ("Ya", ["Yes"]), ("Benar", ["True", "Correct"]),
       ("Lulus", ["Passed"]), ("Saya hadir", ["I was present"]), ("Saya menerima wang itu", ["I received the money"])]  # fmt: skip
NO = [("Saya tidak setuju", ["I disagree", "I do not agree", "I don't agree"]), ("Saya tidak bersetuju", ["I do not agree"]), ("Tidak setuju", ["Disagree", "Do not agree"]),
      ("Tidak", ["No"]), ("Tidak benar", ["Not true", "False", "Untrue"]), ("Gagal", ["Failed", "Did not pass"]), ("Saya tidak hadir", ["I was absent", "I was not present"]),
      ("Saya tidak menerima wang itu", ["I did not receive the money"])]  # fmt: skip


def test_c36_translated_answers_stay_in_their_order_and_are_not_turned_round(tmp_path):
    r, wrong = random.Random(SEED), []
    for _ in range(ROUNDS):
        n = r.randrange(len(YES))
        pair = [(YES[n][0], r.choice(YES[n][1])), (NO[n][0], r.choice(NO[n][1]))]
        r.shuffle(pair)
        (a, c), (b, d) = pair
        signs = r.choice([("☑", "☐"), ("☐", "☑"), ("☐", "☐")])
        kind = r.choice(["checkbox", "radio"])
        fields = [f"<input type={kind} name=x{k if kind == 'checkbox' else ''}{' checked' if s == '☑' else ''}>" for k, s in enumerate(signs)]
        data = web(f"<p>Keputusan: {fields[0]} {a} {fields[1]} {b}</p>")
        cases = [(f"Decision: {signs[0]} {c} {signs[1]} {d}", True), (f"Decision: {signs[0]} {d} {signs[1]} {c}", False)]
        cases += [(f"Decision: {signs[1]} {d} {signs[0]} {c}", False), (f"Decision: {signs[1]} {c} {signs[0]} {d}", False)] if signs[0] != signs[1] else []
        for line, good in cases:
            if written(tmp_path, data, "a.html", line)[0] != good:
                wrong.append((a, b, line, good))
    print(f"{ROUNDS} choices, {len(wrong)} wrong")
    assert not wrong, wrong[:8]


@pytest.mark.parametrize("line, fits", [("☑ I disagree ☐ I agree", False), ("☑ I do not agree ☐ I agree", False), ("☐ I disagree ☑ I agree", False), ("☑ I agree ☐ I disagree", True)])
@pytest.mark.parametrize("manual", [True, False])
def test_c36_the_audited_answers(api, run, line, fits, manual):
    data = web("<p>Keputusan: <input type=radio name=x checked> Saya setuju <input type=radio name=x> Saya tidak setuju</p>")
    segments = segments_of(api, run, data, "a.html")
    made, result = translated(api, run, data, "a.html", segments=segments, target_language="en",
                              translations=[{"segment_id": segments[0]["id"], "edited": manual, "text": f"Decision: {line}"}])  # fmt: skip
    assert ("corrections_not_written" in serious(result)) == (manual and not fits)
    assert ("ticks_to_compare" in serious(result)) == fits and (not fits or "Compare the ticks" in made.decode())


# Fixed amounts: C-48, C-54, and occurrences: C-52 ------------------------------------------------------------------------


def test_c48_a_fixed_amount_is_not_said_more_often(tmp_path):
    r, wrong = random.Random(SEED), []
    for _ in range(ROUNDS):
        name = r.choice([*FORMATS])
        one = r.choice([f"RM{r.randrange(100, 9999)}", f"{r.randrange(13, 28)}/12/2026", f"{r.randrange(11, 99)}%", str(r.randrange(20, 999))])
        count = r.choice([1, 1, 2, 3])  # with those that are plain text
        data = FORMATS[name](" dan ".join(["Baki", *[one] * (count - 1)]), one)
        for times in range(1, 5):
            joined = r.choice([" and ", ", ", " "]) if times != count else " and "
            line = "Balance " + joined.join([one] * times)
            fits, says = written(tmp_path, data, name, line)
            if (times > count and fits) or (times == count and (not fits or " ".join(says.split()) != line)):
                wrong.append((name, one, count, line, fits, says))
    print(f"{ROUNDS} amounts, {len(wrong)} wrong")
    assert not wrong, wrong[:8]


@pytest.mark.parametrize("name", FORMATS)
@pytest.mark.parametrize("line, fits", [("Balance RM500", True), ("Balance RM 500", True), ("Balance RM5000", False), ("Balance -RM500", False), ("Balance USD500", False), ("Balance 500", False),
                                        ("Balance RM500.50", False), ("Balance RM500 RM500", False)])  # fmt: skip
def test_c54_a_currency_beside_the_field_belongs_to_it(tmp_path, name, line, fits):
    good, says = written(tmp_path, FORMATS[name]("Baki RM", "500"), name, line)
    assert good == fits and (not fits or "".join(says.split()) == "".join(line.split()))


TWICE = [("pukul 12 tengah hari", "noon"), ("pukul 12 tengah malam", "midnight"), ("tengah hari", "12 noon"), ("pukul 12:00 tengah hari", "noon"), ("pukul 8 pagi", "8 am"),
         ("RM500", "RM500"), ("1 rumah", "one house"), ("3 kereta", "three cars"), ("12/12/2026", "December 12, 2026"), ("satu jam", "an hour"), ("1 jam", "1 hour"),
         ("setengah jam", "half an hour"), ("5%", "5%"), ("tengah malam", "12 am")]  # fmt: skip


def test_c52_each_occurrence_answers_for_one(tmp_path):
    r, wrong = random.Random(SEED), []
    who = [("Saya catat", "I noted"), ("dia catat", "he noted"), ("Ali catat", "Ali noted")]
    for _ in range(ROUNDS):
        some = r.choices(TWICE, k=r.choice([1, 1, 2]))
        times = [one for one in some for _ in range(r.choice([1, 2, 3]))][:3]
        source = ", ".join(f"{who[n][0]} {one[0]}" for n, one in enumerate(times))
        good = ", ".join(f"{who[n][1]} {one[1]}" for n, one in enumerate(times))
        gone = r.randrange(len(times))
        bad = ", ".join(f"{who[n][1]}" + (f" {one[1]}" if n != gone else "") for n, one in enumerate(times))
        for a, b, language, differs in ((source, good, "en", False), (good, source, "ms", False), (source, bad, "en", True), (bad, source, "ms", True)):
            if numbers_differ(a, b, language) != differs:
                wrong.append((a, b, differs))
    print(f"{ROUNDS} lines, {len(wrong)} wrong")
    assert not wrong, wrong[:8]
