"""One way to read numbers for every comparison: two speech models, a scan and its hidden text, a picture and typed text, a source
and its translation (figures.py). Two different amounts never compare as the same. The same amount in another style does, as far
as the style is certain. A style that can be read in two ways counts as different. The rules (contract section 36):

Sign      A minus is the same before and after, on both sides of the currency, with a space or without: -RM5, RM-5, RM5-, 5 MYR-,
          5- MYR. So are brackets around an amount with a currency, sen or thousands: (RM5), (5.00). (5) may be only a remark, so
          it is neither 5 nor -5. At the end of a text a minus may stand after a space; before a word that is a pause. /- and .-
          behind an amount say "no sen". + < > ~ and the like count too; 5+ is not +5, but 5.00+ is +5.00.
Sides     CR and KT, DR and DT, before or after the amount. They are no signs: whether DR is a minus depends on the account.
Currency  RM, MYR and ringgit are one, before or after the amount; so are US$ and USD, S$ and SGD. $ alone is none of them.
Decimals  10.5 is 10.50 with a currency, a unit, percent or thousands. Alone it is not: section 5.1 is not 5.10. x.00 is x.
Thousands 1,000 1'000 1.000,00 1,00,000 and, with a currency or in two groups, 1 000. 1.000 can be read in two ways.
Words     Percent, units of measure and ribu, juta, thousand, million are part of the number: RM5 ribu is RM5,000.
No amount Dates, times, phone numbers, numbers of identity cards, accounts and cards have no sign and no decimals. How they
          are grouped does not count: 5/3/2024 is 05-03-2024, 012-345 6789 is +60123456789. A time with a dot needs a word that
          says so."""

from __future__ import annotations

import re
import unicodedata
from bisect import bisect_left, bisect_right
from collections.abc import Iterable
from dataclasses import dataclass
from decimal import Decimal
from itertools import accumulate

