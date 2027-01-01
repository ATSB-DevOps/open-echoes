"""Whether a translation has the numbers of its source (rules in numbers.py).

A line is read into expressions: an amount with its sign, currency, unit, side of the account and limit; a date with all its
parts; a time with its half of the day; a number of an account; and rows of these with what stands between them (from 10 to 20,
1/2, RM5 + RM6). Expressions may move, for the order of words changes from language to language. What is inside one may not. Two
lines agree only when every expression of one has a partner in the other. Whatever this cannot take apart has none and is
reported: a needless hint costs a look, a missed one can cost a case. What may be written in another way is listed here and in
numbers.py and spelled.py: words for the months, for the halves of the day, for "more than" and the like, and for numbers. What
only one of two lines says is a difference: a currency, a unit, a limit, a side of the account, seconds, a day of the week."""

from __future__ import annotations

import re
from collections import Counter
from dataclasses import dataclass, field, replace

from .numbers import Figure, figures, folded
from .spelled import Said, in_figures, names

_MONTHS = (
    "january jan januari ஜனவரி", "february feb februari பிப்ரவரி", "march mar mac maret மார்ச்", "april apr ஏப்ரல்", "may mei மே",
    "june jun juni ஜூன்", "july jul julai juli ஜூலை", "august aug ogos ogo agustus ஆகஸ்ட்", "september sep sept செப்டம்பர்",
    "october oct oktober okt அக்டோபர்", "november nov நவம்பர்", "december dec disember dis desember des டிசம்பர்",
)  # fmt: skip
_MONTH = {name: number for number, names in enumerate(_MONTHS, 1) for name in names.split()}
_ALSO_WORDS = {"may", "march", "mar", "mac", "dis"}  # "12 may come"
_CAPITAL = re.compile(
    r"(?<![\w.,/])(\d{1,2})(?:st|nd|rd|th|hb)?(?: of)?[ -](May|March|Mar|Mac|Dis|MAY|MARCH)\b"
    r"|\b(May|March|Mar|Mac|Dis|MAY|MARCH) (\d{1,2})\b"
)
_SOFT = {  # their names are too many to miss one, so only another one counts
    "minute": "minit minute minutes min mins menit நிமிட 分钟 分鐘", "hour": "jam hour hours hr hrs மணி 小时 小時",
    "day": "hari day days நாள் நாட்கள 天", "week": "minggu week weeks வார 周 星期", "month": "bulan month months மாத 个月 個月",
    "year": "tahun year years yr yrs ஆண்டு வருட 年 岁 歲", "second": "saat second seconds sec secs வினாடி 秒",
}  # fmt: skip
_AGED = re.compile(r"(?<![^\W_])(?:age(?:s|d)?|berumur|berusia|umur|usia|வயது)(?: of)?(?: (?:between|antara))? $")
_SOFT_NAMES = {name: key for key, names in _SOFT.items() for name in names.split()}
_SOFT_NAMES |= dict.fromkeys(  # 14 working days are not 14 days
    ("hari bekerja", "hari kerja", "working days", "working day", "business days", "business day", "工作日", "个工作日"),
    "workday",
)


def _any(names: dict, latin: bool) -> str:
    return "|".join(sorted((n for n in names if n.isascii() == latin), key=len, reverse=True))


_NAME = rf"(?P<m>(?<![^\W\d_])(?:{_any(_MONTH, True)})(?![^\W\d_])|{_any(_MONTH, False)})"
_YEAR = r"(?P<y>(?:1[89]|2[01])\d\d)(?!\w|[/-]?\d|[.,:]\d)"
_WRITTEN = (  # the longer ones first
    re.compile(r"(?P<y>\d{4}) ?年 ?(?P<m>\d{1,2}) ?月(?: ?(?P<d>\d{1,2}) ?[日号號])?"),
    re.compile(rf"(?<![\w.,/])(?P<d>\d{{1,2}})(?:st|nd|rd|th|hb)?(?: ?(?:hari ?bulan|of))?[ -]?{_NAME}(?:\.?,? ?-?{_YEAR})?"),
    re.compile(rf"{_NAME}\.? (?P<d>\d{{1,2}})(?:st|nd|rd|th)?(?![\w:]|[.,/-]\d)(?:,? {_YEAR})?"),
    re.compile(r"(?P<m>\d{1,2}) ?月 ?(?P<d>\d{1,2}) ?[日号號]"),
    re.compile(rf"{_NAME}\.?,? ?(?:of )?{_YEAR}"),
)
_BEHIND = re.compile(rf"[ -]?((?:{_any(_SOFT_NAMES, True)})(?![a-z\d])|(?:{_any(_SOFT_NAMES, False)}))")

# Times ------------------------------------------------------------------------------------------------------------------

_NOON = r"tengah ?hari|tgh ?hari|noon|midday|நண்பகல்|中午|正午"
_MIDNIGHT = r"tengah ?malam|midnight|நள்ளிரவு|午夜"
_HALF = re.compile(
    rf" ?(?:(?:di |pada )?(?:waktu|sebelah|awal|lewat) )?(?:(?P<midnight>{_MIDNIGHT})|(?P<noon>{_NOON})"
    r"|(?P<am>am|a\.m\.?|pagi|subuh|dini ?hari)|(?P<night>malam)"
    r"|(?P<pm>pm|p\.m\.?|petang|ptg|senja))"
    r"(?![a-z\d])"
)
_HALF_AHEAD = re.compile(
    r"(?:(?P<am>அதிகாலை|காலை|上午|早上|凌晨|清晨)|(?P<pm>மதியம்|பிற்பகல்|மாலை|இரவு|下午|晚上|傍晚|中午)"
    r"|(?P<told>(?<![^\W_])(?:pukul|pkl|jam))) ?$"
)
_HOUR = re.compile(r"(?<![a-z\d_.,:/])(?P<h>\d{1,2})(?![\d:]|[.,]\d)")
_CLOCK_WORD = re.compile(r" ?(?:o'? ?clock|மணி(?! ?நேர)|[点點时時](?:钟|鐘)?(?:(?P<half>半)|(?P<min>\d{1,2}) ?分?)?)")
_HOURS_BEHIND = re.compile(r" ?(?:hrs?|hours?|jam)(?![^\W_])")
_HOW_LONG = re.compile(r"(?<![^\W_])(?:hari(?: dan)?|days?(?: and)?|selama|bermalam|menginap)[ ,]+$")
_NIGHTS = re.compile(r" ?(?:nights?(?![^\W_])|இரவு|晚|夜)")
_MOMENT = re.compile(
    rf"(?P<noon>(?<![^\W_])(?<!makan )(?:{_NOON})(?![^\W\d_]))|(?P<midnight>(?<![^\W_])(?:{_MIDNIGHT})(?![^\W\d_]))"
)
_BY_24 = re.compile(
    r"(?<![\w.,:/-])(?:(?P<h>[01]\d|2[0-3])(?P<m>[0-5]\d)(?= ?(?:hrs?|hours)(?![a-z\d]))"
    r"|(?P<by>jam|pukul) (?P<h2>[01]\d|2[0-3])(?P<m2>[0-5]\d)(?![\w,:/-]|\.\d))"
)  # 2230 hrs, jam 2230

