"""One way to read numbers for all comparisons (audit C-3 and C-4)."""

from __future__ import annotations

import random
from itertools import combinations, permutations

import pytest

from echoes_worker.documents.layer import compare as compare_layer
from echoes_worker.documents.pipeline import _new_only, _told
from echoes_worker.figures import numbers_differ
from echoes_worker.numbers import _CODES
from echoes_worker.speech.compare import mark
from echoes_worker.speech.words import Word, tokens, units

MONEY = ["RM", "MYR", "USD", "S$", "$", "€", "IDR", "Rp", "Rs.", "ringgit", "THB", "₹", "SGD", "₱"]
MINUS = "-\N{MINUS SIGN}\N{EN DASH}\N{HYPHEN}\N{NON-BREAKING HYPHEN}\N{EM DASH}\N{FULLWIDTH HYPHEN-MINUS}\N{SMALL HYPHEN-MINUS}\N{HEAVY MINUS SIGN}"
DIGITS = {name: str.maketrans("0123456789", "".join(chr(start + n) for n in range(10))) for name, start in
          {"arabic": 0x660, "persian": 0x6F0, "tamil": 0xBE6, "hindi": 0x966, "thai": 0xE50, "bengali": 0x9E6, "full": 0xFF10}.items()}


def words(text: str) -> list[Word]:
    return [Word(t, i * 200, i * 200 + 180, "A") for i, t in enumerate(tokens(text))]


def block(text: str) -> list[dict]:
    return [{"text": text, "flags": [], "locator": "page1/p1"}]


def disputed(a: str, b: str) -> tuple[bool, bool]:
    """Whether the comparison of two speech models, and that of a scan with its hidden text, sees a difference."""
    a, b = f"Dia bayar {a} pada hari itu", f"Dia bayar {b} pada hari itu"
    main = words(a)
    mark(main, words(b))
    (first, *more) = compare_layer(block(a), block(b), _told)
    return any(w.differs for w in main), bool(first["flags"] or more)


SUMS = ["5", "50", "500", "5000", "0.5", "0.05", "5.05", "50.5", "1234.5", "12345", "1234567.89", "-5", "-500", "-0.5", "-1234.5",
        "500.05", "1.234", "1:23", "12:03", "1/2", "11/2", "1 1/2", "5%", "5‰", "5-6", "(500)", "500-", "<500", ">500", "≠500",
        "±500", "~500", "+500", "500+", "5^2", "52", "1÷2", "12", "5*6", "56", "5′", "5°", "√5", "≤500", "5=6"]


@pytest.mark.parametrize("money", ["", "RM", "RM ", "MYR", "USD ", "€", "ringgit "])
def test_c4_every_pair_of_different_amounts_differs(money):
    one = {"-500", "500-"} | ({"(500)"} if money else set())  # ways to write one amount
    for a, b in permutations(SUMS, 2):
        if {a, b} <= one:
            assert disputed(money + a, money + b)[0] is False, (money, a, b)
            continue
        assert disputed(money + a, money + b) == (True, True), (money, a, b)


@pytest.mark.parametrize("code", sorted({*_CODES} - {"rm"}) + MONEY)
def test_c4_a_sign_behind_any_currency_counts(code):
    for name in (code, code.upper()):
        for minus in MINUS:
            assert disputed(f"{name}{minus}500", f"{name}500") == (True, True), (name, minus)
        rupees = name.lower() in ("rs", "rp")  # written with a dot: Rs.50
        assert disputed(f"{name}.50", f"{name}50")[0] is not rupees, name
        assert disputed(f"{name} -500", f"{name} 500") == (True, True), name


@pytest.mark.parametrize("name", ["ரூபாய்", "ரிங்கிட்", "马币", "ريال", "руб"])
def test_c4_names_of_money_in_other_scripts(name):
    assert disputed(f"{name}-500", f"{name}500") == (True, True)
    assert units(f"-500 {name}") != units(f"500 {name}")