_DASHES = "\N{HYPHEN}\N{NON-BREAKING HYPHEN}\N{FIGURE DASH}\N{EN DASH}\N{EM DASH}\N{HORIZONTAL BAR}\N{MINUS SIGN}" + (
    "\N{HYPHEN BULLET}\N{MODIFIER LETTER MINUS SIGN}\N{HEAVY MINUS SIGN}\N{ARMENIAN HYPHEN}\N{HEBREW PUNCTUATION MAQAF}"
)
_ALIKE = str.maketrans(dict.fromkeys(_DASHES, "-") | {
    "\N{FRACTION SLASH}": "/", "\N{DIVISION SLASH}": "/", "\N{RIGHT SINGLE QUOTATION MARK}": "'", "\N{MULTIPLICATION SIGN}": "x",
    "\N{TILDE OPERATOR}": "~", "\N{RATIO}": ":", "\N{HEAVY PLUS SIGN}": "+", "\N{ARABIC DECIMAL SEPARATOR}": ".",
    "\N{ARABIC THOUSANDS SEPARATOR}": ",", "\N{ARABIC COMMA}": ",", "\N{ARABIC PERCENT SIGN}": "%",
})  # fmt: skip
_TWO_SIGNS = (
    ("<=", "\N{LESS-THAN OR EQUAL TO}"), (">=", "\N{GREATER-THAN OR EQUAL TO}"), ("+/-", "\N{PLUS-MINUS SIGN}"),
    ("!=", "\N{NOT EQUAL TO}"), ("=/=", "\N{NOT EQUAL TO}"), ("<>", "\N{NOT EQUAL TO}"),
)  # fmt: skip
# Whoever writes an amount can put its sign between the currency and the number, so all currencies have to be known (ISO 4217).
_CODES = (  # noqa: SIM905
    "aed afn all amd ang aoa ars aud awg azn bam bbd bdt bgn bhd bif bmd bnd bob bov brl bsd btn bwp byn bzd cad cdf che chf chw "
    "clf clp cny cop cou crc cup cuc cve czk djf dkk dop dzd egp ern etb eur fjd fkp gbp gel ghs gip gmd gnf gtq gyd hkd hnl hrk "
    "htg huf idr ils inr iqd irr isk jmd jod jpy kes kgs khr kmf kpw krw kwd kyd kzt lak lbp lkr lrd lsl lyd mad mdl mga mkd mmk "
    "mnt mop mru mur mvr mwk mxn mxv myr mzn nad ngn nio nok npr nzd omr pab pen pgk php pkr pln pyg qar ron rsd rub rwf sar sbd "
    "scr sdg sek sgd shp sle sll sos srd ssp stn svc syp szl thb tjs tmt tnd top try ttd twd tzs uah ugx usd usn uyi uyu uyw uzs "
    "ved ves vnd vuv wst xaf xag xau xcd xcg xdr xof xpd xpf xpt xsu xua yer zar zmw zwg zwl rmb cnh btc eth usdt rm rs rp tk kr "
    "ringgit dollar dollars rupee rupees rupiah baht peso pesos yen yuan won dong dirham dirhams riyal riyals rial dinar taka "
    "euro euros pound pounds franc francs lira"
).split()
_SYMBOL = (
    "[$\N{CENT SIGN}\N{POUND SIGN}\N{CURRENCY SIGN}\N{YEN SIGN}\N{THAI CURRENCY SYMBOL BAHT}"
    "\N{EURO-CURRENCY SIGN}-\N{BITCOIN SIGN}]"
)
_MONEY = rf"(?:(?<![^\W\d_一-鿿])(?:{'|'.join(sorted(_CODES, key=len, reverse=True))})\.?|[a-z]{{0,3}}{_SYMBOL})"
_MAYBE = rf"(?:{_MONEY} ?)?"
_BEFORE = "+~\N{PLUS-MINUS SIGN}\N{MINUS-OR-PLUS SIGN}\N{ALMOST EQUAL TO}<>\N{NOT EQUAL TO}\N{LESS-THAN OR EQUAL TO}" + (
    "\N{GREATER-THAN OR EQUAL TO}\N{SQUARE ROOT}\N{ASYMPTOTICALLY EQUAL TO}\N{APPROXIMATELY EQUAL TO}\N{INCREMENT}"
)
_DIVIDED = "/:*=^\N{DIVISION SIGN}"
_AT_AN_END = r"(?=$|[\s.,;:!?)\"'|])"
# Group 1 is what counts.
_COUNTS = (
    re.compile(r"(?<=\d)([^\w\s])(?=\d)"),  # 8.5, 12:03, 4(2), 5-6
    re.compile(rf"([{_BEFORE}])(?= ?{_MAYBE}[-+]?\.?\d)"),  # <500, ~ RM 500
    re.compile(rf"(?<![\w)\]\-])(-)(?= ?{_MAYBE}\.?\d)"),  # -500, - RM 500
    re.compile(rf"(?<=\d)(-)(?= ?{_MONEY} ?\.?\d)"),  # RM500-RM600
    re.compile(rf"{_MONEY} ?(-)(?= ?\.?\d)"),  # RM-500, USD -500
    re.compile(r"(?<=[^\W\d_a-z])(-)(?=\.?\d)"),  # the names of money in other scripts cannot all be listed
    re.compile(rf"(?<=\d)([-+]){_AT_AN_END}"),  # 500-, 500+
    re.compile(rf"\d ?{_MONEY}([-+]){_AT_AN_END}"),  # 500 MYR-
    re.compile("(?<=\\d) ?([\N{DEGREE SIGN}\N{PRIME}])"),
    re.compile(rf"(?<=[\d%]) ?([{_DIVIDED}])(?= ?{_MAYBE}[-+]?\.?\d)"),  # 1 / 2, 1: 2
    re.compile(rf"(\()(?= ?{_MAYBE}-?\.?\d[\d.,' ]*[%‰]? ?\))"),  # (500) is a loss in a table of accounts
)
_AHEAD = re.compile(rf"([-(+{_BEFORE}])( ?{_MONEY} ?)(?=\.?\d)")  # -RM500 is RM-500
_NUMBER = re.compile(rf"(?<!\d)\d+(?:[.,']\d+)*|(?<![\w.)\]])\.\d+|{_MONEY} ?-? ?(?<!\brs)(?<!\brp)(?P<part>\.\d\d?(?!\d))")
_THOUSANDS = re.compile(r"[1-9]\d{0,2}(?:(?:,\d{3})+|(?:'\d{3})+)(?:\.\d+)?|[1-9]\d?(?:,\d\d)+,\d{3}(?:\.\d+)?")  # also 1,00,000
_WITH_COMMA = re.compile(r"(?:[1-9]\d{0,2}(?:[.']\d{3})+|\d{4,}),\d{1,2}")  # 1.000,00 and 1000,00 can be read in one way only
_WITH_SPACES = re.compile(r"[1-9]\d{0,2}((?: \d{3})+)(?:\.\d{1,2})?(?![\d':]|[-.,/]\d)")
_POWER = re.compile(r"(?<=\d)([⁺⁻]?[⁰¹²³⁴-⁹]+)")
_LONG_DASH = re.compile("\N{EM DASH}|\N{SMALL EM DASH}")
_AMOUNT = re.compile(rf"{_MONEY}?\.?\d")
_MONEY_LAST = re.compile(rf"{_MONEY}$")

