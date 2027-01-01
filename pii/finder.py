import hmac
import logging
import os
import re
import warnings
from collections import OrderedDict
from datetime import date
from pathlib import Path
from time import monotonic

os.environ.update(
    HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", TOKENIZERS_PARALLELISM="false"
)
logging.disable(logging.CRITICAL)
warnings.filterwarnings("ignore")

from gliner import GLiNER
from presidio_analyzer import Pattern, PatternRecognizer

from spelled import _EN, _MS

VERSION = "0.5.0/443d26d654e0324125a96bebd8e796c14ff2efe6"
DIGITS = (
    _MS
    | {k: v for k, v in _EN.items() if v < 10}
    | dict(zip("零一二三四五六七八九", range(10)))
    | dict(
        zip(
            [
                "பூஜ்ஜியம்",
                "ஒன்று",
                "இரண்டு",
                "மூன்று",
                "நான்கு",
                "ஐந்து",
                "ஆறு",
                "ஏழு",
                "எட்டு",
                "ஒன்பது",
            ],
            range(10),
        )
    )
    | {"kosong": 0, "zero": 0, "oh": 0, "兩": 2, "两": 2, "〇": 0, "பூஜ்யம்": 0}
)
WORD = re.compile(
    r"(?i)\d+|(?<![a-z])(?:double|dua kali|"
    + "|".join(k for k in DIGITS if k.isascii())
    + r")(?![a-z])|"
    + "|".join(k for k in DIGITS if not k.isascii())
)
TITLE = r"(?:datuk seri|dato['’]? seri|tan sri|encik|puan|cik|tuan|datuk|dato['’]?|datin|haji(?:ah)?|hajah|kak|abang|pakcik|makcik|uncle|aunty|boss|mrs?|ms|dr|inspector|inspektor|sgt|prof|miss|sir|திரு|திருமதி)\.?"
PREFIX = re.compile(r"(?i)(?<!\w)" + TITLE + r"\s+")
LINK = re.compile(r"(?i)\b[a-z'’-]+\s+(?:bin|binti|[as]/[lo]|[ad]/[po])\s+[a-z'’-]+\b")
SUFFIX = re.compile(r"先生|女士|小姐|太太|经理|警官")
COMMON = {
    "ms": """ipar saya pertama kedua ketiga keempat kelima sulung bongsu tengah bertugas jabatan telah sudah akan pergi datang lah tadi pun tu ni dulu dari siapa punya aku kami kita dia beliau mereka kamu awak anda engkau kalian nya yang dan itu di ada ini seorang orang para semua dari ke pada ialah adalah dengan atau tidak ya bukan""",
    "en": """dear first second third fourth fifth caller callers herself himself themselves ourselves myself yourself i my mine me he him his she her hers we us our ours it its they them their theirs you your yours this that these those the a an some all both each any one someone everyone nobody and or of in at to from for with by on no yes not known unknown is was are were has have had said please thanks thank hello hi okay ok ic law""",
    "zh": """阿姨 我 他 她 它 我们 你 您 你们 他们 她们 大家 自己 对方 有人 那 这 位 个 一名 那位 这位 是 的 和 警察 民警 警员 经理 员工 职员 同事 司机 证人 老板 客户 会计 文员 主任 主管 保安 医生 律师 老师 学生 家人 爸爸 妈妈 父亲 母亲 妻子 丈夫 老公 老婆 兄弟 哥哥 弟弟 姐姐 妹妹 儿子 女儿 孩子 先生 女士 小姐 太太 警官 法官 检察官 被告 原告 护士 秘书 翻译 店员 工人 房东 租客 邻居 朋友 爷爷 奶奶 外公 外婆 叔叔 舅舅 女婿 媳妇 亲戚 们""",
    "ta": """பேர் குழந்தை குழந்தைகள் நான் நாம் நாங்கள் அவர் அவர்கள் அவன் அவள் இவர் இவர்கள் இது அது என் என்னுடைய எங்கள் அவனது அவரது நீங்கள் நீ உன் உங்கள் அந்த இந்த ஒரு எனக்கு அவரை அவரிடம்""",
}
ROLES = {
    "ms": """lelaki wanita perempuan saksi pengurus pemandu pekerja kakitangan mertua tiri angkat penyiasat hakim tertuduh plaintif defendan jurubahasa pendakwa peguambela setiausaha penghantar jurujual tukang orang kerani pegawai polis anggota akauntan penyelia ketua majikan pelanggan pemohon suspek mangsa pengadu pembantu doktor jururawat guru peguam penjual pembeli pengawal pelajar jiran ayah ibu bapa abang adik kakak anak suami isteri saudara saudari keluarga pakcik makcik nenek datuk sepupu cikgu bos""",
    "en": """man men woman women people person persons police staff children child family families secretary secretaries employee employees witness witnesses boss bosses wife wives husband brother sister mother father parent daughter son cousin aunt uncle relative friend neighbour neighbor manager driver officer clerk accountant supervisor director guard doctor nurse lawyer teacher customer client applicant suspect victim complainant passenger student worker colleague assistant owner seller buyer member representative interpreter judge magistrate prosecutor accused defendant plaintiff detective investigator receptionist cashier tenant landlord nephew niece grandmother grandfather grandson granddaughter fiance girlfriend boyfriend interviewer interviewee inspector sergeant captain engineer""",
    "ta": """காவலர் காவலர்கள் போலீஸ் மேலாளர் மேலாளர்கள் ஊழியர் ஊழியர்கள் ஓட்டுநர் ஓட்டுநர்கள் கணக்காளர் அதிகாரி அதிகாரிகள் நீதிபதி வழக்கறிஞர் செவிலியர் சாட்சி சாட்சிகள் ஆசிரியர் மருத்துவர் அண்ணன் தம்பி சகோதரர் சகோதரி அம்மா அப்பா தாய் தந்தை மகன் மகள் மனைவி கணவர்""",
}
ROLE_WORDS = set(" ".join(ROLES.values()).split())
ROLE_WORDS.update(w + "s" for w in ROLES["en"].split() if not w.endswith("s"))
STOP = set(" ".join(COMMON.values()).split()) | set(DIGITS) | set(_EN) | ROLE_WORDS
ZH_COMMON = re.compile(
    "(?>" + "|".join(sorted(COMMON["zh"].split(), key=len, reverse=True)) + ")+"
)
MONTH = r"(?i:jan(?:uary|uari)?|feb(?:ruary|ruari)?|mar(?:ch)?|mac|apr(?:il)?|may|mei|jun[e]?|july?|aug(?:ust)?|ogo[s]?|sep(?:tember)?|oct(?:ober)?|okt(?:ober)?|nov(?:ember)?|dec(?:ember)?|dis(?:ember)?)"
NON_PLATE = set(
    "RM MYR USD EUR SGD GBP AUD JPY CNY KG MG KM KPH MPH KPA PSI KVA CM MM ML FT LB OZ GB MB TB KB KW MW HZ MHZ GHZ KWH AM PM JAM NO LOT ACT ART SEC BIL REF USB ISO TAX GST SST VAT INV COVID PDF RAM CPU LED LCD HDMI TV BMW AUDI VAN CAR BUS BAS PRO MAX".split()  # noqa: SIM905
)
VEHICLE = re.compile(
    r"(?i)\b(?:plates?|plat|kereta|cars?|van|lorry|lori|motor(?:cycle|sikal)?|vehicle|registration|kenderaan|pendaftaran|truck|bike|bus|bas)\b|车|車|வண்டி|கார்"
)
PLATE = re.compile(
    r"(?<![a-zA-Z0-9])([a-zA-Z]{1,3})[ -]?(\d{1,4})( [A-Z]|[a-zA-Z]?)(?![a-zA-Z0-9])"
)