def styles(sign: str, whole: int, part: str) -> list[str]:
    """One amount as people write it."""
    plain, comma = str(whole), f"{whole:,}"
    numbers = [plain, comma, comma.replace(",", "'"), comma.replace(",", "’")]
    numbers = [n + (f".{part}" if part else "") for n in numbers]
    if part and whole >= 1000:
        numbers += [f"{comma.replace(',', '.')},{part}", f"{plain},{part}"]
    if not part:
        numbers += [f"{n}.00" for n in numbers[:2]] + ([f"{comma.replace(',', '.')},00", f"{plain},00"] if whole >= 1000 else [])
    if whole >= 100_000:
        head, last = plain[:-3], plain[-3:]
        pairs = [head[max(0, n - 2) : n] for n in range(len(head), 0, -2)][::-1]
        numbers.append(",".join([*pairs, last]) + (f".{part}" if part else ""))
    numbers += [n.translate(table) for table in DIGITS.values() for n in numbers[:1]]
    numbers += [numbers[1].translate(DIGITS["arabic"]).replace(",", "٬").replace(".", "٫")]
    out = [f"{money}{sign}{n}" for n in numbers for money in ("RM", "RM ")]
    if sign:
        out += [f"{one}RM{numbers[0]}" for one in MINUS] + [f"{one} RM {numbers[1]}" for one in "-–"] + [f"RM{one}{numbers[1]}" for one in MINUS]
    return list(dict.fromkeys(out))


AMOUNTS = [("", 5, ""), ("", 500, ""), ("", 5000, ""), ("", 8000, "50"), ("", 1000, "05"), ("-", 500, ""), ("-", 5000, "25"),
           ("", 123456, "78"), ("", 1234567, ""), ("-", 100000, "")]


@pytest.mark.parametrize("amount", AMOUNTS, ids=str)
def test_c4_the_same_amount_in_other_styles_is_the_same(amount):
    first, *others = styles(*amount)
    for other in others:
        assert disputed(first, other) == (False, False) and disputed(other, first) == (False, False), (first, other)


def test_c4_no_style_hides_another_amount():
    for one, two in combinations(AMOUNTS, 2):
        for a in styles(*one)[::3]:
            for b in styles(*two)[::5]:
                assert disputed(a, b) == (True, True), (a, b)


@pytest.mark.parametrize("a, b", [
    ("MYR-500", "MYR500"), ("USD-50", "USD50"), ("MYR.50", "MYR50"), ("≠500", "500"), ("1÷2", "12"), ("١٫٢", "١٢"), ("5%", "5"), ("12:03", "1203"),
    ("1 / 2", "1 2"), ("1 : 2", "1 2"), ("1: 2", "1 2"), ("−500", "500"), ("1.25", "125"), ("1:2", "12"), ("₹-500", "₹500"), ("5°C", "5C"),
    ("5′6″", "56"), ("1½", "11/2"), ("5²", "52"), ("10⁻³", "10-3"), ("5–6", "56"), ("5‐6", "56"), ("1 2", "12"), ("5①", "51"), ("12 345", "12345"),
    ("1.000", "1,000"), ("8.5", "85"), ("USD (50)", "USD 50"), ("RM(500)", "RM500"), ("—RM500", "RM500"), ("RM—500", "RM500"), ("0.50", ".05"),
])  # fmt: skip
def test_c4_what_the_audit_tried(a, b):
    assert disputed(a, b) == (True, True) and disputed(b, a) == (True, True)


@pytest.mark.parametrize("a, b", [
    ("1,000", "1000"), ("1.000,00", "1000,00"), ("1.5m²", "1.5m2"), ("5 %", "5%"), ("COVID-19", "COVID19"),
    ("500/-", "500"), ("| 500 |", "500"), (".50", "0.50"), ("5 ringgit.", "5 ringgit"), ("50\N{ZERO WIDTH SPACE}0", "500"),
])  # fmt: skip
def test_c4_what_is_only_style(a, b):
    assert disputed(a, b) == (False, False) and disputed(b, a) == (False, False)


