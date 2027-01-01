"""What a text says in words about numbers and times: "dua puluh lima" becomes 25, so that it is compared like a figure, and the
names of days, months, parts of the day, places in a row (ketiga, third) and halves are found (contract section 36). "satu",
"one" and "a" say much else, so they stay words."""

from __future__ import annotations

import re

_SMALL = (
    "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen"
)
_TENS = {"twenty": 20, "thirty": 30, "forty": 40, "fifty": 50, "sixty": 60, "seventy": 70, "eighty": 80, "ninety": 90}
_EN = {word: n for n, word in enumerate(_SMALL.split(), 1)} | _TENS
_MS = {"satu": 1, "dua": 2, "tiga": 3, "empat": 4, "lima": 5, "enam": 6, "tujuh": 7, "lapan": 8, "delapan": 8, "sembilan": 9}
_BIG = {"thousand": 1000, "million": 10**6, "ribu": 1000, "juta": 10**6}
_ONE_OF = {f"se{name}": (1, name) for name in ("puluh", "belas", "ratus", "ribu", "juta")}


def _any(*words: str) -> str:
    return "|".join(sorted(words, key=len, reverse=True))


_ROW = re.compile(
    rf"(?<![\w-])(?:(?:{_any(*_EN)})|(?<=\ba )(?:hundred|thousand|million))"
    rf"(?:(?:[ -]| and )(?:{_any(*_EN, 'hundred', 'thousand', 'million')})(?!\w))*(?!\w)"
    rf"|(?<![\w-])(?<!negeri )(?:{_any(*_MS, *_ONE_OF)})"
    rf"(?: (?:{_any(*_MS, *_ONE_OF, 'belas', 'puluh', 'ratus', 'ribu', 'juta')})(?!\w))*(?![\w-])"
)


def _below_100(words: list[str], at: int) -> tuple[int, int]:
    here = _EN.get(words[at], 0) if at < len(words) else 0
    if here >= 20 and at + 1 < len(words) and _EN.get(words[at + 1], 99) < 10:
        return here + _EN[words[at + 1]], at + 2
    return here, at + bool(here)


def _english(words: list[str], at: int) -> tuple[int, int]:
    """The longest number that begins at a word, and which word comes behind it."""
    total, limit = 0, 10**9
    while at < len(words):
        start = at
        here, at = _below_100(words, at)
        if not here and not total:
            here = 1  # a hundred
        if at < len(words) and words[at] == "hundred" and 0 < here < 20:
            here, at = here * 100, at + 1
            more, behind = _below_100(words, at + (words[at : at + 1] == ["and"]))
            here, at = (here + more, behind) if more else (here, at)
        if at < len(words) and _BIG.get(words[at], limit) < limit:
            limit = _BIG[words[at]]
            total, at = total + here * limit, at + 1
            more = at + (words[at : at + 1] == ["and"])
            if more < len(words) and words[more] in _EN:
                at = more
                continue
            return total, at
        return (total, start) if total and here >= limit else (total + here, at)
    return total, at


def _malay(words: list[str], at: int) -> tuple[int, int]:
    said: list[tuple[int | str, int]] = []  # the "se" of sepuluh is a one, and each has the number of its word
    for n in range(at, len(words)):
        said += [(one, n) for one in _ONE_OF.get(words[n]) or (_MS.get(words[n], words[n]),)]
    said.append(("", len(words)))
    total = here = n = 0
    limit, step = 10**9, 1000
    while isinstance(said[n][0], int):
        name = said[n + 1][0]
        size = {"ratus": 100, "puluh": 10, "belas": 9}.get(name, 1)  # type: ignore[call-overload]
        if size >= step:
            break
        value = said[n][0]
        here += value + 10 if name == "belas" else value * size  # type: ignore[operator]
        step = 1 if name == "belas" else size
        n += 1 + (size > 1)
        if _BIG.get(said[n][0], limit) < limit:  # type: ignore[call-overload]
            limit = _BIG[said[n][0]]  # type: ignore[index]
            total, here, step, n = total + here * limit, 0, 1000, n + 1
    return total + here, said[n][1]