def plate(text, m):
    prefix, n, _suffix = m.groups()
    before = text[max(0, m.start() - 36) : m.start()]
    after = text[m.end() : m.end() + 28]
    if (
        prefix.upper() in NON_PLATE
        or re.fullmatch(MONTH, prefix)
        or re.search(
            r"(?i)\b(?:model|section|seksyen|clause|perkara|rule|article|akta|iphone|galaxy|version|unit)\s*$",
            before,
        )
    ):
        return False
    if re.match(r"[ .-]\d{3,}", after) or prefix.lower() in {
        "or",
        "dan",
        "was",
        "are",
        "up",
        "the",
        "is",
        "at",
        "on",
        "for",
        "to",
        "ada",
        "itu",
        "di",
        "ke",
        "and",
    }:
        return False
    if m.group().isupper() and (
        len(n) >= 3 or len(prefix) >= 2 and prefix + n in m.group()
    ):
        return True
    # A vehicle also comes with counts: "the van had 8 seats". Only the word plate itself speaks for a short or small one.
    if not m.group().isupper() and len(n) < 3:
        return prefix.lower() not in STOP and bool(
            re.search(
                r"(?i)\b(?:plates?|plat|registration|pendaftaran)\b|车牌|車牌|(?:kereta|car|lorry|lori|van|motor)\s*$",
                before,
            )
        )
    return bool(VEHICLE.search(before) or VEHICLE.search(after))