# The currencies that people here write in more than one way. Codes that are also words (kes, try, all) are left to themselves.
_SAME_MONEY = {
    "rm": "rm myr ringgit ரிங்கிட் 令吉 林吉特 马币 馬幣 ริงกิต রিঙ্গিত रिंगित リンギット 링깃 رينغيت رنجيت",
    "usd": "usd us$ அமெரிக்க_டாலர் 美元 美金", "sgd": "sgd s$ sg$ 新元 新币 新幣", "$": "$ dollar dollars dolar டாலர்",
    "idr": "idr rp rupiah", "eur": "eur € euro euros யூரோ 欧元", "gbp": "gbp £", "thb": "thb ฿ baht บาท 泰铢",
    "inr": "inr ₹", "rupee": "rupee rupees rs ரூபாய்", "php": "php ₱", "cny": "cny rmb yuan 人民币", "jpy": "jpy yen",
    "krw": "krw ₩", "vnd": "vnd ₫", "aud": "aud a$ au$", "hkd": "hkd hk$", "twd": "twd nt$", "bnd": "bnd b$", "nzd": "nzd nz$",
    "bdt": "bdt ৳", "chf": "chf", "pkr": "pkr", "lkr": "lkr", "npr": "npr", "mmk": "mmk", "aed": "aed", "qar": "qar", "¥": "¥",
}  # fmt: skip
_UNITS = {
    "%": "% percent per_cent pct peratus persen சதவீதம் சதவிகிதம் விழுக்காடு", "‰": "‰",
    "kg": "kg kgs kilogram kilograms kilogramme kilogrammes kilo kilos கிலோ கிலோகிராம் 公斤 千克",
    "g": "g gm gram grams gramme grammes கிராம் 克", "mg": "mg milligram milligrams miligram மில்லிகிராம் 毫克",
    "t": "tonne tonnes tan ton tons டன் 吨", "km/h": "km/h km/j kmh kmj kph kmph",
    "km": "km kms kilometre kilometres kilometer kilometers கிலோமீட்டர் கிமீ 公里",
    "cm": "cm sentimeter centimetre centimetres centimeter centimeters சென்டிமீட்டர் செமீ 厘米",
    "mm": "mm milimeter millimetre millimetres millimeter millimeters மில்லிமீட்டர் மிமீ 毫米",
    "m": "m metre metres meter meters மீட்டர் 米",
    "ml": "ml mililiter millilitre millilitres milliliter milliliters மில்லிலிட்டர் 毫升",
    "l": "l litre litres liter liters ltr லிட்டர் 公升 升",
}  # fmt: skip
_TIMES = {
    "ribu": 3, "thousand": 3, "ஆயிரம்": 3, "千": 3, "juta": 6, "million": 6, "millions": 6, "மில்லியன்": 6, "bilion": 9,
    "billion": 9, "பில்லியன்": 9, "miliar": 9, "trilion": 12, "trillion": 12, "lakh": 5, "lakhs": 5, "லட்சம்": 5, "இலட்சம்": 5,
    "crore": 7, "கோடி": 7, "万": 4, "萬": 4, "亿": 8, "億": 8, "百": 2,
}  # fmt: skip
_BEHIND_MONEY = {"k": 3, "m": 6, "mn": 6, "mil": 6, "bn": 9, "b": 9}  # RM5k, RM2.5m: written together with the number
_SIDES = {"cr": "cr", "kt": "cr", "dr": "dr", "dt": "dr"}


