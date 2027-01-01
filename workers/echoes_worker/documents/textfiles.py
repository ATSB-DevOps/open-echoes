"""Plain text, Markdown and subtitles: read in pieces and write back with everything else unchanged."""

from __future__ import annotations

import html
import itertools
import re
from collections import Counter
from collections.abc import Iterator
from dataclasses import dataclass

from charset_normalizer import from_bytes

from ..errors import JobError
from ..speech.words import unspaced
from .changes import clean, now_and_before, struck, versions
from .ooxml import MAX_UNITS, Unit

_BOM = chr(0xFEFF)
_MD_PREFIX = re.compile(r"^(\s*(?:(?:#{1,6}|>|[-*+]|\d+[.)])\s+)*(?:\[[ xX]\]\s+)?)")
_MD_RULE = re.compile(r"^\s*(?:[-*_=]\s*){3,}$")
_TIME = re.compile(r"((?:\d+:)?\d\d?:\d\d[,.]\d{1,3})\s*-->\s*((?:\d+:)?\d\d?:\d\d[,.]\d{1,3})(.*)")
# Only what subtitles really use, in the form in which they use it. "Less than RM5 and more than RM2" written with < and > is
# text, and so is "if a <b and c> d".
_TAG = re.compile(
    r"</?(?:i|b|u|s|c|ruby|rt|v|lang|font|span)>|<(?:i|b|u|c|ruby|rt)(?:\.[\w-]+)+>|<lang\s+[A-Za-z]{2,3}(?:-[A-Za-z0-9]+)*>"
    r"|<(?:font|span)(?:\s+[a-z-]+\s*=\s*(?:\"[^\"<>]*\"|'[^'<>]*'|[^\s<>\"']+))+\s*>|<(?:\d+:)?\d\d:\d\d\.\d{3}>|\{\\[\w\\&(),.*-]{1,80}\}",
    re.I,
)
_BREAK = re.compile(r"<br\s*/?>", re.I)
_CROSSED = re.compile(r"<(s|strike)>(.*?)</\1>", re.I | re.S)
_VOICE = re.compile(r"<v(?:\.[^\s<>]*)?\s+([^<>]{1,200})>")  # who is speaking, in WebVTT


def _spoken(line: str, kind: str) -> str:
    text = _TAG.sub("", _VOICE.sub(lambda m: f"{m[1].strip()}: ", _BREAK.sub(" ", line)))
    return (html.unescape(text) if kind == "vtt" else text).strip()


def decode(data: bytes) -> tuple[str, str | None]:
    """The text, and the name of its character set when that had to be guessed."""
    guessed = None
    if data.startswith((b"\xff\xfe", b"\xfe\xff")):
        text = data.decode("utf-16", "replace")
    else:
        try:
            text = data.decode("utf-8-sig")
        except UnicodeDecodeError:
            best = from_bytes(data).best()
            text, guessed = (str(best), best.encoding) if best else (data.decode("latin-1"), "latin-1")
    return text.lstrip(_BOM).replace("\r\n", "\n").replace("\r", "\n").replace("\x00", ""), guessed


@dataclass
class Part:
    """A stretch of the file. With a locator it is text for people; without one it is copied as it is."""

    text: str
    locator: str | None = None
    start_ms: int | None = None
    end_ms: int | None = None
    fixed: bool = False  # read, but not translated
    gone: str = ""  # with the words that are struck out
    lead: str = ""  # what people see before the text and a translation leaves as it is: the number of a list, a ticked box
    odd: int = 0  # the line of the file, where the subtitles are damaged
    cell: str = ""  # of a table in CSV: what stands between its cells
    raw: str = ""  # such a cell as it is in the file


def _numbered(parts: list[Part]) -> list[Part]:
    number = 0
    for part in parts:
        if part.fixed:
            part.locator = part.locator if part.text.strip() else None
        elif part.locator is not None:
            number += 1
            part.locator = f"p{number}"
    if number > MAX_UNITS:
        raise JobError("file_too_large", "This file has too many paragraphs to process.")
    return parts