SPOKEN_EMAIL = re.compile(
    r"(?i)(?<![a-z0-9_-])[a-z0-9_-]+(?:(?:\s+(?:dot|titik|underscore)\s+|\s*点\s*)[a-z0-9_-]+)*(?:\s+(?:at(?: the rate)?|alias)\s+|\s*艾特\s*)[a-z0-9-]+(?:(?:\s+(?:dot|titik)\s+|\s*点\s*)[a-z0-9-]+)+"
)
HAN = re.compile(r"[\u3400-\u9fff\U00020000-\U000323af]")


def spaced(t):
    chars = []
    offsets = []
    for i, c in enumerate(t):
        part = " " + c + " " if HAN.match(c) else c
        if i and t.startswith("இடம்", i) and "\u0b80" <= t[i - 1] <= "\u0bff":
            part = " " + c
        chars.append(part)
        offsets.extend([i] * len(part))
    return "".join(chars), offsets


def common(w):
    return (
        w.lower() in STOP
        or w.isdecimal()
        or ZH_COMMON.fullmatch(w)
        or re.fullmatch(TITLE, w, re.IGNORECASE)
    )


def possible_name(word):
    # Preserve a titled surname that also denotes an occupation.
    return not common(word) or word.lower() in ROLE_WORDS


# Words that also occur within names. With a capital next to another capital they belong to the name: Che Man, Ada Wong, Tan Ke Wei.
IN_NAMES = {"hakim", "man", "ada", "di", "ke", "an", "akan", "tengah", "may", "long"}


BREAK = re.compile(
    r"(?i)[,，。、!?！？;；:：\n\d]+|\b(?:was|were|said|telah|sudah|ialah|adalah|yang|will|went|had|has|is|are)\b"
)


def people(text, a, b):
    """The names in one answer of the model, which can also span a clause or a list."""
    start = 0
    for gap in [*BREAK.finditer(text[a:b]), None]:
        found = person(text, a + start, a + gap.start() if gap else b)
        if found:
            yield found
        if gap:
            start = gap.end()


def person(text, a, b):
    title = PREFIX.search(text, a, b)
    if title:
        a = title.end()
    titled = bool(title) or any(
        m.end() == a for m in PREFIX.finditer(text, max(0, a - 24), a)
    )
    suffix = SUFFIX.search(text, a, b)
    if suffix and suffix.end() == b:
        b = suffix.start()
    words = list(re.finditer(r"[\w\u0b80-\u0bff]+(?:['’][\w]+)*", text[a:b]))
    capital = [w.group()[0].isupper() for w in words]
    linked = LINK.search(text, a, b)
    while (
        words
        and common(words[-1].group())
        and not (
            len(words) > 1
            and words[-1].group().lower() in IN_NAMES
            and (linked or capital[len(words) - 2 : len(words)] == [True, True])
        )
        and not (titled and len(words) == 1 and possible_name(words[0].group()))
    ):
        words.pop()
    while (
        words
        and not titled
        and common(words[0].group())
        and not (
            len(words) > 1
            and words[0].group().lower() in IN_NAMES
            and words[0].group()[0].isupper()
            and words[1].group()[0].isupper()
        )
    ):
        words.pop(0)
    if not words or len(words) > 8:
        return None
    a, b = a + words[0].start(), a + words[-1].end()
    # A location or source following a name is outside the name.
    tail = re.search(r"\s+(?:dari|from|near|at|di|ke)\s+", text[a:b])
    if tail:
        b = a + tail.start()
    v = text[a:b]
    if HAN.fullmatch(v[0]) and len(v) > 1:
        lead = ZH_COMMON.match(v)
        if lead and lead.end() < len(v):
            a += lead.end()
            v = text[a:b]
    if not any(c.isalpha() for c in v) or re.fullmatch(MONTH, v) and not titled:
        return None
    if re.match(
        r"^(?:我|你|他|她|我们|你们|他们)(?:不|没|已经|在|会|要|有|想|可以)", v
    ):
        return None
    return a, b