def _by_name(names: dict[str, str]) -> dict[str, str]:
    return {name.replace("_", " "): key for key, some in names.items() for name in some.split()}


def _names(names: Iterable[str], latin: bool) -> str:
    """A Latin name has to be a whole word. In other scripts an ending or the next word can follow without a space."""
    some = [n for n in names if (n[-1].isascii() and n[-1].isalpha()) == latin]
    return "|".join(re.escape(name) for name in sorted(some, key=len, reverse=True))


def _behind(names: Iterable[str]) -> re.Pattern[str]:
    names = list(names)
    return re.compile(rf" ?((?:{_names(names, True)})(?![a-z\d])|(?:{_names(names, False)}))")


_NAMED, _MEASURED = _by_name(_SAME_MONEY), _by_name(_UNITS)
_MONEY_LEFT = re.compile(rf"((?<![^\W\d_一-鿿])(?:{_names(_NAMED, True)})|(?:{_names(_NAMED, False)}))\.?$")
_MONEY_RIGHT, _UNIT_RIGHT, _TIMES_RIGHT = _behind(_NAMED), _behind(_MEASURED), _behind(_TIMES)
_MONEY_AFTER = re.compile(rf"[-+]?{_MONEY_RIGHT.pattern}")
_SIDE_LEFT = re.compile(r"(?<![^\W_])(cr|dr|dt|kt)[.:]?$")
_SIDE_RIGHT = re.compile(r" ?(cr|dr|dt|kt)(?![^\W_])")
_SHORT_TIMES = re.compile(rf"({'|'.join(sorted(_BEHIND_MONEY, key=len, reverse=True))})(?![^\W_])")
_NO_SEN = re.compile(rf"(?:[/.,]-{{1,2}}|/=){_AT_AN_END}")
_SIGN_RIGHT = re.compile(rf"([-+]){_AT_AN_END}")
_LAST_SIGN = re.compile(r" -(?=$|[.,;)|])")
_CLOSED = re.compile(r" ?\)")
_NEXT_NUMBER = re.compile(rf" ?(?:[-+(] ?)?{_MAYBE}(?:[-+(] ?)?(\.?\d[\d.,']*)")
_SEN = re.compile(r"\.\d\d$")
_BULLET = re.compile(r"(?:^|[^\W\d] |[^\w )] ?)(-) ?$")
_PER_CENT = "百分之"

_ALONE, _ENDED = r"(?<![\w/:-])(?<!\d[.,])", r"(?![\w/:]|[-.,]\d)"  # not a part of something longer
_BESIDE, _BEFORE_NEXT = r"(?<![\w/:])(?<!\d[.,])", r"(?![\w/:]|[.,]\d)"  # but maybe one end of a range
_PHONE = re.compile(rf"{_ALONE}(?:\(?\+? ?60\)?[- ]?|\(?0)\(?[1-9]\d?\)?[- ]?\d{{3,4}}[- ]?\d{{4}}{_ENDED}")
_LONG_NUMBER = re.compile(
    rf"{_ALONE}(?:\d{{6}}([- ])\d{{2}}\1\d{{4}}|\d{{4}} \d{{4}} \d{{4}} \d{{4}}|\d+(?:-\d+){{2,}}"
    rf"|(?:(?<=akaun )|(?<=account )|(?<=acc )|(?<=a/c )|(?<=no )|(?<=no\. )|(?<=no: ))\d{{3,6}}(?: \d{{3,6}}){{2,}}){_ENDED}"
)
_DAY_FIRST = re.compile(rf"{_BESIDE}(\d{{1,2}})([-/.])(\d{{1,2}})\2(\d{{4}}|\d{{2}}){_BEFORE_NEXT}")
_YEAR_FIRST = re.compile(rf"{_BESIDE}(\d{{4}})([-/.])(\d{{1,2}})\2(\d{{1,2}}){_BEFORE_NEXT}")
_CLOCK = re.compile(rf"{_BESIDE}([01]?\d|2[0-4])([:.])([0-5]\d)(?:\2([0-5]\d))?(?![\d/:]|[.,]\d)")
_HALF = re.compile(
    r" ?(?:(am|a\.m|pagi|subuh)|(pm|p\.m|petang|ptg|malam|tengah ?hari|tgh ?hari)|hrs?|hours|jam)(?![^\W_])"
)
_CLOCK_AHEAD = re.compile(r"(?<![^\W_])(?:pukul|jam|pkl) $")