_SPAN = r"(?: ?(?:jam|hours?|hrs?|hari|days?|tahun|years?|bulan|months?|minggu|weeks?|minit|minutes?|juta|million|ribu|thousand))"
_ONE = r"(?<![\w-])(?:(?:satu|one|an?)(?= )|se(?=(?:jam|hari|tahun|bulan|minggu|minit|juta|ribu)\b))"
_PART = r"(?: dan| and)? (?P<part>setengah|separuh|(?:an?|one)[ -]half|half|suku|(?:an?|one)[ -]quarter)(?!\w)"
_NO_UNIT = rf"(?! ?(?:kata|kaum){_SPAN.replace('(?: ?', '| (?:', 1)}(?!\w))"  # "2 jam setengah hari" is no sum
_AT = r"(?P<n>(?:(?<![\w.,/$-])|(?<=\d[:.]))\d{1,2})"
_PARTS = {"1/2": ".5", "1/4": ".25", "3/4": ".75"}


def _more(word: str) -> str:
    return ".25" if word.endswith(("suku", "quarter")) else ".5"


_MADE_OF = (  # what a half, a quarter or a dozen makes of a number beside it, on either side of the unit
    (re.compile(r"(?<!\w)(?P<by>pukul|jam|pkl) satu(?!\w)"), lambda m: f"{m['by']} 1"),
    (re.compile(r"(?<!\w)(?P<by>half past|quarter past|quarter to) one(?!\w)"), lambda m: f"{m['by']} 1"),
    (re.compile(r"(?<!\w)one (?=o'? ?clock)"), lambda m: "1 "),
    (re.compile(r"(?<![\w.,/])(?P<n>\d+)[ -](?P<part>1/2|1/4|3/4)(?![\w/]|[.,]\d)"), lambda m: m["n"] + _PARTS[m["part"]]),
    (re.compile(r"(?<!\w)(?:(?:3|tiga) suku jam|(?:3|three)[ -]quarters? of an hour)(?!\w)"), lambda m: "45 minit"),
    (re.compile(r"(?<!\w)(?:suku jam|(?:a )?quarter[ -](?:of an )?hour)(?!\w)"), lambda m: "15 minit"),
    (re.compile(r"(?<![\w.,])(?:3|tiga|three)[ -](?:suku|quarters?)(?! ?(?:past|to|kata|kaum))(?!\w)"), lambda m: "0.75"),
    (re.compile(r"(?P<by>(?<!\w)(?:pukul|jam|pkl) )(?P<n>\d{1,2}) setengah(?!\w)"), lambda m: f"{m['by']}{m['n']}:30"),
    (re.compile(r"(?P<by>(?<!\w)(?:pukul|jam|pkl) )(?P<n>\d{1,2}) suku(?!\w)"), lambda m: f"{m['by']}{m['n']}:15"),
    (re.compile(r"(?<!\w)half past (?P<n>\d{1,2})(?![\w:.])"), lambda m: f"{m['n']}:30"),
    (re.compile(r"(?<!\w)(?:a )?quarter past (?P<n>\d{1,2})(?![\w:.])"), lambda m: f"{m['n']}:15"),
    (re.compile(r"(?<!\w)(?:a )?quarter to (?P<n>\d{1,2})(?![\w:.])"), lambda m: f"{(int(m['n']) - 2) % 12 + 1}:45"),
    (re.compile(rf"{_AT}(?: o'clock)? in the (?:early )?morning(?!\w)"), lambda m: f"{m['n']} am"),
    (
        re.compile(rf"{_AT}(?: o'clock)? in the (?:late |early )?(?:afternoon|evening)(?!\w)"),
        lambda m: f"{m['n']} pm",
    ),
    (re.compile(r"(?P<n>(?:(?<!\w)at |[:.])\d{1,2})(?: o'clock)? at night(?!\w)"), lambda m: f"{m['n']} malam"),
    (re.compile(rf"{_ONE} ?(?P<unit>{_SPAN[3:]}{_PART}{_NO_UNIT}"), lambda m: f"1{_more(m['part'])} {m['unit']}"),
    (re.compile(rf"(?<![\w-])(?:satu|one){_PART}"), lambda m: f"1{_more(m['part'])}"),
    (
        re.compile(rf"(?<![\w.,])(?P<n>[1-9]\d*?)(?P<zeros>000000|000){_PART}"),  # dua juta setengah
        lambda m: m["n"] + str(int(_more(m["part"])[1:].ljust(3, "0"))).ljust(len(m["zeros"]), "0"),
    ),
    (
        re.compile(rf"(?<![\w.,])(?P<n>\d+)(?:(?P<unit>{_SPAN}){_PART}{_NO_UNIT}|{_PART.replace('part', 'alone')})"),
        lambda m: f"{m['n']}{_more(m['part'] or m['alone'])}{m['unit'] or ''}",
    ),
    (re.compile(r"(?<!\w)(?:(?:setengah|separuh) jam|half[- ](?:an )?hour)(?!\w)"), lambda m: "30 minit"),
    (
        re.compile(
            r"(?<!\w)(?:(?:setengah|separuh) (?P<ms>hari|minggu|bulan|tahun|juta)"
            r"|half[- ](?:a )?(?P<en>day|week|month|year|million))(?!\w)"
        ),
        lambda m: f"0.5 {m['ms'] or m['en']}",
    ),
    (re.compile(r"(?<!\w)(?:half[- ](?:a )?dozen|setengah dozen)(?!\w)"), lambda m: "6"),
    (re.compile(r"(?<![\w.,])(?P<n>\d+) dozen(?!\w)"), lambda m: str(int(m["n"]) * 12)),
    (re.compile(r"(?<!\w)(?:a dozen|satu dozen|one dozen|sedozen)(?!\w)"), lambda m: "12"),
)