def split_txt(text: str) -> list[Part]:
    blank_lines = re.search(r"\n[ \t]*\n", text) is not None
    parts: list[Part] = []
    for piece in re.split(r"(\n[ \t]*(?:\n[ \t]*)+)" if blank_lines else r"(\n)", text):
        if not piece.strip():
            parts.append(Part(piece))
            continue
        lead = piece[: len(piece) - len(piece.lstrip())]
        trail = piece[len(piece.rstrip()) :]
        parts += [Part(lead), Part(piece.strip(), ""), Part(trail)]
    return _numbered(parts)


def _cells(line: str, between: str) -> list[str]:
    """A row of CSV as it is written, cut between its cells. A sign inside of quotes separates nothing."""
    quoted = rf'[ ]*"(?:[^"]|"")*"[ ]*(?={re.escape(between)}|$)'
    out, at = [], 0
    while True:
        end = found.end() if (found := re.compile(quoted).match(line, at)) else line.find(between, at)
        if end < 0 or end >= len(line):
            return [*out, line[at:]]
        out.append(line[at:end])
        at = end + 1


def _rows(text: str) -> list[str]:
    """The rows of CSV. A row goes on over the end of a line inside of quotes."""
    out: list[str] = []
    for line in text.split("\n"):
        if out and out[-1].count('"') % 2:
            out[-1] += "\n" + line
        else:
            out.append(line)
    return out if out[-1].count('"') % 2 == 0 else text.split("\n")  # a quote that nobody closed is only a sign


_THOUSANDS = re.compile(r"\s*[-+(]?(?:[A-Z]{2,3} ?)?\d{1,3}"), re.compile(r"\d{3}(?:\.\d+)?\)?\s*")


def split_csv(text: str) -> list[Part]:
    """Each cell by itself, with its place: r3/c2. What stands between the cells is copied."""
    rows = _rows(text)
    filled = [row for row in rows if row.strip()]
    ways = []
    for between in ",;\t|":
        counts = Counter(len(_cells(row, between)) for row in filled)
        usual, often = max(counts.items(), key=lambda one: (one[1], one[0]), default=(1, 0))
        ways.append((usual > 1, often, usual, between))
    several, _, usual, between = max(ways, key=lambda way: way[:3])
    if not several:
        return split_txt(text)
    parts: list[Part] = []
    count = 0
    for number, row in enumerate(rows, 1):
        parts += [Part("\n")] * (number > 1)
        cells = _cells(row, between)
        head, tail = (list(map(form.fullmatch, cells)) for form in _THOUSANDS)
        joints = [n for n in range(1, len(cells)) if between == "," and head[n - 1] and tail[n]]
        if joints and len(cells) - usual == len(joints):  # 17,462.58 without quotes is one amount
            for n in reversed(joints):
                cells[n - 1 : n + 1] = [f"{cells[n - 1]},{cells[n]}"]
        for column, cell in enumerate(cells, 1):
            parts += [Part(between)] * (column > 1)
            said = cell.strip()
            if said.startswith('"') and said.endswith('"') and len(said) > 1:
                said = said[1:-1].replace('""', '"').strip()
            place = f"r{number}/c{column}" if said else None
            count += bool(said)
            parts.append(Part(said if said else cell, place, cell=between, raw=cell))
    return parts if count <= MAX_UNITS else split_txt(text)


_SETTING = re.compile(r"[A-Za-z_][\w.-]{0,40}\s*:(\s|$)")


def _settings(text: str) -> int:
    """How many lines at the top of a Markdown file are settings for a program, with the lines around them; 0 if there are none.
    Three hyphens alone are only a rule, and one line that is not "name: value" makes all of them words for people."""
    lines = text.split("\n")
    if lines[0].rstrip() != "---":
        return 0
    end = next((n for n, line in enumerate(lines[1:200], 1) if line.rstrip() in ("---", "...")), 0)
    inner = [line for line in lines[1:end] if line.strip()]
    return end + 1 if inner and all(map(_SETTING.match, inner)) else 0


def _lead(prefix: str) -> str:
    found = re.search(r"(\d+[.)])\s+(?:\[[ xX]\]\s+)?$", prefix)
    box = re.search(r"\[([ xX])\]\s+$", prefix)
    number = found[1] if found else ""
    return " ".join(filter(None, (number, ("☐" if box[1] == " " else "☑") if box else "")))