# Signs, limits and what stands between two numbers --------------------------------------------------------------------

_NE, _PM = "\N{NOT EQUAL TO}", "\N{PLUS-MINUS SIGN}"
_LE, _GE = "\N{LESS-THAN OR EQUAL TO}", "\N{GREATER-THAN OR EQUAL TO}"
_LIMITS = {
    "~": "lebih kurang|kurang lebih|kira[- ]kira|lingkungan|anggaran|approximately|approx\\.?|about|around|roughly|circa|some",
    _GE: "tidak kurang dari(?:pada)?|sekurang[- ]kurangnya|paling sedikit|not less than|no less than|at least",
    _LE: "tidak lebih dari(?:pada)?|tidak melebihi|selebih-lebihnya|paling banyak|not more than|no more than|not exceeding"
    "|at most|up to",
    ">": "lebih daripada|lebih dari|lebih|melebihi|more than|over|above|exceeding|exceeds|exceeded|in excess of|greater than",
    "<": "kurang daripada|kurang dari|di bawah|bawah|less than|fewer than|below|under",
    "-": "minus|negatif|negative",
}
_LIMIT = re.compile("(?<![^\\W_])(?:" + "|".join(f"(?P<l{n}>{words})" for n, words in enumerate(_LIMITS.values())) + ") $")
_UP_TO = "(<)"  # "hingga RM500" can be a limit, but it need not be
_OTHER_LIMITS = (  # in Chinese and Tamil, and those that stand behind the number
    (re.compile(r"(?:至少|不少于|最少|குறைந்தது|குறைந்தபட்சம்) ?$"), None, _GE),
    (re.compile(r"(?:最多|不超过|至多|அதிகபட்சம்|அதிகபட்சமாக) ?$"), None, _LE),
    (re.compile(r"(?<!不)(?:超过|多于|高于|大于) ?$"), None, ">"), (re.compile(r"(?:少于|低于|不到|小于) ?$"), None, "<"),
    (re.compile(r"(?:大约|大概|约|சுமார்|ஏறத்தாழ) ?$"), None, "~"), (re.compile(r"(?<![^\W_])(?:se)?hingga $"), None, _UP_TO),
    (None, re.compile(r" (?:atau lebih|(?:dan )?ke atas|or more|(?:and|or) (?:above|over|upwards?))(?![^\W_])|以上"), _GE),
    (None, re.compile(r" (?:atau kurang|(?:dan )?ke bawah|or (?:less|fewer|below)|and below)(?![^\W_])|以下"), _LE),
    (None, re.compile(r"-?(?:க்கும்?|ஐ)? ?(?:மேல்|மேற்பட்ட|அதிகமா)"), ">"),
    (None, re.compile(r"-?(?:க்கும்?|ஐ)? ?(?:குறைவா|குறைந்த|கீழ்)"), "<"),
)  # fmt: skip
_FITS = {("+>", ">"), ("+>", _GE), (_UP_TO, _LE)}  # 500+ is "over 500"
_MAY_LACK = {"", "~", _UP_TO}
_WORDS_BETWEEN = {
    "to": "hingga|sampai|sehingga|to|until|till|至|到|முதல்|kepada", "minus": "minus|tolak|kurang|less",
    "+": "plus|tambah|campur|dicampur",
    "x": "kali|times|darab|didarab|multiplied by", "of": "(?:out )?of(?: the)?|daripada|drpd", "=": "equals|sama dengan",
}  # fmt: skip
_BETWEEN = re.compile(
    rf" ?(?:(?P<sign>[-+/:*x=^÷~<>{_PM}{_NE}{_LE}{_GE}@])|"
    + "|".join(f"(?P<w{n}>{words})" for n, words in enumerate(_WORDS_BETWEEN.values()))
    + ") ?"
)
_AND = re.compile(r" (?:dan|and|hingga|to|with) ")
_FROM = re.compile(r"(?<![^\W_])(?:antara|between)(?: \w+| the ages of)? $")
_ONE_OP = {"*": "x", "÷": "/"}
_KEPT = set("-<>") | {_NE, _LE, _GE, _PM, "+", "~"}

# Languages in which 1.500 is 1500 and 10,5 is ten and a half.
_COMMA = frozenset(["id", "vi", "de", "fr", "es", "it", "pt", "nl", "ru", "tr", "pl", "uk",
                    "ro", "el", "da", "nb", "sv", "fi", "no", "cs", "hu"])
_LOCAL_MONTHS = {
    "fr": "janvier février mars avril mai juin juillet août septembre octobre novembre décembre",
    "de": "januar februar märz april mai juni juli august september oktober november dezember",
    "es": "enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre",
    "pt": "janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro",
    "ru": "января февраля марта апреля мая июня июля августа сентября октября ноября декабря",
    "tr": "ocak şubat mart nisan mayıs haziran temmuz ağustos eylül ekim kasım aralık",
}


def _local_dates(text: str, language: str) -> str:
    months = _LOCAL_MONTHS[language].split()
    if language == "tr":
        text = text.replace("i\u0307", "i")
    if language in ("fr", "pt"):
        text = re.sub(r"(?<!\d)([01]?\d|2[0-3]) ?h ?([0-5]\d)\b", r"\1:\2", text)
    pattern = rf"(?<![\d.,/])(\d{{1,2}})(?:er|\.)? (?:de )?({'|'.join(months)})\b(?: de(?= \d{{4}}))?"
    return re.sub(pattern, lambda m: m[1] + " " + _MONTHS[months.index(m[2])].split()[0], text)