@pytest.mark.parametrize("text", ["付１，０００令吉", "－ＲＭ５００", "bayar －RM500", "他付了５００元。", "（５００）元", "第５．５页：１０：３０", "ห้า ๕๐๐ บาท", "「好」 「不」"])
def test_c4_words_put_together_again_are_the_text(text):
    assert "".join(tokens(text)) == "".join(text.split()) and all(tokens(text))


def test_c4_a_wide_number_is_one_word():
    assert "５００" in tokens("他付了５００元") and "１０：３０" in tokens("在１０：３０ 来")
    assert disputed("－ＲＭ５００", "RM500") == (True, True) and disputed("ＲＭ－５００", "RM-500") == (False, False)


# Round 2: the rules in numbers.py, with pairs that are made and not chosen ---------------------------------------------


def ways(minus: bool, value: str, money: str, side: str) -> list[str]:
    """All ways to write one amount for which the rules say that they are the same."""
    whole, _, part = value.partition(".")
    comma = f"{int(whole):,}"
    numbers = [value, comma + (f".{part}" if part else ""), f"{comma.replace(',', chr(39))}" + (f".{part}" if part else "")]
    if money:
        numbers.append(comma.replace(",", " ") + (f".{part}" if part else ""))
    if len(whole) > 3:
        numbers.append(f"{comma.replace(',', '.')},{part or '00'}")
        if whole.endswith("000") and not part:
            numbers.append(f"{whole[:-3]} ribu")
    if not part:
        numbers.append(value + ".00")
    elif len(part) == 1 and money:
        numbers += [f"{n}0" for n in numbers[:3]]
    names = {"": [""], "rm": ["RM", "MYR", "ringgit"], "usd": ["USD", "US$"]}[money]
    out = []
    for number in numbers:
        for name in names:
            front = [f"{name}{number}", f"{name} {number}"] if name not in ("", "ringgit") else []
            behind = [f"{number} {name}"] + ([f"{number}{name}"] if name and "ribu" not in number else []) if name else [number]
            if minus:
                out += [f"-{a}" for a in front + behind] + [f"- {a}" for a in front] + [f"{a}-" for a in front + behind if a[-1] != "u"]
                if name:
                    out += [f"({a})" for a in front + behind] + [f"{number}- {name}"] * ("ribu" not in number)
                    out += [f"{name}-{number}", f"{name} -{number}", f"{name}({number})"] * (name != "ringgit")
            else:
                out += front + behind
                if name and "ribu" not in number and "," not in number[-3:]:
                    out += [f"{a}/-" for a in front] + [f"{a}.-" for a in front]
    if side:
        words = {"cr": ["CR", "Cr", "KT"], "dr": ["DR", "Dr.", "DT"]}[side]
        out = [f"{a} {w}" for a in out for w in words] + [f"{w} {a}" for a in out for w in words]
    return list(dict.fromkeys(out))


VALUES = ["5", "50", "500", "5000", "50000", "0.5", "0.05", "5.05", "5.5", "50.5", "500.5", "500.05", "5000.25", "1234567", "1234567.8"]
MEANINGS = [(m, v, c, s) for m in (False, True) for v in VALUES for c in ("", "rm", "usd") for s in ("", "cr", "dr")]


def test_c17_every_style_of_a_meaning_is_the_same_and_no_two_meanings_are():
    known: dict[str, tuple] = {}
    for meaning in MEANINGS:
        read = {_told(way): way for way in ways(*meaning)}
        assert len(read) == 1, (meaning, read)
        for told in read:
            assert told not in known, (meaning, known[told])
            known[told] = meaning


def seen(a: str, b: str) -> tuple[bool, bool, bool]:
    """Whether two speech models, a picture and typed text, and a source and its translation differ."""
    a, b = f"Baki yang ada hari ini {a} sahaja", f"Baki yang ada hari ini {b} sahaja"
    main = words(a)
    mark(main, words(b))
    return any(w.differs or w.alone for w in main), bool(_new_only(block(a), [b])), numbers_differ(a, b)