@dataclass
class Figure:
    """A number with everything that belongs to it, at start..end of the text."""

    start: int
    end: int
    value: str = ""
    kind: str = "number"  # or date, time, id
    signs: str = ""  # one minus for every way to write it
    side: str = ""
    money: str = ""
    unit: str = ""
    more: bool = False  # 500+
    range: bool = False  # its minus is the "to" between two numbers
    parts: tuple[int | None, ...] = ()  # day, month, year; or hour, minute, half of the day

    def key(self) -> str:
        """The same for every way to write the same."""
        text = self.signs + self.side + self.money + self.value + self.unit + "+" * self.more
        return "".join(c if c.isalnum() else _keep(c) for c in text)


# A sign that is known to count is moved to a plane of characters that no text has. Those of another one stand for the words that
# belong to an amount whose first word says it all, so that "ringgit" in "500 ringgit" is no word that "RM500" lacks.
_PLANE, _AFTER, _MOST = 0x100000, 0xF0000, 0xFF00


def _keep(sign: str) -> str:
    return chr(_PLANE + ord(sign)) if ord(sign) < _MOST and unicodedata.category(sign)[0] in "PS" else sign


def kept(char: str) -> str | None:
    """The sign that this character stands for, in what "signed" returns."""
    return chr(ord(char) - _PLANE) if _PLANE < ord(char) < _PLANE + _MOST else None


def _rest(key: str) -> str:
    return "".join(chr(_AFTER + ord(kept(c) or c)) for c in key if ord(kept(c) or c) < _MOST)


def belongs(char: str) -> bool:
    """Whether this stands for a word that belongs to the amount in front of it."""
    return _AFTER < ord(char) < _AFTER + _MOST


def without_rest(text: str) -> str:
    return "".join(c for c in text if not belongs(c))


def _style(raw: str, sure: bool = False, money: str = "") -> str:
    """A number in one style. "sure": with a currency, a unit or percent, so that it can only be an amount."""
    grouped = bool(_THOUSANDS.fullmatch(raw))
    if grouped:
        raw = raw.replace(",", "").replace("'", "")
    elif _WITH_COMMA.fullmatch(raw):
        raw, grouped = raw.replace(".", "").replace("'", "").replace(",", "."), True
    elif money and re.fullmatch(r"[1-9]\d{0,2}(?:\.\d{3})+", raw) and (raw.count(".") > 1 or money in ("idr", "vnd")):
        raw = raw.replace(".", "")
    elif money and re.fullmatch(r"\d+,\d\d", raw):
        raw = raw.replace(",", ".")
    if raw.startswith("."):
        raw = "0" + raw
    if not re.fullmatch(r"\d+\.\d+", raw):
        return (raw.lstrip("0") or "0") if sure and raw.isdecimal() else raw
    whole, part = raw.split(".")
    if part == "00":
        return (whole.lstrip("0") or "0") if sure else whole
    in_two_ways = len(part) == 3 and len(whole) < 4 and whole.strip("0") and not grouped  # 1.500
    if (sure or grouped or len(whole.lstrip("0")) > 3) and not in_two_ways:
        whole, part = whole.lstrip("0") or "0", part.rstrip("0")
    return f"{whole}.{part}" if part else whole


def _apart(char: str, before: str) -> str:
    """2½ is not 21/2, and 5 with a one in a circle is not 51."""
    fraction = unicodedata.decomposition(char).startswith("<fraction>")
    return f" {char}" if before and (fraction or (unicodedata.category(char) == "No" and before.isdecimal())) else char