def in_figures(text: str) -> tuple[str, list[tuple[int, int]]]:
    """A folded text with its numbers in figures, and where those stand that were words."""
    out, last = "", 0
    made: list[tuple[int, int]] = []
    for row in _ROW.finditer(text):
        parts = [(m[0], row.start() + m.start(), row.start() + m.end()) for m in re.finditer(r"\w+", row[0])]
        words, at = [part[0] for part in parts], 0
        read = _malay if words[0] in _MS or words[0] in _ONE_OF else _english
        while at < len(words):
            if words[at] == "and":
                at += 1
                continue
            value, behind = read(words, at)
            if behind <= at:
                at += 1
                continue
            if value != 1:
                out += text[last : parts[at][1]]
                made.append((len(out), len(out) + len(str(value))))
                out, last = out + str(value), parts[behind - 1][2]
            at = behind
    text = out + text[last:]
    for form, say in _MADE_OF:
        while found := form.search(text):
            said, (start, end) = say(found), found.span()
            grown = len(said) - (end - start)
            made = [(a, b) if b <= start else (a + grown, b + grown) for a, b in made if b <= start or a >= end]
            made.append((start, start + len(said)))
            text = text[:start] + said + text[end:]
    return text, sorted(made)


# Names ------------------------------------------------------------------------------------------------------------------
# Each has what it can mean. The sure ones need a name of the same meaning in the other text. The others only answer for one.

