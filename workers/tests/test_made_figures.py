"""The comparison of figures, tried on lines that a generator makes. A line in Malay is written once more in English, in any of the
ways that are permitted (contract section 36): no hint is expected. Then exactly one thing in it is changed, or one word that belongs
to a figure is left out: a hint is expected. The seed is fixed, so the same lines come every time. ECHOES_SEED and ECHOES_PAIRS try others."""

from __future__ import annotations

import os
import random
from dataclasses import dataclass

import pytest

from echoes_worker.figures import numbers_differ

SEED, PAIRS = int(os.environ.get("ECHOES_SEED", "20261227")), int(os.environ.get("ECHOES_PAIRS", "3000"))
MONTHS = [("Januari", "January", "Jan"), ("Februari", "February", "Feb"), ("Mac", "March", "Mar"), ("April", "April", "Apr"), ("Mei", "May", "May"),
          ("Jun", "June", "Jun"), ("Julai", "July", "Jul"), ("Ogos", "August", "Aug"), ("September", "September", "Sep"),
          ("Oktober", "October", "Oct"), ("November", "November", "Nov"), ("Disember", "December", "Dec")]  # fmt: skip
WORDS = [("Dia bayar", "He paid"), ("Baki akaun", "The balance is"), ("Saksi nampak", "The witness saw"), ("Menurut rekod", "According to the record"),
         ("Laporan menyatakan", "The report says"), ("Kemudian", "Then"), ("Pegawai catat", "The officer noted"), ("Resit tunjuk", "The receipt shows")]  # fmt: skip


@dataclass(frozen=True)
class Part:
    """Something with a figure in it: what it says, and how it can be written."""

    kind: str
    said: tuple

    def write(self, r: random.Random, malay: bool) -> str:
        return globals()[f"_{self.kind}"](r, malay, *self.said)


def _digits(r: random.Random, sen: int, money: bool = True) -> str:
    whole, part = divmod(sen, 100)
    text = f"{whole:,}" if r.random() < 0.7 else str(whole)
    if part:
        return f"{text}.{part // 10}" if not part % 10 and r.random() < 0.3 else f"{text}.{part:02}"
    return text + (".00" if r.random() < 0.5 else "")


def _money(r, malay, sen, code="rm") -> str:
    names = {"rm": (["RM{}", "RM {}", "MYR {}", "MYR{}"], "{} ringgit"), "usd": (["USD{}", "USD {}", "US${}"], "{} USD"),
             "sgd": (["SGD {}", "S${}"], "{} SGD")}[code]  # fmt: skip
    return r.choice([*names[0] * 2, names[1]]).format(_digits(r, sen))


def _minus(r, malay, sen) -> str:
    text = _digits(r, sen)
    return r.choice(["-RM{}", "RM-{}", "RM{}-", "(RM{})", "\N{MINUS SIGN}RM{}"]).format(text)


def _side(r, malay, sen, side) -> str:
    words = {"cr": ["CR", "(CR)", "Kt", "(kredit)" if malay else "(credit)"], "dr": ["DR", "(DR)", "Dt", "(debit)"]}[side]
    return f"{r.choice(['RM{}', 'RM {}']).format(_digits(r, sen))} {r.choice(words)}"


def _date(r, malay, day, month, year) -> str:
    ms, en, short = MONTHS[month - 1]
    number = [f"{day}/{month}/{year}", f"{day:02}/{month:02}/{year}", f"{day:02}-{month:02}-{year}", f"{day:02}.{month:02}.{year}", f"{year}-{month:02}-{day:02}"]
    words = [f"{day} {ms} {year}", f"{day}hb {ms} {year}", f"{day} haribulan {ms} {year}"] if malay else [
        f"{day} {en} {year}", f"{en} {day}, {year}", f"{day} {short} {year}", f"{day}th of {en} {year}"]  # fmt: skip
    return r.choice(number + words * 2)


def _day(r, malay, day, month) -> str:
    ms, en, _ = MONTHS[month - 1]
    return r.choice([f"{day} {ms}", f"{day}hb {ms}"] if malay else [f"{day} {en}", f"{en} {day}"])