def _long_dash(match: re.Match[str]) -> str:
    """A pause in writing, but between two numbers it is a range, and right before a number a minus."""
    text, at = match.string, match.start()
    if not _AMOUNT.match(text, at + 1):
        return ""
    before = text[:at]
    return "-" if not before[-1:].isalpha() or _MONEY_LAST.search(before) else ""


def folded(text: str) -> str:
    """Without case and width, with one form of each sign and the digits of all scripts as 0 to 9."""
    text = _POWER.sub(r"^\1", text)
    text = "".join(_apart(c, text[n - 1] if n else "") for n, c in enumerate(text))
    text = _LONG_DASH.sub(_long_dash, text.casefold())
    text = unicodedata.normalize("NFKC", text).casefold().translate(_ALIKE)
    text = "".join(str(unicodedata.decimal(c)) if c.isdecimal() else c for c in text)
    for two, one in _TWO_SIGNS:
        text = text.replace(two, one)
    return text


def _year(text: str) -> int:
    return int(text) if len(text) == 4 else int(text) + (2000 if int(text) < 50 else 1900)


def _no_amounts(whole: str) -> list[Figure]:
    """Dates, times, phone numbers and the like."""
    out: list[Figure] = []

    def add(match: re.Match[str], kind: str, value: str, parts: tuple[int | None, ...] = ()) -> None:
        if all(match.end() <= one.start or match.start() >= one.end for one in out):
            out.append(Figure(*match.span(), value, kind, parts=parts))

    def digits(match: re.Match[str]) -> str:
        return "".join(filter(str.isdecimal, match[0]))

    def longer(match: re.Match[str]) -> bool:
        """1-2-24-5 is no date with hyphens."""
        return match[2] == "-" and "-" in (whole[match.start() - 1 : match.start()], whole[match.end() : match.end() + 1])

    for match in _DAY_FIRST.finditer(whole):
        day, month = int(match[1]), int(match[3])
        sure = len(match[4]) == 4 or match[2] == "/" or len(match[1] + match[3]) == 4  # 5.2.10 is a section
        if sure and 0 < day < 32 and 0 < month < 32 and min(day, month) < 13 and not longer(match):
            add(match, "date", f"{day}/{month}/{match[4]}", (day, month, _year(match[4])))
    for match in _YEAR_FIRST.finditer(whole):
        year, month, day = int(match[1]), int(match[3]), int(match[4])
        if 1800 < year < 2200 and 0 < month < 13 and 0 < day < 32 and not longer(match):
            add(match, "date", f"{year}-{month}-{day}", (day, month, year))
    for match in _PHONE.finditer(whole):
        number = digits(match)
        number = "0" + number[2:] if number.startswith("60") else number
        if 9 <= len(number) <= 11 and match[0].count("(") == match[0].count(")"):
            add(match, "id", number)
    for match in _LONG_NUMBER.finditer(whole):
        if len(digits(match)) >= 9 and not re.fullmatch(r"(?:(?:19|20)\d\d ?)+", match[0]):  # a row of years
            add(match, "id", digits(match))
    for match in _CLOCK.finditer(whole):
        half = _HALF.match(whole, match.end())
        told = half or _CLOCK_AHEAD.search(whole, max(0, match.start() - 8), match.start())
        if match[2] == "." and not told:
            continue
        hour, minute, second = int(match[1]), match[3], match[4]
        value = f"{hour}:{minute}" + (f":{second}" if second else "")
        part = None if not half else 0 if half[1] else 1 if half[2] else None
        add(match, "time", str(hour) if told and value == f"{hour}:00" else value, (hour, int(minute), part))
    return sorted(out, key=lambda one: one.start)