_DAYS = (  # sure, Tamil, and what can also be another word
    "isnin senin mondays?|திங்க|mon", "selasa tuesdays?|செவ்வா|tue tues", "rabu wednesdays?|புத|wed",
    "khamis kamis thursdays?|வியாழ|thu thur thurs", "jumaat jumat fridays?|வெள்ளி|fri", "sabtu saturdays?|சனி|sat",
    "ahad sundays?|ஞாயி|sun minggu",
)  # fmt: skip
_LENGTHS = {
    "hour": "hours? hourly jam மணி 小时 小時 钟头", "day": "days? daily everyday hari harian நாள் நாட்கள் 天 日",
    "week": "weeks? weekly minggu mingguan வார 周 星期 週", "month": "months? monthly bulan bulanan மாத 月",
    "year": "years? yearly annual annually tahun tahunan ஆண்டு வருட 年", "minute": "minutes? minit நிமிட 分",
}  # fmt: skip
_SURE = {  # one hour and one day are no figures, but they differ like 1 hour and 1 day
    "unithour": "(?:satu_|se)jam one_hour an_hour", "unitday": "(?:satu_|se)hari(?!-) one_day a_day",
    "unitweek": "(?:satu_|se)minggu one_week a_week", "unitmonth": "(?:satu_|se)bulan one_month a_month",
    "unityear": "(?:satu_|se)tahun one_year a_year", "unitminute": "(?:satu_|se)minit one_minute",
    "am": "mornings? pagi subuh dawn 早上 上午 凌晨 清晨 早晨", "noon": "(?:tengah|tgh)_?hari noon midday நண்பகல் 中午 正午",
    "pm": "afternoons? petang ptg (?:selepas|lepas)_tengah_?hari 下午", "pm night": "evenings? 傍晚",
    "night": "malam nights? tonight overnight இரவு 晚上 夜里", "midnight": "tengah_?malam midnight நள்ளிரவு 午夜 半夜",
    "night midnight": "middle_of_the_night", "half": "half halves setengah separuh", "tens": "dozens berdozen puluhan berpuluh",
    "quarter": "quarters?", "hundreds": "hundreds ratusan beratus", "thousands": "thousands ribuan beribu",
    "place2": "kedua", "place3": "ketiga third", "place4": "keempat fourth", "place5": "kelima fifth", "place6": "keenam sixth",
    "place7": "ketujuh seventh", "place8": "kelapan kedelapan eighth", "place9": "kesembilan ninth", "place10": "kesepuluh tenth",
}  # fmt: skip
_MAYBE = {
    **{f"unit{unit}": words for unit, words in _LENGTHS.items()},
    "quarter": "suku 刻 கால்",
    "am": "a\\.m am காலை அதிகாலை", "noon pm": "மதியம் பிற்பகல்", "pm": "மாலை", "pm night": "p\\.m pm", "night": "bermalam 夜",
    "place2": "second seconds both", "place3": "sepertiga pertiga thirds?",
}  # fmt: skip
_QUARTERS = re.compile(r"1/4|3/4|\.[27]5(?!\d)|:15|:45|(?<!\d)(?:15|45|25|75)(?!\d)")
_HALVES = re.compile(r"1/2|\.5(?!\d)|:30|(?<!\d)30(?!\d)|(?<!\d)50 ?(?:%|per)|அரை|பாதி|半")


def _table() -> list[tuple[str, frozenset[str], bool]]:
    out: list[tuple[str, frozenset[str], bool]] = []
    for n, words in enumerate(_DAYS, 1):
        sure, tamil, maybe = words.split("|")
        tag = frozenset([f"day{n}"])
        out += [(word, tag, True) for word in sure.split()] + [(word, tag, False) for word in maybe.split()]
        chinese = "一二三四五六日"[n - 1] + "天" * (n == 7)
        out += [(tamil + r"\S*", tag, False), (f"(?:星期|周|週|礼拜|禮拜)[{chinese}]", tag, True)]
    for some, certain in ((_SURE, True), (_MAYBE, False)):
        for tags, words in some.items():
            out += [(word.replace("_", " "), frozenset(tags.split()), certain) for word in words.split()]
    return sorted(out, key=lambda one: -len(one[0]))


_TABLE = _table()
_LATIN, _OTHER = (
    "|".join(f"(?P<n{n}>{word})" for n, (word, _, _) in enumerate(_TABLE) if bool(re.match(r"[a-z]|\(\?:[a-z]", word)) == latin)
    for latin in (True, False)
)
_NAMES = re.compile(rf"(?<![^\W_])(?=[a-z])(?<!makan )(?<!selamat )(?<!good )(?:{_LATIN})(?![^\W_])")
_ALL_NAMES = re.compile(f"{_NAMES.pattern}|{_OTHER}")


Said = list[tuple[frozenset[str], bool | None]]  # what it can mean, and whether it is a name for that: yes, no, perhaps


def names(text: str, taken: list[tuple[int, int]]) -> Said:
    """What each of the names in a text can mean. The places that are taken are left out."""
    out: Said = [(frozenset(["half"]), False)] * len(_HALVES.findall(text))
    out += [(frozenset(["quarter"]), False)] * len(_QUARTERS.findall(text))
    for match in (_NAMES if text.isascii() else _ALL_NAMES).finditer(text):
        if all(match.end() <= a or match.start() >= b for a, b in taken):
            _, tags, sure = _TABLE[int((match.lastgroup or "n0")[1:])]
            out.append((tags, sure or None))
    return out