def split_md(text: str) -> list[Part]:
    parts: list[Part] = []
    fence: str | None = None
    settings = _settings(text)
    open_text: Part | None = None
    kept: Part | None = None  # lines that are read as they stand
    blocks = 0

    def keep(line: str, name: str) -> Part:
        """Not for translation, but words of the file all the same."""
        if kept is not None:
            parts.pop()
            kept.text += "\n" + line
            return kept
        parts.append(Part(line, name, fixed=True))
        return parts[-1]

    for number, line in enumerate(text.split("\n")):
        if number:
            parts.append(Part("\n"))
        bare = line.strip()
        if number < settings:
            if number in (0, settings - 1):
                parts.append(Part(line))
                kept = None
            else:
                kept = keep(line, "settings")
            continue
        mark = re.match(r"^\s*(`{3,}|~{3,})", line)
        if mark or fence:
            if mark and fence is None:
                fence, kept = mark[1], None
                blocks += 1
                if re.fullmatch(r"[\w+#.-]{0,20}|\{[^}]*\}", bare.lstrip("`~").strip()):  # the name of a language
                    parts.append(Part(line))
                else:
                    kept = keep(line, f"code{blocks}")
            elif mark and mark[1].startswith(fence or "") and bare == mark[1]:
                fence = kept = None
                parts.append(Part(line))
            else:
                kept = keep(line, f"code{blocks}")
            open_text = None
            continue
        if bare and line.startswith("    ") and open_text is None and not _MD_RULE.match(line):
            blocks += kept is None
            kept = keep(line, f"code{blocks}")
            continue
        kept = None
        if not bare or _MD_RULE.match(line):
            parts.append(Part(line))
            open_text = None
            continue
        if bare.startswith("|"):
            open_text = None
            for cell in re.split(r"((?<!\\)\|)", line):
                inner = cell.strip()
                if not inner or inner == "|" or re.fullmatch(r":?-+:?", inner):
                    parts.append(Part(cell))
                    continue
                at = cell.index(inner)
                parts += [Part(cell[:at]), Part(inner, ""), Part(cell[at + len(inner) :])]
            continue
        prefix = _MD_PREFIX.match(line)[1]  # type: ignore[index]
        body = line[len(prefix) :]
        if open_text is not None and not prefix.strip():
            # A wrapped line of the same paragraph: join it, so that whole sentences are translated.
            parts.pop()
            open_text.text += " " + body.strip()
            continue
        open_text = Part(body.strip(), "")
        open_text.lead = _lead(prefix)
        parts += [Part(prefix), open_text]
        if prefix.lstrip().startswith("#"):
            open_text = None
    return _numbered(parts)


def _ms(stamp: str) -> int:
    whole, _, fraction = stamp.replace(",", ".").partition(".")
    seconds = 0
    for piece in whole.split(":"):
        seconds = seconds * 60 + int(piece)
    return seconds * 1000 + int(fraction.ljust(3, "0")[:3])


# What can stand behind the times: settings of WebVTT and the frame of old SubRip files.
_CUE_SETTINGS = re.compile(r"\s*(?:(?:vertical|line|position|size|align|region|[XY][12]):[\w.,%-]+\s*)*", re.I)
_METADATA = re.compile(r"(?:NOTE|STYLE|REGION)(?:[ \t].*)?")


@dataclass
class _Cue:
    head: list[str]  # lines of the format, kept as they are
    text: list[str]
    line: int  # of its first line in the file, counted from 1
    times: tuple[int | None, int | None]
    damaged: bool


def _cues(lines: list[str], first: int, kind: str, last: int) -> Iterator[_Cue]:
    """The subtitles in lines without an empty one between them. Only a block of the plain pattern, a number that is higher than
    `last` (in WebVTT any name, or none), the times, and then the text, has a number that is no text. In every other one nobody
    can say what a number is: all that is no line with times is read, and the place counts as damaged."""
    found = [(n, m) for n, line in enumerate(lines) if (m := _TIME.search(line))]
    named = lines[0].strip()
    at = int(kind == "srt" or not found or found[0][0] == 1)
    if len(found) == 1 and found[0][0] == at and (kind == "vtt" or (named.isdecimal() and int(named[-9:]) > last)):
        time = found[0][1]
        alone = not lines[at][: time.start()].strip() and _CUE_SETTINGS.fullmatch(time[3])
        if alone and _ms(time[1]) <= _ms(time[2]):
            yield _Cue(lines[: at + 1], lines[at + 1 :], first, (_ms(time[1]), _ms(time[2])), False)
            return
    starts = [0, *(n for n, _ in found[1:]), len(lines)]
    for number, (start, stop) in enumerate(itertools.pairwise(starts)):
        some = lines[start:stop]
        if not found:
            yield _Cue([], some, first, (None, None), True)
            return
        n, time = found[number]
        around = lines[n][: time.start()].strip(), "" if _CUE_SETTINGS.fullmatch(time[3]) else time[3].strip()
        text = [*lines[start:n], *filter(None, around), *lines[n + 1 : stop]]
        times = sorted((_ms(time[1]), _ms(time[2])))
        yield _Cue([lines[n]], text, first + start, (times[0], times[1]), True)