PATTERNS = {
    "email": r"[\w.+%-]+@[\w.-]+\.[a-z]{2,}",
    "passport": r"(?<![a-z0-9])[a-z]{1,2}\d{7,8}(?!\d)",
    "phone": r"(?<!\d)(?:(?:\+?60|0)[ -]?(?:1\d|[3-9]\d?)|\(0[1-9]\d?\))(?:[ .-]?\d){7,8}(?!\d)",
}
RULES = [
    PatternRecognizer(supported_entity=k, patterns=[Pattern(k, p, 0.95)])
    for k, p in PATTERNS.items()
]


def mykad(s):
    if len(s) != 12 or int(s[6:8]) not in {
        *range(1, 69),
        71,
        72,
        *range(74, 80),
        *range(82, 94),
        98,
        99,
    }:
        return False
    try:
        date(2000 + int(s[:2]), int(s[2:4]), int(s[4:6]))
        return True
    except ValueError:
        return False


def numbers(text):
    start = end = 0
    digits = ""
    spoken = False
    repeat = 1
    for m in [*WORD.finditer(text), None]:
        gap = text[end : m.start()] if m else ""
        pause = (
            m
            and (not m.group().isdecimal() or not text[end - 1 : end].isdecimal())
            and re.fullmatch(
                r"(?:[\s.,-]|\b(?:er|em|uh|um|ah|lah)\b)*", gap, re.IGNORECASE
            )
        )
        if m is None or (gap.strip(" .-") and not pause):
            if len(digits) >= 7:
                raw = text[start:end]
                kind = "account"
                if mykad(digits):
                    kind = "mykad"
                elif not spoken:
                    if (
                        re.fullmatch(
                            r"\d{4}[-.]\d\d[-.]\d\d|\d\d[-.]\d\d[-.]\d{4}", raw
                        )
                        or re.search(
                            r"(?i)(?:RM|MYR|USD|\$)\s*$",
                            text[max(0, start - 8) : start],
                        )
                        or re.match(
                            r"(?i)\s*(?:ringgit|dollars?|dolar|令吉|元|ரிங்கிட்)",
                            text[end:],
                        )
                    ):
                        kind = None
                    elif 13 <= len(digits) <= 19:
                        total = sum(
                            int(d) if i % 2 == 0 else sum(map(int, str(2 * int(d))))
                            for i, d in enumerate(digits[::-1])
                        )
                        if total % 10 == 0:
                            yield start, end, kind, "luhn"
                            kind = None
                if kind:
                    yield start, end, kind, "digits"
            digits = ""
            repeat = 1
            spoken = False
        if m is None:
            break
        if not digits and repeat == 1:
            start = m.start()
        end = m.end()
        w = m.group().lower()
        spoken |= not w.isdecimal()
        if w in ("double", "dua kali"):
            repeat = 2
        else:
            digit = str(DIGITS.get(w, w))
            digits += digit[0] * repeat + digit[1:]
            repeat = 1