def test_c17_all_comparisons_go_by_it():
    chance = random.Random(17)
    for meaning in MEANINGS:
        first, second = chance.choices(ways(*meaning), k=2)
        assert seen(first, second) == (False, False, False), (first, second)
        other = chance.choice([m for m in MEANINGS if m != meaning])
        third = chance.choice(ways(*other))
        said = (True, True, len(meaning[1] + other[1]) > 2 or meaning[2] + other[2] != "")
        assert seen(first, third) == said, (first, third)


@pytest.mark.parametrize("same", [
    ["10%", "10 %", "10 peratus", "10 per cent", "10.0 percent"], ["50 kg", "50kg", "50 kilogram", "50.0 kg"], ["2.5 km", "2.50 kilometer"],
    ["5/3/2024", "05/03/2024", "5-3-2024", "05.03.2024"], ["pukul 10.30 pagi", "pukul 10:30 pagi"], ["10:30-11:30", "10:30 - 11:30"],
    ["012-345 6789", "0123456789", "+60 12-345 6789", "(012) 345 6789", "+6012-3456789"], ["03-1234 5678", "0312345678"],
    ["880101-14-5566", "880101145566", "880101 14 5566"], ["1234-5678-9012-3456", "1234 5678 9012 3456"],
    ["RM500 - RM600", "RM500-RM600", "RM500 – RM600", "500 MYR - 600 MYR"], ["500-600", "500 - 600"], ["RM5 juta", "RM5,000,000", "5 million ringgit"],
    ["RM500.00+", "+RM500.00"], ["RM500 RM600", "500 MYR 600 MYR"], ["DR 500.00 CR 600.00", "500.00 DR 600.00 CR"],
], ids=lambda same: same[0])  # fmt: skip
def test_c17_other_numbers_in_other_styles(same):
    for a, b in permutations(same, 2):
        assert seen(a, b) == (False, False, False), (a, b)


ALL_DIFFER = [
    "10%", "10", "1.0", "-10%", "10 kg", "10 g", "10 km", "RM10", "10/10/2024", "10/11/2024", "11/10/2024", "2024-10-11", "10:30", "10:03", "1030", "10.30",
    "012-345 6789", "012-345 6798", "880101-14-5566", "880101-14-5567", "5.10", "5.1", "RM5.10", "RM5 RM10", "RM510", "RM5.100", "RM5,100", "10-30",
    "10 - 30%", "RM10 - RM30", "RM10 RM30", "RM10 RM10", "RM10 RM10 RM10", "RM10 -RM10", "< RM10", "RM10+", "5 RM10", "10 RM5", "RM5 juta", "RM5 ribu",
    "(10)", "(RM10)", "RM10 CR", "RM10 DR", "$10", "USD10", "SGD10",
]  # fmt: skip


def test_c17_what_means_something_else_always_differs():
    for a, b in combinations(ALL_DIFFER, 2):
        assert seen(a, b)[:2] == (True, True), (a, b)
        assert _told(a) != _told(b)


@pytest.mark.parametrize("a, b", [
    ("Tajuk 5 orang", "Tajuk 5"), ("bayar RM500 - tunai", "bayar RM500, tunai"), ("Lampiran-5", "Lampiran 5"), ("- 012-345 6789", "012-345 6789"),
    ("- 5/3/2024", "5/3/2024"), ("RM500.", "RM500"), ("(5 kg)", "5 kg"), ("500 kes", "500 kes."), ("Rs. 500", "Rs 500"),
])  # fmt: skip
def test_c17_what_is_no_sign_is_none(a, b):
    assert numbers_differ(a, b) is False and (_told(a) == _told(b) or "orang" in a)