def _month(r, malay, month, year) -> str:
    ms, en, _ = MONTHS[month - 1]
    return f"{ms if malay else en} {year}"


def _time(r, malay, hour, minute) -> str:
    """Always with something that says which half of the day it is."""
    twelve, half = (hour - 1) % 12 + 1, "pagi" if hour < 12 else "tengah hari" if hour == 12 else "petang" if hour < 19 else "malam"
    said = [f"pukul {twelve}.{minute:02} {half}", f"jam {twelve}:{minute:02} {half}", f"jam {hour:02}{minute:02}"] if malay else [
        f"{twelve}:{minute:02} {'am' if hour < 12 else 'pm'}", f"{twelve}.{minute:02} {'a.m.' if hour < 12 else 'p.m.'}", f"{hour:02}{minute:02} hrs"]  # fmt: skip
    if not minute:
        said += [f"pukul {twelve} {half}"] if malay else [f"{twelve} {'am' if hour < 12 else 'pm'}"]
    return r.choice([*said, f"{hour:02}:{minute:02}"])


def _exact(r, malay, hour, minute, second) -> str:
    return f"{hour:02}:{minute:02}:{second:02}"


def _measure(r, malay, tenths, unit) -> str:
    names = {"kg": (["kg", "kilogram"], ["kg", "kilograms"]), "g": (["g", "gram"], ["g", "grams"]), "km": (["km", "kilometer"], ["km", "kilometres"]),
             "%": (["%", " peratus"], ["%", " per cent", " percent"]), "l": (["liter"], ["litres", "liters"])}[unit][not malay]  # fmt: skip
    whole, part = divmod(tenths, 10)
    name = r.choice(names)
    return f"{whole}{f'.{part}' if part else ''}" + (name if name[0] in " %" else f" {name}")


def _span(r, malay, count, unit) -> str:
    names = {"minute": "minit minutes", "hour": "jam hours", "day": "hari days", "week": "minggu weeks", "month": "bulan months", "year": "tahun years"}
    return f"{count} {names[unit].split()[not malay]}"


def _between(r, malay, low, high, code) -> str:
    a, b = _digits(r, low), _digits(r, high)
    name = {"rm": "RM", "usd": "USD"}[code]
    return r.choice([f"{name}{a} {'hingga' if malay else 'to'} {name}{b}", f"{name}{a} - {name}{b}", f"{name}{a}-{name}{b}",
                     f"{name}{a} {'hingga' if malay else 'to'} {b}"])  # fmt: skip


def _mixed(r, malay, low, unit, high, other) -> str:
    return f"{low} {unit} {r.choice(['hingga' if malay else 'to', '-'])} {high} {other}"


def _sum(r, malay, a, op, b) -> str:
    return r.choice([f"RM{_digits(r, a)} {op} RM{_digits(r, b)}", f"RM{_digits(r, a)}{op}RM{_digits(r, b)}"])


def _part(r, malay, a, b) -> str:
    return r.choice([f"{a}/{b}", f"{a} / {b}", f"{a} {'daripada' if malay else 'out of'} {b}"])


def _limit(r, malay, sign, sen) -> str:
    words = {"<": ("kurang daripada", "less than"), ">": ("lebih daripada", "more than"), "\N{LESS-THAN OR EQUAL TO}": ("tidak lebih daripada", "not more than"),
             "\N{GREATER-THAN OR EQUAL TO}": ("sekurang-kurangnya", "at least")}[sign]  # fmt: skip
    return f"{r.choice([sign, words[not malay] + ' '])}RM{_digits(r, sen)}"


def _count(r, malay, count) -> str:
    return f"{count:,}" if r.random() < 0.3 else str(count)


SMALL = [("dua", "two"), ("tiga", "three"), ("empat", "four"), ("lima", "five"), ("enam", "six"), ("tujuh", "seven"), ("lapan", "eight"), ("sembilan", "nine")]
TEENS = ["ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"]
TENS = ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"]