class _Reader:
    """Finds the figures of a text from left to right."""

    def __init__(self, text: str) -> None:
        self.text = text
        self.end = 0  # of the figure before

    def all(self) -> list[Figure]:
        out: list[Figure] = []
        fixed = _no_amounts(self.text)
        for match in _NUMBER.finditer(self.text):
            start, end = match.span("part") if match["part"] else match.span()
            while fixed and fixed[0].start < end:
                out.append(fixed.pop(0))
                self.end = max(self.end, out[-1].end)
            if start >= self.end:
                out.append(self._one(start, end))
                self.end = out[-1].end
        return out

    def _one(self, start: int, end: int) -> Figure:
        one = Figure(start, end)
        opened = self._left(one)
        raw = self.text[start:end]
        spaces = _WITH_SPACES.match(self.text, start)
        grouped = bool(_THOUSANDS.fullmatch(raw) or _WITH_COMMA.fullmatch(raw))
        if spaces and (one.money or spaces[1].count(" ") > 1 or _MONEY_AFTER.match(self.text, spaces.end())):
            end, raw, grouped = spaces.end(), spaces[0].replace(" ", ""), True
        accounts = grouped or bool(_SEN.search(raw))
        one.end = end
        sign, shift, closed = self._right(one, opened, accounts)
        if opened and not closed:  # there is more in the brackets than this number
            one = Figure(start, end)
            self._left(one, brackets=False)
            sign, shift, closed = self._right(one, False, accounts)
        if closed:
            if one.unit not in ("", "%") and not one.money:
                pass  # (5 kg) is only a remark
            elif (accounts or one.money) and not one.unit:
                sign = sign or "-"
            else:
                one.signs += "("
        if sign == "+":
            one.more = not _SEN.search(raw)
            one.signs += "" if one.more else "+"
        elif sign:
            one.signs += "-"
        one.value = _style(raw, bool(one.money or one.unit or shift), one.money)
        if shift and re.fullmatch(r"\d+(?:\.\d+)?", one.value):
            moved = f"{Decimal(one.value).scaleb(shift):f}"
            one.value = moved.rstrip("0").rstrip(".") if "." in moved else moved
        return one

    def _left(self, one: Figure, brackets: bool = True) -> bool:
        """Take in what stands before the number and belongs to it. Returns whether a bracket is among it."""
        text, opened = self.text, False
        while one.start > self.end:
            at = one.start - (text[one.start - 1] == " ")
            if at <= self.end:
                break
            char, low = text[at - 1], max(self.end, at - 24)
            if char in _BEFORE:
                one.signs, one.start = char + one.signs, at - 1
            elif char == "-":
                if not self._minus(one, at - 1, low):
                    break
            elif char == "(" and brackets and not opened:
                opened, one.start = True, at - 1
            elif not one.unit and text.endswith(_PER_CENT, low, at):
                one.unit, one.start = "%", at - len(_PER_CENT)
            elif not one.money and (match := _MONEY_LEFT.search(text, low, at)):
                one.money, one.start = _NAMED[match[1]], match.start()
            elif match := _SIDE_LEFT.search(text, low, at):
                one.side, one.start = _SIDES[match[1]], match.start()
                break
            else:
                break
        return opened

    def _minus(self, one: Figure, at: int, low: int) -> bool:
        """Whether the hyphen at this place is the minus of the number behind it, or the "to" between two: RM5 - RM6."""
        text, front = self.text, self.text[at - 1 : at]
        joined = at == self.end > 0
        if not joined and (front in tuple(")]-") or front.isalnum() or front == "_"):
            money = _MONEY_LEFT.search(text, low, at) or _MONEY_LAST.search(text, low, at)
            if not money and not (front.isalpha() and not front.isascii()):
                return False
        if "-" in one.signs:
            return False
        one.range = joined or (front == " " and at - 1 == self.end > 0 and text[at + 1] == " ")
        one.signs, one.start = "-" + one.signs, at
        return True

    def _right(self, one: Figure, opened: bool, accounts: bool) -> tuple[str, int, bool]:
        """Take in what stands behind the number and belongs to it. Returns its sign, by how many places the number is moved, and
        whether the bracket is closed."""
        text, sign, shift, closed = self.text, "", 0, False
        no_sen = _NO_SEN.match(text, one.end)
        if no_sen:
            one.end = no_sen.end()
        elif one.money and (match := _SHORT_TIMES.match(text, one.end)):
            one.end, shift = match.end(), _BEHIND_MONEY[match[1]]
        elif match := _TIMES_RIGHT.match(text, one.end):
            one.end, shift = match.end(), _TIMES[match[1]]
        if not one.unit and not one.money and (match := _UNIT_RIGHT.match(text, one.end)):
            one.end, one.unit = match.end(), _MEASURED[match[1]]
        while True:
            free = not sign and not no_sen
            if free and (match := _SIGN_RIGHT.match(text, one.end)):
                if match[1] == "-" and not accounts and not one.money and _NEXT_NUMBER.match(text, match.end()):
                    break  # 5- 6
                sign, one.end = match[1], match.end()
            elif free and "-" not in one.signs and (match := _LAST_SIGN.match(text, one.end)):
                sign, one.end = "-", match.end()
            elif opened and not closed and (match := _CLOSED.match(text, one.end)):
                closed, one.end = True, match.end()
            elif not one.unit and (match := _MONEY_RIGHT.match(text, one.end)) and one.money in ("", _NAMED[match[1]]):
                if self._of_the_next(match, _MONEY_RIGHT):
                    break
                one.money, one.end = _NAMED[match[1]], match.end()
            else:
                break
        side = _SIDE_RIGHT.match(text, one.end) if closed == opened and not one.side else None
        if side and not self._of_the_next(side, _SIDE_RIGHT):
            one.side, one.end = _SIDES[side[1]], side.end()
        return sign, shift, closed

    def _of_the_next(self, match: re.Match[str], behind: re.Pattern[str]) -> bool:
        """Whether a word between two numbers belongs to the second one, or nobody can say to which."""
        following = _NEXT_NUMBER.match(self.text, match.end())
        if not following or behind.match(self.text, following.end()):  # 500 MYR 600 MYR
            return False
        return self.text[match.start()] == " " or self.text[match.end()] != " "