SAME_IN_A_TRANSLATION = [
    ("Bayar RM10.50", "Pay RM10.5"), ("12/10/2024", "12 October 2024"), ("12/10/2024", "October 12, 2024"), ("5/3/2024", "5 மார்ச் 2024"),
    ("2.30 petang", "2:30 pm"), ("pukul 10 pagi", "at 10:00 am"), ("pukul 14:30", "2.30 pm"), ("50 kg beras", "50 kilograms of rice"),
    ("RM5 juta", "RM5 million"), ("RM500 hingga RM600", "RM500 to 600"), ("500-600 orang", "500 to 600 people"), ("RM500", "500 ரிங்கிட்"),
    ("RM500", "500令吉"), ("RM50,000", "5万令吉"), ("30 minit", "30 minutes"), ("berumur 30 tahun", "aged 30"), ("RM500 DR", "RM500 debit"),
    ("30 haribulan Jun", "30 June"), ("RM500 dan 12 orang", "12 people and RM500"), ("RM500", "५०० रिंगित"),
    ("20%", "20 சதவீதம்"), ("20%", "百分之20"), ("3 hari 2 malam", "3 days 2 nights"), ("Seksyen 420", "Section 420"), ("2.5 km", "2.5 கிலோமீட்டர்"),
    ("012-345 6789", "+60 12-345 6789"), ("12 Mac", "March 12"), ("$500", "500 dollars"), ("saya boleh datang 12 orang", "12 may come"),
]  # fmt: skip


@pytest.mark.parametrize("source, translated", SAME_IN_A_TRANSLATION)
def test_c17_a_good_translation_is_not_suspected(source, translated):
    assert not numbers_differ(source, translated) and not numbers_differ(translated, source)


@pytest.mark.parametrize("source, translated", [
    ("RM10.05", "RM10.5"), ("RM50 dan RM50", "RM50"), ("RM50", "RM50 and RM50"), ("10%", "10"), ("50 kg", "50 g"), ("50 kg", "50"), ("RM500", "USD500"),
    ("RM500", "500"), ("RM500", "RM500-"), ("(RM500)", "RM500"), ("RM500 CR", "RM500 DR"), ("RM500 CR", "RM500"), ("12/10/2024", "10/12/2024"),
    ("5/3/2024", "5 April 2024"), ("5/3/2024", "6 March 2024"), ("12/3/2024", "13 March 2024"), ("12/3/2024", "12 March 2023"), ("2.30 petang", "2.30 am"),
    ("2.30 petang", "3.30 pm"), ("30 minit", "30 hours"), ("30 hari", "30 months"), ("RM5 juta", "RM5 billion"), ("012-345 6789", "012-345 6798"),
    ("RM500 hingga RM600", "RM500 to 700"), ("<50", "50"), ("-5°C", "5°C"), ("RM5", "RM6"), ("5%", "6%"), ("RM1,500", "RM1.500"),
])  # fmt: skip
def test_c17_a_translation_with_another_number_is(source, translated):
    assert numbers_differ(source, translated) and numbers_differ(translated, source)


def test_c17_some_languages_write_a_comma_for_the_point():
    assert not numbers_differ("RM1,500.50 dan 10.5 kg", "RM1.500,50 dan 10,5 kg", "id") and not numbers_differ("RM1,500", "RM1.500", "id")
    assert numbers_differ("RM1,500", "RM1.500", "ms") and numbers_differ("RM1,500", "RM1.500")


# False alarms: ordinary papers ---------------------------------------------------------------------------------------