_MONTHS_KNOWN = frozenset(["", "en", "ms", "ta", "zh", "id"])
_SWAPPED = re.compile(r"(?<![\d.,])(?:\d{1,3}(?:\.\d{3})+(?:,\d+)?|\d+,\d{1,2})(?!\d|[.,]\d)")
_SIDE = re.compile(
    r"(?<!kad )(?<![^\W_])(?:(?P<cr>cr|kt|(?:di|meng)?kredit(?:kan)?|credit(?:ed)?)"
    r"|(?P<dr>dr|dt|(?:di|men)?debit(?:kan)?|debit(?:ed)?))"
    r"(?![^\W_])(?! (?:card|note)s?)|(?P<cr2>வரவு|贷|貸)|(?P<dr2>பற்று|借)"
)
_NEXT_PART = re.compile(r"[,;.](?!\d)|(?<![^\W_])(?:dan|and|manakala|while|then|kemudian)(?![^\W_])")
_SIDE_BEHIND = re.compile(r" ?\(? ?(?:(?P<cr>cr|kt|kredit|credit)|(?P<dr>dr|dt|debit))(?![^\W_])(?! (?:card|note)s?)(?: ?\))?")
# The scripts whose names of currencies and units are all listed in numbers.py, so that a missing one says something.
_LISTED = re.compile(
    r"[a-z\N{LATIN SMALL LETTER A WITH GRAVE}-\N{LATIN SMALL LETTER Z WITH CARON}\N{TAMIL LETTER A}-\N{TAMIL LETTER HA}"
    r"\N{CJK UNIFIED IDEOGRAPH-4E00}-\N{CJK UNIFIED IDEOGRAPH-9FFF}]"
)
_DEGREES = re.compile(r"darjah|degree|டிகிரி|度")
# Letters written together with a number belong to it (90A, MH370), but not these.
_LETTERS_AHEAD = re.compile(r"(?<![a-z])([a-z]{1,3})-?$")
_LETTERS_BEHIND = re.compile(r"([a-z]{1,3})(?![a-z])")
_BESIDE_LEFT, _BESIDE_RIGHT = re.compile(r"([a-z]{1,3})[ -]?$"), re.compile(r"[ -]?([a-z]{1,3})(?![a-z])")
_NO_CODE = {"ke", "no", "bil", "se", "x", "rm", "st", "nd", "rd", "th", "hb", "an", "s", "hrs", "hr", "jam", "am", "pm"}
_COUNTED = (  # what Malay counts with "se": sepucuk surat, seorang saksi
    "orang|buah|ekor|helai|keping|batang|bilah|pucuk|biji|butir|bentuk|bidang|bungkus|botol|cawan|gelas|kotak|potong|ketul|kampit|naskhah"
    "|kali|unit|set|pasang|laras|kuntum|utas|tangkai|ulas|gulung|lembar|kaki|rangkap|baris|pinggan|mangkuk|tin|peti|beg|guni|kumpulan"
    "|jam|hari|minggu|bulan|tahun|minit|saat|malam|kilo|kilogram|gram|meter|kilometer|km|liter|sen|ringgit|puluh|belas|ratus|ribu|juta"
)
_DIGITS = {
    "0": "zero|nil|no|none|nothing|sifar|kosong|tiada|பூஜ்ய|零",
    "1": f"one|a|an|first|once|single|satu|se(?:{_COUNTED})|pertama|ஒரு|ஒன்|முதல்|一",
    "2": "two|second|twice|both|double|pair|dua|kedua[a-z-]*|berdua|இரண்ட|இரு|二|两|兩",
    "3": "three|third|thrice|triple|tiga|ketiga[a-z-]*|மூன்ற|三", "4": "four|fourth|empat|keempat[a-z-]*|நான்க|நாலு|四",
    "5": "five|fifth|lima|kelima[a-z-]*|ஐந்|五", "6": "six|sixth|enam|keenam[a-z-]*|ஆறு|六",
    "7": "seven|seventh|tujuh|ketujuh[a-z-]*|ஏழு|七", "8": "eight|eighth|lapan|kelapan[a-z-]*|delapan|எட்டு|八",
    "9": "nine|ninth|sembilan|kesembilan[a-z-]*|ஒன்பத|九",
}  # fmt: skip
_AS_WORD = {
    digit: re.compile(
        rf"(?<![^\W_])(?:{'|'.join(w for w in words.split('|') if w[0].isascii())})(?![^\W_])"
        r"(?! (?:belas|puluh|ratus|ribu|juta|hundred|thousand|million))|"
        + "|".join(w for w in words.split("|") if not w[0].isascii())
    )
    for digit, words in _DIGITS.items()
}


# Words for 1 that say which one it is. One that answers for the same word of the other text does not count anything.
_FIRST = re.compile(r"(?<![^\W_])(?:first|1st|pertama)(?![^\W_])|முதல்|第一")