def _is_metadata(lines: list[str], kind: str, first: bool) -> bool:
    if any(_TIME.search(line) for line in lines):
        return False
    said = [line for line in lines if line.strip()]
    head = first and re.fullmatch(r"WEBVTT(?:[ \t].*)?", said[0])
    return kind == "vtt" and bool(_METADATA.fullmatch(said[0]) or head)


def split_cues(text: str, kind: str) -> list[Part]:
    parts: list[Part] = []
    number, line, last_number = 0, 1, -1
    for block in re.split(r"(\n[ \t]*(?:\n[ \t]*)+)", text):
        first, line = line, line + block.count("\n")
        lines = block.split("\n")
        if not block.strip() or _is_metadata(lines, kind, first == 1):
            parts.append(Part(block))
            continue
        if first == 1 and kind == "vtt" and lines[0].startswith("WEBVTT"):  # no empty line behind the first one
            parts.append(Part(lines.pop(0) + "\n"))
            first += 1
        cues = list(_cues(lines, first, kind, last_number))
        if not cues[0].damaged and lines[0].strip().isdecimal():
            last_number = int(lines[0].strip()[-9:])
        for n, cue in enumerate(cues):
            last = n + 1 == len(cues)
            stop = len(lines) if last else cues[n + 1].line - first
            whole = "\n".join(lines[cue.line - first : stop]) + ("" if last else "\n")
            said = _CROSSED.sub(lambda m: struck(m[2]), clean("\n".join(cue.text)))
            words, before = now_and_before(" ".join(filter(None, (_spoken(row, kind) for row in said.split("\n")))))
            if not before:
                parts.append(Part(whole, odd=cue.line if cue.damaged else 0))
                continue
            number += 1
            start, end = cue.times
            odd = cue.line if cue.damaged else 0
            if not words:  # all of it is struck out
                parts.append(Part(whole, f"cue{number}", start, end, fixed=True, gone=before, odd=odd))
                continue
            parts.append(Part("".join(f"{row}\n" for row in cue.head)))
            parts.append(Part(words, f"cue{number}", start, end, gone=before if before != words else "", odd=odd))
            if before != words:
                crossed = " ".join(now_and_before(m[2])[1] for m in _CROSSED.finditer("\n".join(cue.text)))
                parts.append(Part(f" <s>{' '.join(_TAG.sub('', crossed).split())}</s>"))  # it stays in a translation, as it was
            if not last or whole.endswith("\n"):
                parts.append(Part("\n"))
    if number > MAX_UNITS:
        raise JobError("file_too_large", "This file has too many subtitles to process.")
    if number == 0:
        raise JobError("file_damaged", "No subtitles were found in this file.")
    _fill_times([part for part in parts if part.locator])
    return parts


def _fill_times(cues: list[Part]) -> None:
    """A subtitle whose own times are lost stands between its neighbours."""
    at = 0
    for n, cue in enumerate(cues):
        if cue.start_ms is None:
            cue.start_ms = at
        if cue.end_ms is None:
            later = next((c.start_ms for c in cues[n + 1 :] if c.start_ms is not None), cue.start_ms)
            cue.end_ms = max(cue.start_ms, later)
        at = max(at, cue.end_ms)


def damaged(parts: list[Part]) -> list[int]:
    """The lines of a subtitle file at which something is not as it should be."""
    return [part.odd for part in parts if part.odd]


SPLIT = {
    "txt": split_txt,
    "md": split_md,
    "csv": split_csv,
    "srt": lambda text: split_cues(text, "srt"),
    "vtt": lambda text: split_cues(text, "vtt"),
}