PAPERS = {
"bank": [("PENYATA AKAUN Tempoh 01/12/2026 - 31/12/2026","PENYATA AKAUN Tempoh 01/12/2026 – 31/12/2026"),
 ("No. Akaun: 5642-1234-5678","No. Akaun: 5642-1234-5678"),("Baki Dibawa Ke Hadapan 12,345.60","Baki Dibawa Ke Hadapan 12345.60"),
 ("03/12 PEMBAYARAN INSTANT TRANSFER 250.00- 12,095.60","03/12 PEMBAYARAN INSTANT TRANSFER -250.00 12,095.60"),
 ("05/12 GAJI SYARIKAT ABC SDN BHD 4,800.00+ 16,895.60","05/12 GAJI SYARIKAT ABC SDN BHD +4,800.00 16,895.60"),
 ("07/12 CAJ PERKHIDMATAN 0.53- 16,895.07","07/12 CAJ PERKHIDMATAN -0.53 16,895.07"),
 ("Baki Akhir RM 16,895.07 CR","Baki Akhir RM16,895.07 CR"),("Muka surat 1 / 3","Muka surat 1/3")],
"payslip": [("Nama: Siti binti Ali No. KP: 900101-14-5678","Nama: Siti binti Ali No. KP: 900101-14-5678"),("Gaji Pokok RM 4,500.00","Gaji Pokok RM4,500"),
 ("KWSP (11%) RM 495.00-","KWSP (11 %) -RM495.00"),("PERKESO RM 19.75","PERKESO RM19.75"),("Kerja Lebih Masa 12.5 jam x RM 21.63","Kerja Lebih Masa 12.5 jam x RM21.63"),
 ("Gaji Bersih RM 4,255.63","GAJI BERSIH RM4,255.63")],
"invoice": [("INVOIS No: INV-2026/0045","INVOIS No: INV-2026/0045"),("Tarikh: 5 Disember 2026","Tarikh: 5 Disember 2026"),("1. Kertas A4 80 gsm 10 rim @ RM 12.90 RM 129.00","1. Kertas A4 80gsm 10 rim @ RM12.90 RM129.00"),
 ("2) Dakwat pencetak 2 unit RM 89.50 RM 179.00","2) Dakwat pencetak 2 unit RM89.50 RM179"),("SST 8% RM 24.64","SST 8% RM24.64"),("Jumlah RM 332.64","Jumlah RM332.64"),("Tel: 03-2284 5678 Faks: 03-2284 5679","Tel: 03-2284 5678 Faks: 03-2284 5679")],
"letter": [("Ruj. Kami: SC/2026/12-04(3)","Ruj. Kami: SC/2026/12-04(3)"),("Mesyuarat pada 14.12.2026 jam 2.30 petang di Tingkat 3, Bilik 3-2","Mesyuarat pada 14.12.2026 jam 2.30 petang di Tingkat 3, Bilik 3-2"),
 ("50490 Kuala Lumpur","50490 Kuala Lumpur"),("Sebanyak RM1.2 juta telah dibayar - lihat Lampiran A-1","Sebanyak RM 1.2 juta telah dibayar – lihat Lampiran A-1")],
"police": [("No. Repot: TRAVERS/012345/26","No. Repot: TRAVERS/012345/26"),("Pada 01/12/2026 jam lebih kurang 2230 hrs","Pada 01/12/2026 jam lebih kurang 2230 hrs"),("kereta WXY 1234 jenis Proton","kereta WXY 1234 jenis Proton"),("Kerugian anggaran RM3,000.00/-","Kerugian anggaran RM 3,000/-"),("Tel bimbit 012-345 6789","Tel bimbit 012-345 6789")],
"whatsapp": [("[01/12/2026, 10:15:32 PG] Ali: saya dah transfer rm500","[01/12/2026, 10:15:32 PG] Ali: saya dah transfer RM500"),("[01/12/2026, 10:16:02 PG] Siti: ok 👍 baki lagi RM1,500","[01/12/2026, 10:16:02 PG] Siti: ok 👍 baki lagi RM1500"),("Ali: jumpa 5-6 petang nanti","Ali: jumpa 5–6 petang nanti")],
"table": [("Bil Perkara Kuantiti Harga Jumlah","Bil Perkara Kuantiti Harga Jumlah"),("1 Pen 10 1.50 15.00","1 Pen 10 1.50 15.00"),("2 Buku 5 3.20 16.00","2 Buku 5 3.20 16.00"),("Jumlah 31.00","Jumlah 31.00")],
}