_CJK = "一二三四五六七八九"
_TAMIL = {
    "10": "பத்து", "11": "பதினொ", "12": "பன்னிரண்", "13": "பதின்மூன்", "14": "பதினான்", "15": "பதினைந்",
    "16": "பதினாறு", "17": "பதினேழு", "18": "பதினெட்", "19": "பத்தொன்ப", "20": "இருபது",
    "30": "முப்பது", "40": "நாற்பது", "50": "ஐம்பது", "60": "அறுபது", "70": "எழுபது",
    "80": "எண்பது", "90": "தொண்ணூறு", "100": "நூறு", "1000": "ஆயிரம்",
}  # fmt: skip
for _n in (*range(10, 100), 100, 1000):
    _tens = "" if _n < 20 or _n > 99 else _CJK[_n // 10 - 1]
    _chinese = {100: "一?百", 1000: "一?千"}.get(_n) or _tens + "十" + (_CJK[_n % 10 - 1] if _n % 10 else "")
    _own = rf"(?<![{_CJK}十百千]){_chinese}(?![{_CJK}十百千])"
    _AS_WORD[str(_n)] = re.compile("|".join(filter(None, (_own, _TAMIL.get(str(_n))))))


@dataclass(frozen=True)
class _Amount:
    value: str
    signs: frozenset[str] = frozenset()
    money: str = ""
    unit: str = ""
    soft: str = ""  # a unit of time
    side: str = ""
    limit: str = ""  # said in words
    degree: bool = False
    code: tuple[str, str] = ("", "")  # letters written together with it
    near: tuple[str, str] = ("", "")  # letters before and behind it
    listed: bool = True
    word: bool = field(default=False, compare=False)  # it was written in words
    nights: bool = field(default=False, compare=False)  # 2 nights


@dataclass(frozen=True)
class _Date:
    day: int | None
    month: int
    year: int | None
    word: bool = False  # the name of the month can be another word


@dataclass(frozen=True)
class _Time:
    hour: int  # 0 to 11
    minute: int
    second: int | None = None  # None: not said
    half: int | None = None  # None: nobody says
    maybe: int | None = None  # said of the other end of a range only
    count: str = ""  # "3 hari 2 malam" are two nights
    full: bool = field(default=False, compare=False)  # written with its minutes


@dataclass(frozen=True)
class _Id:
    digits: str
    label: str = field(default="", compare=False)  # what the words beside it say that it is: "", phone or other


_Atom = _Amount | _Date | _Time | _Id
_Row = tuple[tuple[_Atom, ...], tuple[str, ...]]  # and what stands between them


def _as_a_time(match: re.Match[str]) -> str:
    return f"{match['by']} {match['h2']}:{match['m2']}" if match["by"] else f"{match['h']}:{match['m']}"


def _clock(hour: int, minute: int, second: int | None, half: int | None, by_24: bool = False, count: str = "") -> _Time:
    if half is None and (hour > 12 or hour == 0 or by_24):
        half = int(12 <= hour < 24)
    return _Time(hour % 12, minute, second, half, None, count)


_ASKED = re.compile(r"^(\W*)([sj])(?=\d{1,3}(?:[.:)\s]|$))")  # S1 and J1, the question and the answer of a statement: Q1, A1
_NUMBERED = re.compile(r"\W*([sqja])(\d{1,3})[.:)]\s+", re.I)
# "RM100 ke atas" is a limit, but "denda RM100 ke atas Syarikat X" says who pays it.
_UPON = re.compile(
    r"(?<= )ke atas(?= (?:[A-Z]|(?:mana-mana|setiap|syarikat|pihak|beliau|dia|mereka|saya|kami|orang|individu|pengarah|pemilik"
    r"|pesalah|tertuduh|defendan|plaintif|responden|pemohon|pembeli|penjual|peniaga|pemandu|majikan|pelanggan)\b))"
)


class _Line:
    """The expressions of a text."""

    def __init__(self, text: str, language: str | None = None) -> None:
        # May and March are also other words, but not with a capital letter beside a day.
        self.surely = {(int(m[1] or m[4]), _MONTH[(m[2] or m[3]).lower()]) for m in _CAPITAL.finditer(text)}
        text = _BY_24.sub(_as_a_time, folded(_UPON.sub("terhadap", " ".join(text.split()))))
        text = _ASKED.sub(lambda m: m[1] + {"s": "q", "j": "a"}[m[2]], text)
        self.language = (language or "").split("-")[0].lower()
        if self.language in _LOCAL_MONTHS:
            text = _local_dates(text, self.language)
        if self.language in _COMMA:
            text = _SWAPPED.sub(lambda m: m[0].replace(".", "").replace(",", "."), text)
        text, self.words = in_figures(text)
        self.text = text
        self.listed = len(_LISTED.findall(text)) * 2 >= sum(c.isalpha() for c in text)
        atoms = self._dates()
        atoms += self._hours(atoms)
        for one in figures(text):
            # Without its sign, which can be the "to" between it and a date.
            if all(one.end <= a or one.start >= b for a, b, _ in atoms):
                atoms.append(self._figure(one))
        atoms.sort(key=lambda a: a[:2])
        self.loose: Counter[str] = Counter()  # sides of the account that belong to no amount
        self.sides: list[str] = []  # those in a text without an amount, such as the heads of columns, in their order
        self.atoms = self._sides(atoms)
        moments = [m.lastgroup for m in _MOMENT.finditer(text) if all(m.end() <= a or m.start() >= b for a, b, _ in self.atoms)]
        self.moments = Counter(moments)
        self.rows = self._rows()
        self.known = (self.listed and self.language in _MONTHS_KNOWN) or self.language in _LOCAL_MONTHS
        self.times: list[tuple[tuple[int, int], bool, frozenset[str]]] = []  # hour and minute, whether the half is known, meaning
        self.names = self._names()

    def _names(self) -> Said:
        """What the names in the text and its expressions can mean: 8 pm is an evening and a night, 3 is a third."""
        taken = [(a, b) for a, b, _ in self.atoms]
        for a in [a for a, _, atom in self.atoms if isinstance(atom, _Time)]:  # 下午2点: the name before a time belongs to it
            ahead = _HALF_AHEAD.search(self.text, max(0, a - 12), a)
            taken += [(ahead.start(), a)] if ahead and self.text[ahead.start() : a].strip() else []
        out = names(self.text, taken)
        for match in re.finditer(_NAME, self.text):
            if all(match.end() <= a or match.start() >= b for a, b in taken):
                name = match["m"]
                sure = name not in _ALSO_WORDS and (len(name) > 3 or name in ("mei", "jun"))
                out.append((frozenset([f"month{_MONTH[name]}"]), sure or None))
        for a, b, atom in self.atoms:
            if isinstance(atom, _Amount) and len(atom.value) == 4:  # 1315 hrs, jam 2000
                ahead = self.text[max(0, a - 6) : a]
                atom = _read_as_time(atom) or atom if atom.soft == "hour" or ahead.endswith(("jam ", "pukul ", "pkl ")) else atom
            if isinstance(atom, _Date):
                out.append((frozenset([f"month{atom.month}"]), False))
            elif isinstance(atom, _Time):
                sharp = not atom.hour and not atom.minute
                early = {"am"} | ({"night"} if atom.hour < 6 else set()) | ({"midnight"} if sharp else set())
                late = {"pm"} | ({"night"} if atom.hour > 5 else set()) | ({"noon"} if sharp else set())
                said = [tags for tags, sure in names(self.text[a:b], []) if sure]  # "2 malam" can be two nights
                halves = {0: early, 1: late}.get(atom.half, early | late)
                self.times.append(((atom.hour, atom.minute), atom.half is not None, frozenset(halves).union(*said)))
            elif isinstance(atom, _Amount):
                out.append((frozenset([f"place{atom.value}"]), False))
                out += [(frozenset([f"unit{atom.soft}"]), True)] if _one_unit(atom) else []
        return out + [(frozenset([f"place{n}"]), False) for n in range(2, 11) if _AS_WORD[str(n)].search(self.text)]

    def _dates(self) -> list[tuple[int, int, _Atom]]:
        out: list[tuple[int, int, _Atom]] = []
        for form in _WRITTEN:
            for match in form.finditer(self.text):
                said = match.groupdict()
                month = _MONTH.get(said["m"]) or int(said["m"])
                day, year = (int(said[k]) if said.get(k) else None for k in ("d", "y"))
                free = all(match.end() <= a or match.start() >= b for a, b, _ in out)
                if free and month < 13 and (day is None or 0 < day < 32):
                    word = said["m"] in _ALSO_WORDS and year is None and (day, month) not in self.surely
                    out.append((*match.span(), _Date(day, month, year, word)))
        return out

    def _half(self, start: int, end: int, hour: int) -> tuple[int | None, int, bool, bool]:
        """The half of the day beside an hour, the end of what says it, whether it says for sure that this is a time, and whether
        something says so at all."""
        ahead, behind = _HALF_AHEAD.search(self.text, max(0, start - 12), start), _HALF.match(self.text, end)
        told = bool(ahead)
        if behind:
            latin = behind["am"] or behind["pm"] or ""
            told = told or latin[:1] + latin[-1:] in ("am", "a.", "pm", "p.") or bool(behind["midnight"] or behind["noon"])
            night = behind["night"] or behind["midnight"]
            return (0 if behind["am"] or (night and hour == 12) else 1), behind.end(), told, True
        if ahead and not ahead["told"]:
            return (0 if ahead["am"] else 1), end, True, True
        return None, end, told, told

    def _hours(self, taken: list) -> list[tuple[int, int, _Atom]]:
        """2 petang, 2 pm, pukul 2, 2 o'clock."""
        out: list[tuple[int, int, _Atom]] = []
        for match in _HOUR.finditer(self.text):
            hour = int(match["h"])
            if hour > 24 or any(match.start() < b and match.end() > a for a, b, _ in taken):
                continue
            word = _CLOCK_WORD.match(self.text, match.end())
            minute = 30 if word and word["half"] else int((word and word["min"]) or 0)
            half, end, told, some = self._half(match.start(), word.end() if word else match.end(), hour)
            if (some or word) and (hour < 13 or told):
                count = str(hour) if self._nights(match, told or word) else ""
                out.append((match.start(), end, _clock(hour, minute, None, half, count=count)))
        return out

    def _nights(self, match: re.Match[str], told: object) -> bool:
        """Whether "2 malam" stands behind a number of days or a word for how long. Alone, it is a time."""
        ahead = self.text[max(0, match.start() - 24) : match.start()]
        return not told and bool(_HOW_LONG.search(ahead)) and _HALF.match(self.text, match.end())["night"] is not None  # type: ignore[index]

    def _figure(self, one: Figure) -> tuple[int, int, _Atom]:
        text, start, end = self.text, one.start, one.end
        if one.kind == "date":
            day, month, year = one.parts
            day, month = (month, day) if month > 12 else (day, month)
            return start, end, _Date(day, month, year)
        if one.kind == "time":
            hour, minute, _ = one.parts
            second = int(one.value.split(":")[2]) if one.value.count(":") == 2 else None
            half, end, _, _ = self._half(start, end, hour)
            end = hours.end() if (hours := _HOURS_BEHIND.match(text, end)) else end
            return start, end, replace(_clock(hour, minute, second, half, text[start] == "0"), full=True)
        if one.kind == "id" or (len(one.value) > 8 and one.value.isdecimal() and not (one.money or one.unit or one.signs)):
            digits = "".join(filter(str.isdecimal, text[start:end])) or one.value
            return start, end, _Id(digits, _label(text[max(0, start - 40) : start], text[end : end + 30]))
        signs = {s for s in one.signs if s in _KEPT} | ({"+>"} if one.more else set())
        if "-" in signs and text.startswith("- ", start) and start == 0 and not one.money:
            signs.discard("-")  # an item of a list
        ahead, behind = _LETTERS_AHEAD.search(text, max(0, start - 5), start), _LETTERS_BEHIND.match(text, end)
        code = ["", ""]
        if ahead and not one.money and ahead[1] not in _NO_CODE and text[start - 1] != "-":
            code[0] = ahead[1]
        unit = None if one.money or one.unit else _BEHIND.match(text, end)
        if behind and not unit and not one.unit:
            code[1], end = "" if behind[1] in _NO_CODE else behind[1], behind.end()
        beside = _BESIDE_LEFT.search(text, max(0, start - 5), start), _BESIDE_RIGHT.match(text, one.end)
        near = tuple(m[1] if m else "" for m in beside)
        said = None if signs & {"<", ">", _LE, _GE, "~"} else _LIMIT.search(text, max(0, start - 30), start)
        limit = next((s for n, s in enumerate(_LIMITS) if said[f"l{n}"]), "") if said else ""
        if limit == "-":
            signs, limit = signs | {"-"}, ""
        soft = _SOFT_NAMES[unit[1]] if unit else "year" if _AGED.search(text, max(0, start - 20), start) else ""
        degree = text[end : end + 1] == "\N{DEGREE SIGN}"
        own = code[0], code[1]
        end = unit.end() if unit else end
        if not limit and not signs & {"<", ">", _LE, _GE, "~"}:
            for ahead, behind, sign in _OTHER_LIMITS:
                if ahead.search(text, max(0, start - 20), start) if ahead else behind.match(text, end):
                    limit = sign
                    break
        word = any(a >= start and b <= end for a, b in self.words)
        about = (degree, own, near, self.listed, word, bool(_NIGHTS.match(text, one.end)))
        return start, end, _Amount(one.value, frozenset(signs), one.money, one.unit, soft, one.side, limit, *about)

    def _sides(self, atoms: list) -> list[tuple[int, int, _Atom]]:
        """Debit or credit beside an amount. Every other word for it belongs to the nearest amount that has none, and is used
        once. The words between them, and the end of a part of the sentence, count as far."""
        out = []
        for start, end, atom in atoms:
            if isinstance(atom, _Amount) and not atom.side and (side := _SIDE_BEHIND.match(self.text, end)):
                closes = side[0].count("(") <= side[0].count(")")
                atom, end = replace(atom, side=side.lastgroup or ""), side.end() if closes else end
            out.append((start, end, atom))
        for word in _SIDE.finditer(self.text):
            if any(a <= word.start() < b for a, b, _ in out):
                continue
            side = (word.lastgroup or "")[:2]
            some = []
            for n, (a, b, one) in enumerate(out):
                if isinstance(one, _Amount) and (one.money or "." in one.value or len(one.value) > 2):
                    between = self.text[word.end() : a] if a >= word.end() else self.text[b : word.start()]
                    some.append((bool(one.side), len(between) + 50 * len(_NEXT_PART.findall(between)), n))
            if some and not min(some)[0]:
                a, b, one = out[min(some)[2]]
                out[min(some)[2]] = a, b, replace(one, side=side)
            elif some:
                self.loose[side] += 1
            else:
                self.sides.append(side)
        return out

    def _between(self, before: tuple[int, int, _Atom], after: tuple[int, int, _Atom]) -> tuple[str, _Atom]:
        """What joins two numbers, if anything does, and the second one without a sign that is this."""
        text, atom = self.text, after[2]
        gap = text[before[1] : after[0]]
        if isinstance(atom, _Amount) and not gap.strip() and (sign := text[after[0]]) in atom.signs:
            even = bool(gap) == (text[after[0] + 1] == " ")
            return (sign, replace(atom, signs=atom.signs - {sign})) if even else ("", atom)
        found = _BETWEEN.fullmatch(gap)
        if found and found["sign"]:
            return _ONE_OP.get(found["sign"], found["sign"]), atom
        if found:
            return next(op for n, op in enumerate(_WORDS_BETWEEN) if found[f"w{n}"]), atom
        if _AND.fullmatch(gap) and _FROM.search(text, 0, before[0]):
            return "to", atom
        return "", atom

    def _rows(self) -> list[_Row]:
        rows: list[tuple[list[_Atom], list[str]]] = []
        last = None
        for one in self.atoms:
            op, atom = self._between(last, one) if last else ("", one[2])
            if op:
                rows[-1][0].append(atom)
                rows[-1][1].append(op)
            else:
                rows.append(([atom], []))
            last = one
        return [(tuple(_shared(atoms, ops)), tuple(ops)) for atoms, ops in rows]


def _shared(atoms: list[_Atom], ops: list[str]) -> list[_Atom]:
    """RM500 to 600, 10 to 20 kg, 8.30 to 10.30 am: what one end of a range lacks is said at the other one."""
    for n, op in enumerate(ops):
        a, b = atoms[n], atoms[n + 1]
        if op not in ("-", "to"):
            continue
        if isinstance(a, _Amount) and isinstance(b, _Amount):
            if not (a.unit or b.unit) or (a.unit and b.unit):
                a, b = replace(a, money=a.money or b.money), replace(b, money=b.money or a.money)
            if not (a.money or b.money):
                a, b = replace(a, unit=a.unit or b.unit), replace(b, unit=b.unit or a.unit)
            a, b = replace(a, soft=a.soft or b.soft), replace(b, soft=b.soft or a.soft)
        elif isinstance(b, _Time) and isinstance(a, _Amount):
            a = _read_as_time(a) or a
        elif isinstance(a, _Time) and isinstance(b, _Amount):
            b = _read_as_time(b) or b
        if isinstance(a, _Time) and isinstance(b, _Time) and (a.half is None) != (b.half is None):
            if a.half is None and (a.hour, a.minute) < (b.hour, b.minute):
                a = replace(a, maybe=b.half)
            elif b.half is None and (a.hour, a.minute) < (b.hour, b.minute):
                b = replace(b, maybe=a.half)
        atoms[n], atoms[n + 1] = a, b
    return atoms


# Comparing ------------------------------------------------------------------------------------------------------------


def _read_as_time(one: _Amount) -> _Time | None:
    """10.30 without a word that says that it is a time, 2230, or 10 for ten o'clock."""
    if one.signs or one.money or one.unit or one.side or any(one.code) or one.soft not in ("", "hour"):
        return None
    if match := re.fullmatch(r"(\d{1,2})\.([0-5]\d)", one.value):
        hour, minute, by_24 = int(match[1]), int(match[2]), match[1][0] == "0"
    elif match := re.fullmatch(r"([01]\d|2[0-3])([0-5]\d)", one.value):
        hour, minute, by_24 = int(match[1]), int(match[2]), True
    elif re.fullmatch(r"\d{1,2}", one.value):
        hour, minute, by_24 = int(one.value), 0, False
    else:
        return None
    return _clock(hour, minute, None, None, by_24) if hour < 25 else None


def _same_time(a: _Time, b: _Time) -> bool:
    if (a.hour, a.minute, a.second) != (b.hour, b.minute, b.second):
        return False
    if a.half is not None and b.half is not None:
        return a.half == b.half
    if a.half is None and b.half is None:
        return True
    known, other = (a, b) if a.half is not None else (b, a)
    # The other one has to say it as well: at the other end of its range, or as a clock of 24 hours does with 10:15 and 12:30.
    clock = int(other.hour == 0) if other.full and other.hour in (0, 10, 11) else None
    return known.half == (other.maybe if other.maybe is not None else clock)


def _same_limit(a: _Amount, b: _Amount) -> bool:
    limits = []
    for one in (a, b):
        signs = one.signs - {"-"}
        limits.append((next(iter(signs), "") if len(signs) < 2 else str(sorted(signs))) or one.limit)
    one, other = limits
    if one == other or (one, other) in _FITS or (other, one) in _FITS:
        return True
    if not (a.listed and b.listed):
        return not one or not other  # a word for it can be one that is not listed
    return {one, other} <= _MAY_LACK


def _same_amount(a: _Amount, b: _Amount) -> bool:
    if a.value != b.value or ("-" in a.signs) != ("-" in b.signs) or not _same_limit(a, b):
        return False
    if (a.soft != b.soft and ((a.soft and b.soft) or (a.listed and b.listed))) or a.degree != b.degree:
        return False
    if a.side != b.side and ((a.listed and b.listed) or (a.side and b.side)):
        return False
    for at in (0, 1):
        if a.code[at] != b.code[at] and not (a.code[at] == b.near[at] or b.code[at] == a.near[at]):
            return False
    listed = a.listed and b.listed
    if a.unit != b.unit and (listed or (a.unit and b.unit)):
        return False
    return a.money == b.money or not (listed or (a.money and b.money))


def _same(a: _Atom, b: _Atom) -> bool:
    if isinstance(a, _Amount) and isinstance(b, _Amount):
        return _same_amount(a, b)
    if isinstance(a, _Time) and isinstance(b, _Time):
        return _same_time(a, b)
    if isinstance(b, _Amount):
        a, b = b, a
    if isinstance(a, _Amount) and isinstance(b, _Time):
        read = _read_as_time(a)
        return (a.nights and a.value == b.count) or (read is not None and _same_time(read, b))
    if isinstance(a, _Amount) and isinstance(b, _Date):
        return b.word and a.value == str(b.day)
    if isinstance(a, _Date) and isinstance(b, _Date):
        return (a.day, a.month, a.year) == (b.day, b.month, b.year)
    if isinstance(a, _Id) and isinstance(b, _Id):  # 601015143463 can be a card or a telephone in Malaysia
        return a.digits == b.digits or (a.label == b.label != "other" and _national(a.digits) == _national(b.digits))
    return a == b


def _national(digits: str) -> str:
    return "0" + digits[2:] if digits.startswith("60") and 10 < len(digits) < 13 else digits


_PHONE = re.compile(
    r"(?<![^\W_])(?:tel(?:efon|ephone)?|(?:di|men)elefon|phoned?|mobile|bimbit|h/?p|whatsapp|fa(?:x|ks)|sms|(?:di|meng)?hubungi|contact"
    r"|call(?:ed)?|dial(?:led)?|(?:men)?dail|talian|hotline)(?![^\W_])|தொலைபேசி|கைபேசி|电话|電話|手机|手機"
)
_NO_PHONE = re.compile(
    r"(?<![^\W_])(?:akaun|accounts?|a/c|acc|acct|kad|cards?|ic|nric|mykad|kp|k/p|pengenalan|identity|id|pasport|passport|rujukan|ref"
    r"|reference|siri|serial|resit|receipts?|invois|invoices?|cek|cheques?|check|kes|case|fail|file|laporan|report|repot|polisi|policy"
    r"|pesanan|orders?|pendaftaran|registration|lesen|licen[cs]e|cukai|tax|transaksi|transactions?|kod|code|pin|pelanggan|customer"
    r"|ahli|member|pekerja|staff|employee|bil|bill|kontrak|contract|bank)(?![^\W_])|கணக்கு|அட்டை|账|帳|卡|号码?|號碼?"
)
_A_NUMBER = re.compile(r"(?:(?<![^\W_])(?:no|nos|nombor|numbers?|num)\.?|[:#=]) ?$")


def _label(ahead: str, behind: str) -> str:
    """What the words nearest to a number say that it is: a telephone, something else, or nothing. "No." alone says that it is
    something, but not what."""
    ahead = re.split(r"\d{4}(?!.*\d{4})", ahead)[-1]
    phone, other = (max((m.end() for m in form.finditer(ahead)), default=0) for form in (_PHONE, _NO_PHONE))
    if phone or other:
        return "phone" if phone > other else "other"
    behind = re.split(r"\d{4}|[.,;:]", behind)[0]
    first = {name: m.start() for name, form in (("phone", _PHONE), ("other", _NO_PHONE)) if (m := form.search(behind))}
    return min(first, key=first.get) if first else "other" if _A_NUMBER.search(ahead) else ""  # type: ignore[arg-type]


# page 1/3, page 1 of 3; a - between two numbers is a range or a subtraction, the words for these are not the same
_LIKE = {frozenset(("/", "of")), frozenset(("-", "to")), frozenset(("-", "minus"))}


def _same_row(a: _Row, b: _Row) -> bool:
    if len(a[0]) != len(b[0]):
        long, short = (a, b) if len(a[0]) > len(b[0]) else (b, a)
        return len(short[0]) == 1 and long[1] == ("/",) and _as_date(long[0], short[0][0])
    ops = all(x == y or frozenset((x, y)) in _LIKE for x, y in zip(a[1], b[1], strict=True))
    return ops and all(map(_same, a[0], b[0]))


def _as_date(parts: tuple[_Atom, ...], date: _Atom) -> bool:
    """5/12 for 5 December, 12/2026 for December 2026."""
    if not isinstance(date, _Date) or None not in (date.day, date.year):
        return False
    wanted = (date.month, date.year) if date.day is None else (date.day, date.month)
    said = [p.value.lstrip("0") for p in parts if isinstance(p, _Amount) and p == _Amount(p.value, near=p.near, listed=p.listed)]
    return said == [str(v) for v in wanted]


def _without_partner(mine: list[_Row], theirs: list[_Row]) -> tuple[list[_Row], list[_Row]]:
    others = Counter(theirs)
    rest = []
    for row in mine:  # most of them are the same
        if others[row]:
            others[row] -= 1
        else:
            rest.append(row)
    left = list(others.elements())
    partner: dict[int, int] = {}
    fits = [[m for m, other in enumerate(left) if _same_row(row, other)] for row in rest]

    def find(n: int, tried: set[int]) -> bool:
        for m in fits[n]:
            if m not in tried:
                tried.add(m)
                if m not in partner or find(partner[m], tried):
                    partner[m] = n
                    return True
        return False

    alone = [row for n, row in enumerate(rest) if not find(n, set())]
    return alone, [row for m, row in enumerate(left) if m not in partner]


def _apart(rows: list[_Row], others: list[_Row], months_known: bool) -> list[_Row]:
    """Rows that another language can say without what joins them ("10 of the 20 people"), as single numbers, unless the other
    text has the same numbers in another row. The same for a date when the names of the months are not known here."""
    out: list[_Row] = []
    for row in rows:
        twin = any(Counter(map(_bare, row[0])) == Counter(map(_bare, other[0])) for other in others if len(other[0]) > 1)
        if "of" in row[1] and len(row[1]) == 1 and not twin:
            out += [((atom,), ()) for atom in row[0]]
        elif not months_known and len(row[0]) == 1 and isinstance(row[0][0], _Date):
            out += [((_Amount(str(v)),), ()) for v in (row[0][0].day, row[0][0].year) if v is not None]
        else:
            out.append(row)
    return out


def _bare(atom: _Atom) -> str:
    return atom.value if isinstance(atom, _Amount) else repr(atom)


def _bare_digit(atom: _Atom) -> bool:
    return isinstance(atom, _Amount) and atom.value in _AS_WORD and not (atom.signs or atom.money or atom.unit or any(atom.code))


def _one_unit(one: _Atom) -> bool:
    plain = isinstance(one, _Amount) and not (one.signs or one.limit or one.side)
    return plain and one.value == "1" and one.soft not in ("", "second")


def _counted(rows: list[_Row], own: _Line, other: _Line) -> list[_Row]:
    """Without 12 noon and 12 midnight, for each of which the other text has the word alone, once for each word, and without
    1 hour, 1 day and so on, which were compared with "an hour" and "a day" by their names."""
    left, out = Counter(other.moments), []
    for row in rows:
        one = row[0][0]
        if len(row[0]) == 1 and own.known and other.known and _one_unit(one):
            continue
        if len(row[0]) == 1 and isinstance(one, _Time) and (one.hour, one.minute, one.second) == (0, 0, None):
            name = {0: "midnight", 1: "noon"}.get(one.half, "")  # type: ignore[arg-type]
            if left[name] > 0:
                left[name] -= 1
                continue
        out.append(row)
    return out


def _said_in_words(rows: list[_Row], own: _Line, other: _Line) -> bool:
    """Whether the other text has words for all of these digits: five for 5. Each word answers for one."""
    digits: dict[str, list[_Amount]] = {}
    for atoms, _ in rows:
        atom = atoms[0]
        if len(atoms) > 1:
            return False
        if _bare_digit(atom):
            digits.setdefault(atom.value, []).append(atom)
        else:
            return False
    for digit, some in digits.items():
        words = list(_AS_WORD[digit].finditer(other.text))
        needed = len(some)
        if digit == "1":
            places = [word for word in words if _FIRST.match(other.text, word.start())]
            used = places[: len(_FIRST.findall(own.text))]
            words = [word for word in words if word not in used]
            # "seorang" and "an" of the own text answer for one of them each: 1 letter to an officer.
            others = [w for w in _AS_WORD["1"].finditer(own.text) if not (w[0].isdigit() or _FIRST.match(own.text, w.start()))]
            needed += sum(not _unit_follows(own.text, w.end()) for w in others)
        if digit in "01":  # "a house" and "sebuah": these words say much else
            if own.known and other.known:  # "an hour" was compared by its name
                words = [word for word in words if not _unit_follows(other.text, word.end())]
            if len(words) < needed or (digit == "1" and _beside_the_point(own.text, other.text, words)):
                return False
            continue
        if len(words) < len(some) + len(_AS_WORD[digit].findall(own.text)):
            return False
        for one in some:
            if one.soft and one.listed and other.listed and not any(_soon(other.text, word.end(), one.soft) for word in words):
                return False
    return True


_RELATION = re.compile(  # "of" is none: a copy of
    r"(?<![^\W_])(?:at|in|on|to|from|with|by|for|into|near|under|kepada|di|ke|dari|daripada|dengan|dalam|oleh|pada|untuk|bagi)(?![^\W_])"
)


def _beside_the_point(own: str, other: str, words: list[re.Match[str]]) -> bool:
    """Whether the words for 1 only count something else: "accounts at a bank" for "1 akaun di bank". What is counted stands in
    front of the relation in the one, and behind it in the other."""
    ones = [
        len(_RELATION.findall(own, one.end()))
        for one in re.finditer(r"(?<![\w.,/:-])1(?![\w/:-]|[.,]\d)", own)
        if not re.search(rf"{_RELATION.pattern}\W*$", own[: one.start()])
    ]
    away = [
        len(_RELATION.findall(other, word.end())) if re.search(rf"{_RELATION.pattern}\W*$", other[: word.start()]) else 99
        for word in words
    ]
    ones.sort(reverse=True)
    away.sort(reverse=True)
    return any(a < one for one, a in zip(ones, away, strict=False))


def _unit_follows(text: str, at: int) -> bool:
    return any(word.strip(".,;:()") in _SOFT_NAMES for word in text[at : at + 30].split()[:1])


def _soon(text: str, at: int, soft: str) -> bool:
    """Whether a unit of time comes within the next words."""
    return any(_SOFT_NAMES.get(word.strip(".,;:()")) == soft for word in text[at : at + 60].split()[:3])


def _sum(row: _Row) -> bool:
    """Whether a row has an amount that is one in every language: with a currency, decimals or many digits."""
    return any(isinstance(atom, _Amount) and (atom.money or "." in atom.value or len(atom.value) > 4) for atom in row[0])


def _in_words(row: _Row) -> bool:
    return all(isinstance(atom, _Amount) and atom.word for atom in row[0])


def _unanswered(one: _Line, other: _Line) -> bool:
    """Whether a text names a day, a month, a part of the day, a place in a row or a half more often than the other one has it."""
    here, there = one.names + _times(one, other), other.names + _times(other, one)
    for tags in {tags for tags, sure in one.names if sure}:
        said = sum(sure is not None and not tags.isdisjoint(some) for some, sure in here)
        if said > sum(not tags.isdisjoint(some) for some, _ in there):
            return True
    return False


def _times(one: _Line, other: _Line) -> Said:
    """What the times of a text mean. 10:15 without its half of the day means what the same time in the other text does."""
    out: Said = []
    for at, known, tags in one.times:
        same = [(sure, some) for when, sure, some in other.times if when == at]
        if not known and same:
            tags = next((some for sure, some in same if sure), tags)
        sharp = tags & {"noon", "midnight"}
        if at == (0, 0) and len(sharp) == 1 and other.moments[min(sharp)]:  # 12 am for "midnight" answers for no other night
            tags = sharp
        out.append((tags, False if known or same else None))
    return out


def same_around(
    source: str, was: list[tuple[int, int]], text: str, now: list[tuple[int, int]], language: str | None = None
) -> bool:
    """Whether the expressions that the parts at these places belong to are the same in both texts (RM500 is not in RM500 000),
    and whether the second one has none of them more often: a balance that is said twice can be two."""

    def rows(whole: str, places: list[tuple[int, int]], language: str | None = None) -> tuple[_Line, list[_Row]]:
        rest = whole
        for start, end in sorted(places, reverse=True):
            rest = f"{rest[:start]} … {rest[end:]}"
        line = _Line(whole, language)
        return line, list((Counter(line.rows) - Counter(_Line(rest, language).rows)).elements())

    (a, mine), (b, theirs) = rows(source, was), rows(text, now, language)
    often = [[sum(_same_row(row, one) for one in line.rows) for line in (a, b)] for row in mine]
    if any(there > here and ((a.known and b.known) or _sum(row)) for row, (here, there) in zip(mine, often, strict=True)):
        return False
    mine, theirs = _without_partner(mine, theirs)
    mine, theirs = _without_partner(_apart(mine, theirs, b.known), _apart(theirs, mine, a.known))
    return not mine and not theirs


def numbers_differ(source: str, translated: str, language: str | None = None) -> bool:
    """"language" is that of the translation, for some write 1.500,50."""
    asked = _NUMBERED.match(source), _NUMBERED.match(translated)
    if asked[0] and asked[1]:  # Q12: 9 am is no time by itself
        one, other = (("s" if m[1].lower() in "sq" else "j", int(m[2])) for m in asked if m)
        if one != other:
            return True
        source, translated = source[asked[0].end() :], translated[asked[1].end() :]
    a, b = _Line(source), _Line(translated, language)
    if a.known and b.known and (a.loose != b.loose or _unanswered(a, b) or _unanswered(b, a)):
        return True
    if a.sides != b.sides and len(a.sides) == len(b.sides):  # a debit became a credit
        return True
    mine, theirs = _without_partner(a.rows, b.rows)
    if not mine and not theirs:
        return False
    # Words for numbers in a language that is not listed cannot be found, so there only figures count.
    mine = [row for row in mine if b.known or not _in_words(row)]
    theirs = [row for row in theirs if a.known or not _in_words(row)]
    mine, theirs = _without_partner(_apart(mine, theirs, b.known), _apart(theirs, mine, a.known))
    mine, theirs = _counted(mine, a, b), _counted(theirs, b, a)
    return bool(mine and theirs) or not (_said_in_words(mine, a, b) and _said_in_words(theirs, b, a))