def figures(whole: str) -> list[Figure]:
    """All numbers of a folded text."""
    return _Reader(whole).all()


_NO_SPACES = ((0x2E80, 0x9FFF), (0xF900, 0xFAFF), (0x0E00, 0x109F), (0x1780, 0x17FF), (0x20000, 0x3FFFF))


def _dense(char: str) -> bool:
    """Scripts that put no spaces between words. An amount among them stays in the pieces in which it is shown."""
    return any(low <= ord(char) <= high for low, high in _NO_SPACES)


def signed(words: Iterable[str], amounts: bool = False) -> list[str]:
    """The words, folded, in which every sign that can change a number is kept for the comparison, also where a space stands
    between the two: "- 500", "(RM 500)". "amounts": the first word of an amount says all of it, and the others belong to it."""
    parts = [folded(word) for word in words]
    whole = " ".join(parts)
    out = list(whole)
    begins = [0, *accumulate(len(part) + 1 for part in parts)][: len(parts)]
    taken = bytearray(len(whole))
    for one in figures(whole) if amounts else ():
        first, last = bisect_right(begins, one.start) - 1, bisect_left(begins, one.end)
        if any(_dense(c) for part in parts[first:last] for c in part):
            continue
        key = one.key()
        out[one.start : one.end] = [key, *[""] * (one.end - one.start - 1)]
        for begin in begins[first + 1 : last]:
            out[begin] = _rest(key)
        taken[one.start : one.end] = b"\x01" * (one.end - one.start)
        if one.kind != "number" and (dash := _BULLET.search(whole, max(0, one.start - 5), one.start)):
            taken[dash.start(1)] = 1  # - 5/3/2024 in a list
    for match in _NUMBER.finditer(whole):
        start, end = match.span("part") if match["part"] else match.span()
        if not any(taken[start:end]):
            text = "".join(c if c.isdecimal() else _keep(c) for c in _style(whole[start:end]))
            out[start:end] = [text, *[""] * (end - start - 1)]
            taken[start:end] = b"\x02" * (end - start)
    for sign in _COUNTS:
        for match in sign.finditer(whole):
            if not taken[match.start(1)]:
                out[match.start(1)] = _keep(match[1])
    for match in _AHEAD.finditer(whole):
        at, number = match.start(1), match.end()
        if not taken[at] and taken[number] != 1 and kept(out[at]):
            out[at], out[number] = "", out[at] + out[number]
    return ["".join(out[begin : begin + len(part)]) for begin, part in zip(begins, parts, strict=True)]