@pytest.mark.parametrize("name", PAPERS)
def test_ordinary_papers_raise_no_doubt(name):
    rows = PAPERS[name]
    one, other = ([block(row[side])[0] | {"locator": f"p{n}"} for n, row in enumerate(rows)] for side in (0, 1))
    for left, right in ((one, other), (other, one), (one, one)):
        out = compare_layer([dict(s) for s in left], [dict(s) for s in right], _told)
        assert [s["text"] for s in out] == [s["text"] for s in left] and not any(s["flags"] for s in out)
        assert _new_only([dict(s) for s in left], [s["text"] for s in right]) == []
    for a, b in rows:
        assert mark(words(a), words(b)) == 0 and not numbers_differ(a, b, "ms"), a


ORDINARY = [
("Tempoh 01/12/2026 - 31/12/2026","Period 1 December 2026 to 31 December 2026","en"),("Baki Akhir RM 16,895.07 CR","Closing balance RM16,895.07 CR","en"),
("KWSP (11%) RM 495.00-","EPF (11%) -RM495.00","en"),("Mesyuarat pada 14.12.2026 jam 2.30 petang di Tingkat 3","Meeting on 14 December 2026 at 2.30 p.m. on Level 3","en"),
("Mesyuarat jam 2.30 petang","Meeting at 14:30","en"),("jam lebih kurang 2230 hrs","at about 10.30 pm","en"),("Sebanyak RM1.2 juta","A total of RM1.2 million","en"),("RM1.2 juta","RM1,200,000","en"),
("No. KP: 900101-14-5678","IC No.: 900101-14-5678","en"),("Kerugian RM3,000.00/-","Loss of RM3,000.00","en"),("pada 3hb Mac 2026","on 3 March 2026","en"),("dua orang lelaki","2 men","en"),("The 2nd floor","Tingkat 2","ms"),
("Ali jumpa 5-6 petang","Ali will meet between 5 and 6 pm","en"),("Gaji 12.5 jam","12.5 hours","en"),("He paid RM500 twice","Dia membayar RM500 sebanyak dua kali","ms"),("separuh daripada RM500","half of RM500","en"),("He paid RM500 on 1/2/2026","அவர் 1 பிப்ரவரி 2026 அன்று RM500 செலுத்தினார்","ta"),
("Dia bayar RM500","他付了500令吉","zh"),("First, he paid","Pertama, dia membayar","ms"),("1. Kertas A4 80 gsm 10 rim @ RM 12.90","1. A4 paper 80 gsm 10 reams @ RM12.90","en"),("Seksyen 420 Kanun Keseksaan","Section 420 of the Penal Code","en"),("umur 34 tahun","34 years old","en"),
    ("tengah malam", "at 12 midnight", "en"), ("12 tengah malam", "midnight", "en"), ("pukul 0830 hingga 1000", "from 8.30 to 10.00 am", "en"),
    ("at 0030 hrs", "pukul 12.30 pagi", "ms"), ("1230 hours of overtime", "1230 jam kerja lebih masa", "ms"),
    ("1200 jam kerja", "1,200 hours of work", "en"), ("jam 2230", "at 10:30 pm", "en"),
]


@pytest.mark.parametrize("source, translated, language", ORDINARY)
def test_ordinary_translations_raise_no_doubt(source, translated, language):
    assert not numbers_differ(source, translated, language)


@pytest.mark.parametrize("source, translated", [
    ("2230 hrs", "9.30 pm"), ("at 00:30", "pukul 12:30 tengah hari"), ("12 tengah malam", "12 noon"), ("12 tengah malam", "at 11 midnight"),
    ("jam 2230", "at 10:30 am"), ("Baki 1234.50", "Balance 1,234.05"),
])  # fmt: skip
def test_c17_times_that_are_not_the_same(source, translated):
    assert numbers_differ(source, translated)