def parts_of(path: str, kind: str) -> tuple[list[Part], str | None]:
    with open(path, "rb") as fh:
        text, guessed = decode(fh.read())
    return SPLIT[kind](text), guessed


def units(parts: list[Part]) -> list[Unit]:
    out: list[Unit] = []
    for p in parts:
        if p.locator and p.gone:
            now = "" if p.fixed else p.text
            out += versions(p.locator, now, now, p.gone)
        elif p.locator:
            shown = p.text.strip("\n") if p.fixed else f"{p.lead} {p.text}".strip()
            out.append(Unit(p.locator, shown, "" if p.fixed else p.text))
    return out


def wrap_cue(text: str, width: int = 42) -> str:
    """Two balanced lines at most, cut at a space or, in Chinese, anywhere."""
    text = " ".join(text.split())
    wide = sum(1 for c in text if unspaced(c)) > len(text) // 2
    if len(text) <= (width // 2 if wide else width):
        return text
    middle = len(text) // 2
    while text[middle - 1] == "\\":  # it belongs to the sign behind it
        middle -= 1
    if wide:
        return text[:middle] + "\n" + text[middle:]
    spaces = [i for i, c in enumerate(text) if c == " "]
    if not spaces:
        return text
    at = min(spaces, key=lambda i: abs(i - middle))
    return text[:at] + "\n" + text[at + 1 :]


NOTICE_MS = 1000  # what it takes at least to notice a line


def _with_notice(text: str, notice: str, kind: str) -> str:
    # It quotes words of the file, which must not become signs of its format.
    notice = re.sub(r"([\\`*_\[\]<>~])", r"\\\1", notice) if kind == "md" else notice.replace("-->", "->")
    if kind == "vtt":
        head, _, rest = text.partition("\n\n")
        return f"{head}\n\nNOTE\n{notice}\n\n{rest}"
    if kind == "srt":
        # SubRip has no place for remarks. Number 0 leaves the numbers of the others as they are.
        found = re.findall(r"(\d+):(\d\d):(\d\d)[,.](\d{3}) -->", text)
        times = [sum(int(n) * ms for n, ms in zip(one, (3_600_000, 60_000, 1000, 1), strict=True)) for one in found]
        end = min([*times, 5000])
        said = notice.replace(" / ", "\n")
        if end < NOTICE_MS:  # no time to read it before the first words, so it stands above them
            return re.sub(r"(-->[^\n]*\n)", lambda m: f"{m[1]}{said}\n", text, count=1) if found else f"[{said}]\n\n{text}"
        return f"0\n00:00:00,000 --> 00:00:0{end // 1000},{end % 1000:03d}\n{said}\n\n{text}"
    if kind == "md" and (count := _settings(text)):  # they must stay at the top
        lines = text.split("\n")
        head, rest = "\n".join(lines[:count]), "\n".join(lines[count:])
        return f"{head}\n\n*{notice}*\n\n{rest.lstrip(chr(10))}"
    if kind == "csv":  # one cell, whatever it says
        quoted = notice.replace('"', '""')
        return f'"[{quoted}]"\n\n{text}'
    return f"*{notice}*\n\n{text}" if kind == "md" else f"[{notice}]\n\n{text}"


def write(parts: list[Part], translations: dict[str, str], kind: str, notice: str, target: str) -> None:
    out = []
    for part in parts:
        text = part.raw or part.text
        if part.locator in translations:
            text = translations[part.locator].strip()
            if part.lead and text.startswith(part.lead):
                text = text[len(part.lead) :].lstrip()
            if kind in ("srt", "vtt"):
                text = wrap_cue(text.replace("-->", "->"))
            elif kind == "md":
                text = " ".join(text.split("\n"))
            elif part.cell:
                quotes = part.raw.lstrip().startswith('"') or any(sign in text for sign in (part.cell, '"', "\n"))
                text = '"' + text.replace('"', '""') + '"' if quotes else text
            else:
                text = re.sub(r"\n\s*\n", "\n", text)
        elif part.locator and kind in ("srt", "vtt") and not part.fixed:
            text = wrap_cue(text)
        if part.locator and kind == "vtt" and not part.fixed:
            text = text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
        out.append(text)
    with open(target, "w", encoding="utf-8", newline="\n") as fh:
        whole = "".join(out)
        fh.write(_with_notice(whole, notice, kind) if notice else whole)