def spans(text, predictions):
    hits = []

    def add(a, b, k, r, score=1.0):
        if a < b:
            hits.append((a, b, k, r, float(score)))

    for x in numbers(text):
        add(*x)
    for rule in RULES:
        for h in rule.analyze(text, [rule.supported_entities[0]]):
            add(h.start, h.end, h.entity_type, h.entity_type, h.score)
    for m in SPOKEN_EMAIL.finditer(text):
        add(*m.span(), "email", "spoken")
    for m in PLATE.finditer(text):
        if plate(text, m):
            add(*m.span(), "plate", "plate")
    for m in re.finditer(
        r"(?<![A-Za-z0-9])(?:[A-Za-z] ){1,2}[A-Za-z][ -]?\d{1,4}(?![a-zA-Z0-9])", text
    ):
        if VEHICLE.search(text[max(0, m.start() - 28) : m.start()]) or VEHICLE.search(
            text[m.end() : m.end() + 28]
        ):
            add(*m.span(), "plate", "plate")
    for m in LINK.finditer(text):
        add(*m.span(), "name", "kinship")
    for m in PREFIX.finditer(text):
        word = re.match(r"[a-zA-Z'’-]+|[\u0b80-\u0bff]+", text[m.end() :])
        if word and possible_name(word.group()):
            add(m.end(), m.end() + len(word.group().split("இடம்")[0]), "name", "title")
    surname = r"[赵钱孙李周吴郑王冯陈林黄张刘杨蔡谢许郭潘邓何梁曾苏马叶罗钟徐谭洪温方胡朱高郑萧赖沈邱]"
    for m in re.finditer(surname + r"(?=先生|女士|小姐|太太|经理|警官)", text):
        add(*m.span(), "name", "surname")
    for a, b, score in predictions:
        for found in people(text, a, b):
            add(*found, "name", "person", score)
    result = []
    priority = ["name", "plate", "account", "passport", "phone", "mykad", "email"]
    for a, b, k, r, s in sorted(hits):
        if result and a < result[-1]["end"]:
            prev = result.pop()
            a, b = prev["start"], max(b, prev["end"])
            if priority.index(prev["kind"]) > priority.index(k):
                k, r, s = prev["kind"], prev["rule"], prev["score"]
        result.append({"start": a, "end": b, "kind": k, "rule": r, "score": s})
    return result


class Finder:
    def __init__(self):
        self.key = os.urandom(32)
        self.cache = OrderedDict()
        folder = Path(os.environ.get("PII_MODEL", "/model"))
        # GLiNER otherwise has a fallback to a pickle when the tensor file is missing.
        if (
            not (folder / "model.safetensors").is_file()
            or (folder / "pytorch_model.bin").exists()
        ):
            raise RuntimeError("Missing or unsafe local model.")
        self.model = GLiNER.from_pretrained(str(folder), local_files_only=True)
        if not any(
            h["kind"] == "name" for h in self.find(["My name is John Smith."])[0]
        ):
            raise RuntimeError("The model did not pass its readiness test.")

    def find(self, texts, deadline=None):
        keys = [hmac.digest(self.key, t.encode(), "sha256") for t in texts]
        results = {}
        missing = {}
        for k, t in zip(keys, texts, strict=True):
            if k in self.cache:
                results[k] = self.cache[k]
            else:
                missing[k] = t
        if missing:
            results.update(
                zip(missing, self.infer(list(missing.values()), deadline), strict=True)
            )
        for k in keys:
            self.cache[k] = results[k]
            self.cache.move_to_end(k)
            if len(self.cache) > 20000:
                self.cache.popitem(last=False)
        return [results[k] for k in keys]

    def infer(self, texts, deadline):
        predictions = [[] for _ in texts]
        parts = [
            (i, j, *spaced(t[j : j + 240]))
            for i, t in enumerate(texts)
            for j in range(0, len(t), 200)
            if t[j : j + 240].strip()
        ]
        parts.sort(key=lambda p: len(p[2]))
        for n in range(0, len(parts), 8):
            if deadline is not None and monotonic() >= deadline:
                raise TimeoutError
            batch = parts[n : n + 8]
            answers = self.model.inference(
                [p[2] for p in batch], ["person"], threshold=0.3
            )
            for (i, j, _, offsets), entities in zip(batch, answers, strict=True):
                predictions[i].extend(
                    (j + offsets[h["start"]], j + offsets[h["end"] - 1] + 1, h["score"])
                    for h in entities
                )
        return [spans(t, p) for t, p in zip(texts, predictions)]
