"""How times, dates, sizes and places are written."""

from __future__ import annotations

import re
from datetime import UTC, date, datetime
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

_MONTHS = {
    "en": ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
    "ms": ["Jan", "Feb", "Mac", "Apr", "Mei", "Jun", "Jul", "Ogos", "Sep", "Okt", "Nov", "Dis"],
}


def clock(ms: int | None) -> str:
    if ms is None:
        return ""
    seconds = int(ms) // 1000
    return f"{seconds // 3600:02d}:{seconds // 60 % 60:02d}:{seconds % 60:02d}"


def duration(ms: float | None) -> str:
    if ms is None:
        return ""
    seconds = round(float(ms) / 1000)
    hours, minutes, rest = seconds // 3600, seconds // 60 % 60, seconds % 60
    if hours:
        return f"{hours} h {minutes:02d} min"
    return f"{minutes} min {rest:02d} s" if minutes else f"{rest} s"


def size(count: float | None) -> str:
    if count is None:
        return ""
    value = float(count)
    for unit in ("bytes", "KB", "MB", "GB"):
        if value < 1024 or unit == "GB":
            return f"{value:,.0f} {unit}" if unit == "bytes" else f"{value:,.1f} {unit}"
        value /= 1024
    raise AssertionError


def parse(stamp: str) -> datetime:
    moment = datetime.fromisoformat(stamp.replace("Z", "+00:00"))
    return moment if moment.tzinfo else moment.replace(tzinfo=UTC)


class Dates:
    def __init__(self, timezone: str | None, locale: str):
        try:
            self.zone = ZoneInfo(timezone or "Asia/Kuala_Lumpur")
        except (ZoneInfoNotFoundError, ValueError):
            self.zone = ZoneInfo("UTC")
        self.months = _MONTHS[locale]

    def day(self, stamp: str | None) -> str:
        if not stamp:
            return ""
        if re.fullmatch(r"\d{4}-\d\d-\d\d", stamp):
            value = date.fromisoformat(stamp)
        else:
            value = parse(stamp).astimezone(self.zone).date()
        return f"{value.day} {self.months[value.month - 1]} {value.year}"

    def moment(self, stamp: str | None) -> str:
        if not stamp:
            return ""
        value = parse(stamp).astimezone(self.zone)
        offset = value.strftime("%z")
        return f"{value.day} {self.months[value.month - 1]} {value.year}, {value:%H:%M:%S} (UTC{offset[:3]}:{offset[3:]})"


def place(segment: dict, malay: bool = False) -> str:
    """Where a segment comes from, for people: a time in a recording or a place in a document."""
    if segment.get("start_ms") is not None:
        return clock(segment["start_ms"])
    locator = (segment.get("locator") or "").split("@")[0]
    if "!" in locator:
        return locator
    words = {
        "page": ("page", "hlm."), "body": ("", ""), "p": ("para", "per."), "t": ("table", "jadual"), "r": ("row", "baris"),
        "c": ("col", "lajur"), "slide": ("slide", "slaid"), "shape": ("box", "kotak"), "notes": ("notes", "nota"),
        "header": ("header", "pengepala"), "footer": ("footer", "pengaki"), "footnotes": ("footnote", "nota kaki"),
        "endnotes": ("endnote", "nota akhir"), "n": ("", ""), "box": ("text box", "kotak teks"), "cue": ("cue", "sari kata"),
        "chart": ("chart", "carta"), "diagram": ("diagram", "rajah"),
        "picture": ("picture", "gambar"), "field": ("field", "medan"), "note": ("note", "catatan"),
        "settings": ("settings", "tetapan"), "code": ("code", "kod"), "hidden": ("hidden", "tersembunyi"),
        "deleted": ("deleted", "dipadam"), "comment": ("comment", "ulasan"), "drawing": ("drawing", "lukisan"),
        "layout": ("slide layout", "reka letak slaid"),
    }  # fmt: skip
    out = []
    for step in locator.split("/"):
        match = re.fullmatch(r"([a-z]+)(\d*)", step)
        if not match:
            return locator
        word = words.get(match[1], (match[1], match[1]))[1 if malay else 0]
        out.append(f"{word} {match[2]}".strip())
    return ", ".join(o for o in out if o)


def value(raw: object, kind: str, dates: Dates, yes: str = "Yes", no: str = "No") -> str:
    """One cell of a report."""
    if raw is None or raw == "":
        return "–"
    if kind == "int":
        return f"{int(raw):,}"  # type: ignore[call-overload]
    if kind == "number":
        return f"{float(raw):,.2f}".rstrip("0").rstrip(".")  # type: ignore[arg-type]
    if kind == "percent":
        return f"{float(raw) * 100:.1f}%"  # type: ignore[arg-type]
    if kind == "usd":
        amount = float(raw)  # type: ignore[arg-type]
        return f"{amount:,.4f}" if 0 < abs(amount) < 0.01 else f"{amount:,.2f}"
    if kind == "duration_ms":
        return duration(float(raw))  # type: ignore[arg-type]
    if kind == "bytes":
        return size(float(raw))  # type: ignore[arg-type]
    if kind == "date":
        return dates.day(str(raw))
    if kind == "datetime":
        return dates.moment(str(raw))
    if kind == "bool":
        return yes if raw else no
    return str(raw)