def in_words(n: int, malay: bool) -> str:
    """5 to 99,999, without a one that stands alone."""
    if n >= 1000:
        big = "seribu" if n < 2000 and malay else f"{in_words(n // 1000, malay)} {'ribu' if malay else 'thousand'}"
        return f"{big} {in_words(n % 1000, malay)}" if n % 1000 else big
    if n >= 100:
        big = "seratus" if n < 200 and malay else f"{in_words(n // 100, malay)} {'ratus' if malay else 'hundred'}"
        return f"{big} {'' if malay else 'and '}{in_words(n % 100, malay)}" if n % 100 else big
    if n < 10:
        return ("satu", "one")[not malay] if n == 1 else SMALL[n - 2][not malay]
    if not malay:
        return TEENS[n - 10] if n < 20 else TENS[n // 10 - 2] + (f"-{in_words(n % 10, False)}" if n % 10 else "")
    if n < 20:
        return ("sepuluh", "sebelas")[n - 10] if n < 12 else f"{in_words(n - 10, True)} belas"
    return f"{in_words(n // 10, True)} puluh" + (f" {in_words(n % 10, True)}" if n % 10 else "")


def _few(r, malay, count) -> str:
    dozen = [f"{in_words(count // 12, malay)} dozen" if count > 12 else ("sedozen", "a dozen")[not malay]] if not count % 12 else []
    return r.choice([str(count), in_words(count, malay), in_words(count, malay), *dozen])


NAMES = {
    "weekday": ["Isnin Monday", "Selasa Tuesday", "Rabu Wednesday", "Khamis Thursday", "Jumaat Friday", "Sabtu Saturday", "Ahad Sunday"],
    "part": ["pagi morning", "petang afternoon", "malam night", "tengah_malam midnight", "tengah_hari noon"],
    "month": ["Januari January", "Februari February", "April April", "Jun June", "Julai July", "Ogos August", "Disember December"],
    "place": ["ketiga third", "keempat fourth", "kelima fifth", "keenam sixth", "kesepuluh tenth"],
}  # fmt: skip


def _name(r, malay, group, n) -> str:
    return NAMES[group][n].split()[not malay].replace("_", " ")


def _half(r, malay, count, unit) -> str:
    name = {"hour": "jam hours", "day": "hari days", "month": "bulan months"}[unit].split()[not malay]
    said = in_words(count, malay)
    return r.choice([f"{said} {name} setengah" if malay else f"{said} and a half {name}", f"{count}.5 {name}"])


def _piece(r, malay, unit) -> str:
    """Half of one thing, and nothing else."""
    ms, en = {"hour": ("jam", "an hour"), "day": ("hari", "a day"), "week": ("minggu", "a week"), "month": ("bulan", "a month"), "year": ("tahun", "a year")}[unit]
    said = [f"{r.choice(['setengah', 'separuh'])} {ms}" if malay else f"half {en}"]
    return r.choice([*said, *said, f"30 {'minit' if malay else 'minutes'}"] if unit == "hour" else said)


def _sides(r, malay, a, one, b, other) -> str:
    """Two amounts, each with its own word before it."""
    words = {"cr": ("kredit", "credit"), "dr": ("debit", "debit")}
    return f"{words[one][not malay]} RM{_digits(r, a)} {'dan' if malay else 'and'} {words[other][not malay]} RM{_digits(r, b)}"


def _bare(r, malay, ms, en) -> str:
    """What is left when something is left out."""
    return ms if malay else en


def _phone(r, malay, digits) -> str:
    """With a word that says what it is. Without one, "Baki akaun" ahead of it makes an account of it."""
    name = r.choice(["telefon", "nombor telefon", "Tel."]) if malay else r.choice(["phone", "phone number", "Tel."])
    number = [f"0{digits[:2]}-{digits[2:5]} {digits[5:]}", f"0{digits}", f"60{digits}", f"+60{digits[:2]}-{digits[2:]}", f"+60 {digits[:2]}-{digits[2:5]} {digits[5:]}"]
    return f"{name} {r.choice(number)}"


def _labelled(r, malay, digits, label) -> str:
    """A long number of something else. Only a telephone may lose its 60."""
    names = {"account": "akaun account", "card": "kad card", "receipt": "resit receipt", "case": "kes case", "none": " "}[label].split(" ")
    return f"{names[not malay]} {digits}".strip()


def _clocked(r, malay, hour, half) -> str:
    """An hour with its part of the day and without a word that says that it is a time."""
    ms = {"am": "pagi", "pm": "petang" if hour < 7 else "malam"}[half]
    return r.choice([f"{hour} {ms}", f"pukul {hour} {ms}"]) if malay else r.choice([f"{hour} {half}", f"{hour}{half}", f"{hour}.00 {half}"])


def _length(r, malay, quarters, unit) -> str:
    """One and a quarter, one and a half and more, in every order of number, half and unit."""
    ms, en = {"hour": ("jam", "hour"), "day": ("hari", "day"), "week": ("minggu", "week"), "month": ("bulan", "month"), "year": ("tahun", "year")}[unit]
    whole, rest = divmod(quarters, 4)
    if malay:
        part = {1: "suku", 2: r.choice(["setengah", "separuh"])}[rest]
        said = [f"{in_words(whole, True)} {ms} {part}", f"{whole} {ms} {part}", f"{whole}{ {1: '.25', 2: '.5'}[rest]} {ms}"]
        said += [f"se{ms} {part}"] * 2 if whole == 1 else []
        said += [f"{in_words(whole, True)} {part} {ms}"] if rest == 2 else []
        return r.choice(said)
    part, many = {1: "a quarter", 2: "a half"}[rest], f"{en}s"
    said = [f"{in_words(whole, False)} and {part} {many}", f"{whole}{ {1: '.25', 2: '.5'}[rest]} {many}", f"{whole} and {part} {many}"]
    said += [f"{'an' if en == 'hour' else 'a'} {en} and {part}"] * 2 if whole == 1 else [f"{in_words(whole, False)} {many} and {part}"]
    return r.choice([*said, f"{whole}{' ¼½'[rest]} {many}"])


def _single(r, malay, unit) -> str:
    ms, en = {"hour": ("jam", "an hour"), "day": ("hari", "a day"), "week": ("minggu", "a week"), "month": ("bulan", "a month"), "year": ("tahun", "a year")}[unit]
    return r.choice([f"satu {ms}", f"se{ms}", f"1 {ms}"]) if malay else r.choice([en, f"one {en.split()[1]}", f"1 {en.split()[1]}"])


def _sharp(r, malay, moment, seconds) -> str:
    """Noon and midnight, with seconds that somebody wrote or without."""
    ms, en = {"noon": ("tengah hari", "noon"), "midnight": ("tengah malam", "midnight")}[moment]
    if seconds:
        return f"{r.choice(['pukul ', '']) if malay else ''}12:00:00 {ms if malay else en}"
    return r.choice([ms, f"12 {ms}", f"pukul 12:00 {ms}"]) if malay else r.choice([en, f"12 {en}", f"12:00 {en}"])


def _card(r, malay, digits) -> str:
    return r.choice([f"{digits[:6]}-{digits[6:8]}-{digits[8:]}", digits])


def _code(r, malay, letters, number, behind) -> str:
    return f"{letters}{number}{behind}"


def make(r: random.Random) -> Part:
    sen = lambda: r.choice([r.randrange(1, 999) * 100, r.randrange(1_000, 90_000) * 100, r.randrange(100, 9_999_999)])  # noqa: E731
    kind = r.choice(KINDS)
    day, month, year = r.randrange(1, 29), r.randrange(1, 13), r.randrange(1995, 2035)
    low = sen()
    return Part(kind, {
        "money": lambda: (low, r.choice(["rm", "rm", "usd", "sgd"])), "minus": lambda: (low,), "side": lambda: (low, r.choice(["cr", "dr"])),
        "date": lambda: (day, month, year), "day": lambda: (day, month), "month": lambda: (month, year),
        "time": lambda: (r.randrange(1, 24), r.choice([0, 5, 15, 30, 45, 59])), "exact": lambda: (r.randrange(24), r.randrange(60), r.randrange(60)),
        "measure": lambda: (r.randrange(15, 9_000), r.choice(["kg", "g", "km", "%", "l"])), "span": lambda: (r.randrange(2, 90), r.choice(SPANS)),
        "between": lambda: (low, low + r.randrange(1, 900) * 100, r.choice(["rm", "usd"])),
        "mixed": lambda: (r.randrange(2, 90), "g", r.randrange(2, 90), "kg"), "sum": lambda: (low, r.choice("+-"), sen()),
        "part": lambda: (r.randrange(1, 40), r.randrange(41, 99)), "limit": lambda: (r.choice(SIGNS), low), "count": lambda: (r.randrange(10, 99_999),),
        "few": lambda: (r.choice([r.randrange(2, 21), r.randrange(2, 100), 12, 24, r.randrange(100, 100_000)]),),
        "name": lambda: ((group := r.choice([*NAMES])), r.randrange(len(NAMES[group]))), "half": lambda: (r.randrange(2, 30), r.choice(["hour", "day", "month"])), "phone": lambda: ("12" + "".join(r.choices("123456789", k=7)),),
        "card": lambda: (f"{r.randrange(50, 99)}{month:02}{day:02}14{r.randrange(1000, 9999)}",),
        "piece": lambda: (r.choice(["hour", "day", "week", "month", "year"]),),
        "sides": lambda: (low, r.choice(["cr", "dr"]), low + r.randrange(1, 900) * 100, r.choice(["cr", "dr"])),
        "labelled": lambda: (f"6012{r.randrange(1_000_000, 9_999_999)}", r.choice(["account", "card", "receipt", "case", "none"])),
        "clocked": lambda: (r.randrange(1, 12), r.choice(["am", "pm"])), "length": lambda: (4 * r.choice([1, 1, r.randrange(2, 30)]) + r.choice([1, 2]), r.choice(SPANS[1:])),
        "single": lambda: (r.choice(SPANS[1:]),), "sharp": lambda: (r.choice(["noon", "midnight"]), r.random() < 0.5),
        "code": lambda: (r.choice(["WXY", "MH", "A"]), r.randrange(10, 9_999), r.choice(["", "B"])),
    }[kind]())  # fmt: skip


SPANS = ["minute", "hour", "day", "week", "month", "year"]
SIGNS = ["<", ">", "\N{LESS-THAN OR EQUAL TO}", "\N{GREATER-THAN OR EQUAL TO}"]
KINDS = ["money", "money", "minus", "side", "date", "date", "day", "month", "time", "exact", "measure", "span", "between", "mixed", "sum", "part",
         "limit", "limit", "count", "few", "few", "few", "name", "name", "half", "piece", "sides", "phone", "card", "code",
         "labelled", "clocked", "length", "single", "sharp"]  # fmt: skip


def without(r: random.Random, part: Part) -> Part | None:
    """The same with one thing left out that belongs to the figure: its currency, its unit, its limit, its side, its seconds,
    its month or its part of the day."""
    said = part.said
    if part.kind == "piece":
        return Part("bare", ("setengah", "half"))
    if part.kind == "time":  # 10:15 to 12:59 can be a clock of 24 hours, which says it all
        return Part("bare", (f"{(said[0] - 1) % 12 + 1}" + (f":{said[1]:02}" if said[1] else ""),) * 2) if said[0] % 12 not in (0, 10, 11) else None
    if part.kind == "clocked":
        return Part("bare", (str(said[0]),) * 2)
    if part.kind == "length":  # its half, or the whole number
        unit = {"hour": "jam hour", "day": "hari day", "week": "minggu week", "month": "bulan month", "year": "tahun year"}[said[1]].split()
        return Part("bare", r.choice([(f"setengah {unit[0]}", f"half a {unit[1]}"), (f"{said[0] // 4} {unit[0]}", f"{said[0] // 4} {unit[1]}s")]))
    if part.kind == "single":
        return Part("bare", ("satu", "one"))
    if part.kind == "sharp":
        return Part("sharp", (said[0], not said[1]))
    if part.kind == "sides":
        words = (("kredit", "credit") if said[1] == "cr" else ("debit", "debit"))
        a, b = _digits(r, said[0]), _digits(r, said[2])
        return Part("bare", (f"{words[0]} RM{a} dan RM{b}", f"{words[1]} RM{a} and RM{b}"))
    left = {
        "money": lambda: _digits(r, said[0]), "minus": lambda: f"RM{_digits(r, said[0])}", "side": lambda: f"RM{_digits(r, said[0])}",
        "date": lambda: f"{said[0]}/{said[1]}", "day": lambda: str(said[0]), "month": lambda: str(said[1]), "exact": lambda: f"{said[0]:02}:{said[1]:02}",
        "measure": lambda: f"{said[0] / 10:g}", "span": lambda: str(said[0]), "mixed": lambda: f"{said[0]} - {said[2]} {said[3]}",
        "between": lambda: f"{_digits(r, said[0])} - {_digits(r, said[1])}", "limit": lambda: f"RM{_digits(r, said[1])}", "few": lambda: "",
        "sum": lambda: f"RM{_digits(r, said[0])}, RM{_digits(r, said[2])}", "part": lambda: str(said[0]), "name": lambda: "", "code": lambda: str(said[1]),
        "half": lambda: _span(r, False, *said),
    }.get(part.kind)  # fmt: skip
    return Part("bare", (left(), left())) if left else None


def another(r: random.Random, part: Part) -> Part:
    """The same with exactly one thing changed."""
    said = list(part.said)
    at = r.randrange(len(said))
    old = said[at]
    if part.kind == "name":
        return Part("name", (said[0], r.choice([n for n in range(len(NAMES[said[0]])) if n != said[1]])))
    if part.kind == "labelled":  # the same number as a telephone in the style of the country
        return Part("bare", tuple(f"{name} 0{said[0][2:]}" for name in r.choice([("telefon", "phone"), ("Tel.", "Tel."), ("bimbit", "mobile")])))
    if part.kind == "clocked":
        return Part("clocked", (said[0], {"am": "pm", "pm": "am"}[said[1]])) if at else Part("clocked", (said[0] % 11 + 1, said[1]))
    if part.kind == "length":
        return Part("length", (said[0], r.choice([u for u in SPANS[1:] if u != said[1]])) if at else (said[0] + (1 if said[0] % 4 == 1 else r.choice([-1, 4])), said[1]))
    if part.kind == "single":
        return Part("single", (r.choice([u for u in SPANS[1:] if u != old]),))
    if part.kind == "sharp":
        return Part("sharp", (said[0], not said[1]) if at else ({"noon": "midnight", "midnight": "noon"}[said[0]], said[1]))
    if part.kind == "piece":
        return Part("piece", (r.choice([u for u in ("hour", "day", "week", "month", "year") if u != old]),))
    if part.kind == "sides":
        other = {"cr": "dr", "dr": "cr"}
        if r.random() < 0.3 and said[1] != said[3]:
            return Part("sides", (said[2], said[1], said[0], said[3]))
        said[at] = other[old] if at % 2 else old + 100 * r.randrange(901, 999)
        return Part("sides", tuple(said))
    if part.kind == "half" and at == 1:
        return Part("half", (said[0], r.choice([u for u in ("hour", "day", "month") if u != old])))
    choices = {"rm": ["usd", "sgd"], "usd": ["rm"], "sgd": ["rm", "usd"], "cr": ["dr"], "dr": ["cr"], "+": ["-"], "-": ["+"], "kg": ["g", "km"], "g": ["kg"],
               "km": ["kg"], "%": ["kg"], "l": ["kg"], "WXY": ["WXZ"], "MH": ["MK"], "A": ["B"], "": ["C"], "B": ["", "D"]}  # fmt: skip
    if part.kind in ("part", "sum", "mixed") and r.random() < 0.3 and said[0] != said[-1 if part.kind != "mixed" else 2]:
        if part.kind == "mixed":
            said[0], said[2] = said[2], said[0]
        else:
            said[0], said[-1] = said[-1], said[0]
        return Part(part.kind, tuple(said))
    if part.kind == "limit" and at == 0:
        said[0] = r.choice([s for s in SIGNS if s != old])
    elif part.kind == "span" and at == 1:
        said[1] = r.choice([s for s in SPANS if s != old])
    elif part.kind in ("phone", "card"):
        digits, n = list(old), r.randrange(2, len(old))
        digits[n] = str((int(digits[n]) + r.randrange(1, 9)) % 10)
        said[0] = "".join(digits)
    elif isinstance(old, str):
        said[at] = r.choice(choices["rm" if old == "rm" else old]) if part.kind != "between" else {"rm": "usd", "usd": "rm"}[old]
    else:
        limits = {"date": (28, 12, 2034), "day": (28, 12), "month": (12, 2034), "time": (23, 59), "exact": (23, 59, 59)}.get(part.kind)
        least = {"date": (1, 1, 1995), "day": (1, 1), "month": (1, 1995), "time": (1, 0), "exact": (0, 0, 0)}.get(part.kind)
        if limits:
            said[at] = r.choice([v for v in range(least[at], limits[at] + 1) if v != old])
        elif part.kind == "few":
            said[at] = r.choice([v for v in (old + 1, old * 10, old + 10, old - 1, old // 10) if 1 < v < 100_000])
        else:
            said[at] = r.choice([v for v in (old + 1, old * 10, old + 10, max(1, old - 1), int(str(old)[::-1])) if v not in (old, 0)])
    changed = Part(part.kind, tuple(said))
    return another(r, part) if changed == part else changed


def line(r: random.Random, parts: list[Part], malay: bool, move: bool = False) -> str:
    order = list(enumerate(parts))
    if move:
        r.shuffle(order)
    return " ".join(f"{WORDS[n % len(WORDS)][not malay]} {part.write(r, malay)}{',' if at < len(parts) - 1 else '.'}" for at, (n, part) in enumerate(order))


def pairs(seed: int, count: int):
    r = random.Random(seed)
    for _ in range(count):
        parts = [make(r) for _ in range(r.randrange(1, 5))]
        n = r.randrange(len(parts))
        changed = (without(r, parts[n]) if r.random() < 0.4 else None) or another(r, parts[n])
        other = [*parts[:n], changed, *parts[n + 1 :]]
        yield parts[n].kind, line(r, parts, True), line(r, parts, False, move=r.random() < 0.4), line(r, other, False, move=r.random() < 0.4)


def test_made_lines_are_told_apart():
    needless, missed = [], []
    for kind, malay, same, changed in pairs(SEED, PAIRS):
        for source, translated, language in ((malay, same, "en"), (same, malay, "ms")):
            if numbers_differ(source, translated, language):
                needless.append((kind, source, translated))
        for source, translated, language in ((malay, changed, "en"), (changed, malay, "ms")):
            if not numbers_differ(source, translated, language):
                missed.append((kind, source, translated))
    total = 2 * PAIRS
    print(f"seed {SEED}: {total} equal pairs, {len(needless)} needless hints ({len(needless) / total:.2%}); "
          f"{total} pairs with one change, {len(missed)} missed ({len(missed) / total:.2%})")  # fmt: skip
    for name, some in (("needless", needless), ("missed", missed)):
        print(name, *some[:25], sep="\n  ")
    assert not missed
    assert len(needless) <= total * 0.005


@pytest.mark.parametrize("source, translated", [
    ("Bayar RM500 hingga USD600", "Pay RM500 to RM600"), ("Berat 10 kg hingga 20 g", "Weight 10 kg to 20 kg"), ("RM500-USD600", "RM500-RM600"),
    ("Tiba 14:00", "Arrived 15:00"), ("Keluar 10:05:31", "Left 10:05:39"), ("Bayar 01/12/2026", "Paid 2026"), ("08:00", "17:00"),
    ("Hadir pada 01/12/2026", "Arrived on 1 December"), ("RM500 + RM600", "RM500 - RM600"), ("10/20", "20/10"), ("RM500 + RM600", "RM600 + RM500"),
    ("RM500 (DR)", "RM500 (CR)"), ("RM500 DR RM400 CR", "RM500 CR RM400 DR"), ("RM500 (debit)", "RM500 (credit)"), ("10 daripada 40 saksi", "40 of 10 witnesses"),
    ("Didebitkan RM500, dikreditkan RM400", "Debited RM400, credited RM500"), ("8:30 pagi", "8:30 malam"), ("jam 8.30", "8.30 pm"),
    ("Mei 2026", "June 2026"), ("5 saksi", "7 witnesses"), ("2 jam", "2 days"), ("Seksyen 90A", "Section 90"), ("Seksyen 90A", "Section 90B"),
    ("lebih daripada RM500", "less than RM500"), ("+500", "500"), ("5 saksi", "witnesses"), ("2:1", "1:2"), ("10 x 5 = 50", "10 + 5 = 50"),
    ("RM100 hingga RM200", "RM100 minus RM200"), ("RM500 kurang RM400", "RM400 kurang RM500"), ("10:15:00", "10:15"), ("RM500", "$500"), ("USD500", "$500"),
    ("RM500 CR, RM400 CR", "RM500 CR, RM400"), ("Kredit RM500", "RM500"), ("12 hari", "12"), ("sekurang-kurangnya RM500", "RM500"),
    ("RM500 ke atas", "RM500"), ("Dua belas saksi", "Twenty witnesses"), ("Dua puluh lima saksi", "Twenty-four witnesses"), ("Sedozen", "Ten"),
    ("tengah hari", "midnight"), ("Tiba hari Isnin", "Arrived on Tuesday"), ("Tiba hari Isnin", "Arrived"), ("pada bulan Mei", "in June"),
    ("saksi ketiga", "the fourth witness"), ("setengah gaji", "the salary"), ("Akaun 601234567890", "Account 01234567890"),
    ("RM5 juta hingga RM6 juta", "RM5 million to RM6 billion"), ("5\N{DEGREE SIGN}C", "5%"), ("1 Mei hingga 5 Mei 2026", "1 May to 6 May 2026"),
])  # fmt: skip
def test_what_has_changed_inside_an_expression_is_seen(source, translated):
    assert numbers_differ(source, translated) and numbers_differ(translated, source)


# The other writings that are permitted. The contract has the same list.
PERMITTED = [
    ("RM500", "RM500.00"), ("RM050.00", "RM50.00"), ("RM005.00", "RM5"), ("RM005", "RM5"), ("RM1,200,000", "RM1.2 juta"), ("14:00", "2 pm"),
    ("pukul 2 petang", "2 pm"), ("14:00", "pukul 2 petang"), ("pukul 12 tengah hari", "noon"), ("pukul 12 malam", "midnight"), ("jam 2230", "10.30 pm"),
    ("01/12/2026", "1 Disember 2026"), ("01/12/26", "December 1, 2026"), ("12/2026", "Disember 2026"), ("5/12", "5 December"),
    ("RM500 DR RM400 CR", "RM400 CR RM500 DR"), ("RM500 (DR)", "RM500 debit"), ("-RM500", "(RM500)"), ("RM500 hingga RM600", "RM500 to 600"),
    ("antara 5 dan 6 petang", "5-6 pm"), ("muka surat 1/3", "page 1 of 3"), ("10 daripada 20 saksi", "10 of the 20 witnesses"), ("<RM500", "less than RM500"),
    ("500+", "more than 500"), ("lebih kurang RM500", "RM500"), ("5 saksi", "five witnesses"), ("tingkat ke-2", "second floor"), ("1 bulan", "a month"),
    ("-5\N{DEGREE SIGN}C", "minus 5\N{DEGREE SIGN}C"), ("RM500 tolak RM100", "RM500 - RM100"), ("COVID-19", "Covid 19"), ("3 hari 2 malam", "3 days 2 nights"), ("12 pm", "12:00"),
    ("dua puluh lima saksi", "25 witnesses"), ("sedozen telur", "twelve eggs"), ("jam dua setengah petang", "half past two in the afternoon"),
    ("dua jam setengah", "two and a half hours"), ("kedua-dua saksi", "both witnesses"), ("salah satu", "one of them"), ("Tel. 60123456789", "Tel. 0123456789"),
    ("berumur 30 tahun", "aged 30"), ("tengah malam", "the middle of the night"), ("Negeri Sembilan", "Negeri Sembilan"), ("Mungkin", "He may come"),
    ("2026年12月1日", "1 December 2026"), ("下午2点30分", "2.30 pm"), ("மாலை 5 மணி", "5 pm"), ("சனிக்கிழமை காலை 10:30 மணிக்கு", "Saturday at 10:30 am"),
]  # fmt: skip


@pytest.mark.parametrize("one, other", PERMITTED)
def test_what_is_only_written_in_another_way_is_no_change(one, other):
    assert not numbers_differ(one, other) and not numbers_differ(other, one)
