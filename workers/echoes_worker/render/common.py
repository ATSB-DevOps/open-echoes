"""What every export needs: labels, dates, speaker names, source references and clean text."""

from __future__ import annotations

import unicodedata
from collections.abc import Iterable
from functools import lru_cache
from itertools import takewhile

from ..plain import printable
from ..speech.words import join
from .capture import Capture
from .labels import Labels
from .show import Dates, duration, place

SANS = ", ".join(
    f'"Noto Sans{s}"' for s in
    ("", " Tamil", " CJK SC", " Devanagari", " Bengali", " Arabic", " Thai", " Myanmar", " Khmer", " Gurmukhi", " Telugu",
     " Malayalam", " Sinhala")
) + ", sans-serif"  # fmt: skip
SERIF = ", ".join(
    f'"Noto {s}"' for s in
    ("Serif", "Serif Tamil", "Serif CJK SC", "Serif Devanagari", "Serif Bengali", "Naskh Arabic", "Serif Thai",
     "Serif Myanmar", "Serif Khmer", "Serif Gurmukhi", "Serif Telugu", "Serif Malayalam", "Serif Sinhala")
) + ", serif"  # fmt: skip


def clean(value):
    """Remove control characters and code points that are not characters, which no document format accepts."""
    if isinstance(value, str):
        return printable(value)
    if isinstance(value, list):
        return [clean(v) for v in value]
    if isinstance(value, dict):
        return {k: clean(v) for k, v in value.items()}
    return value


_MARKS = (
    "new_voice", "faint", "sent_twice", "only_layer", "only_second", "hidden", "compare", "edited", "older", "replaced",
    "numbers", "differs", "differs_document", "unknown_mark",
)  # fmt: skip
_WHO = {"new_speaker_label": "new_voice", "low_audio": "faint"}
_TEXT = {
    "second_request": "sent_twice",
    "text_layer_only": "only_layer",
    "second_model_only": "only_second",
    "hidden_in_file": "hidden",
    "compare_with_original": "compare",
}
_OTHERS = ("alt_second_model", "alt_text_layer", "alt_stored_value", "alt_tracked_change", "alt_other")
_KNOWN = {"disagreement", "no_timing", *_WHO, *_TEXT}


RUN = (
    "\N{SINGLE LEFT-POINTING ANGLE QUOTATION MARK}",
    "\N{SINGLE RIGHT-POINTING ANGLE QUOTATION MARK}",
)  # around several words with one other reading


@lru_cache(maxsize=4096)
def _sign(char: str) -> bool:
    """Whether a reader could take this character for one of the signs around what Echoes adds: any bracket of any script, but
    not the ordinary (round) and {curly} ones, nor quotation marks and those around a title in Chinese."""
    name = unicodedata.name(char, "")
    if any(word in name for word in ("PARENTHESIS", "CURLY", "CORNER BRACKET", "DOUBLE ANGLE", "LOW-9")):
        return False
    return (
        char in RUN or "BRACKET" in name or "ANGLE QUOTATION MARK ORNAMENT" in name or unicodedata.category(char) in ("Ps", "Pe")
    )


def has_signs(text: str) -> bool:
    return any(not c.isalnum() and _sign(c) for c in text)


def escaped(text: str) -> str:
    """With a backslash before each bracket of the document, so that a bracket without one is always from Echoes. No list of
    our marks is needed for this, so no spelling of them gets through. Backslashes right before such a sign, or at the end,
    are doubled; those in a path stay as they are."""
    text = text.translate(_TURNING)
    out: list[str] = []
    slashes = 0
    for char in text:
        if not char.isalnum() and _sign(char):
            out.append("\\" * (slashes + 1))
        out.append(char)
        slashes = slashes + 1 if char == "\\" else 0
    return "".join(out) + "\\" * slashes


_TURNING = dict.fromkeys((0x202D, 0x202E))  # these make a line read backwards, with the backslash behind the bracket


def unturned(text: str) -> str:
    return text.translate(_TURNING)


SHOWN = 20  # contradictions that a paper names one by one
_LOGS = ("department", "platform")
_LOG_FAULTS = ("entry_changed", "shortened", "no_checkpoint", "checkpoint_missing", "not_checked")
# Signs that turn the words after them, for a name or a remark in the middle of a sentence of ours.
_CONTROLS = dict.fromkeys((*range(0x202A, 0x202F), *range(0x2066, 0x206A)))
_INNER = str.maketrans(
    {"“": "‘", "„": "‘", "‟": "‘", "«": "‘", "”": "’", "»": "’", '"': "'"}
)  # inside “ ”, so that only ours end it
_LONGEST_NAME = 120  # what the API takes
_LONGEST_REMARK = 2000
STATUSES = ("draft", "in_review", "read_back", "signed", "locked")
_KNOWN_VALUES = {
    "status": STATUSES,
    "role": ("witness", "officer", "interpreter"),
    "method": ("drawn", "thumbprint"),
}


def _cut(text: str, most: int) -> str:
    """The first characters, not in the middle of a letter that is written with several."""
    while most > 1 and (unicodedata.category(text[most])[0] == "M" or text[most - 1] == "\N{ZERO WIDTH JOINER}"):
        most -= 1
    return text[:most].rstrip()


def _own_sign(word: dict) -> bool:
    """[…] stands for words that a tracked change took out. Echoes wrote it, not the document."""
    return word["t"] == "[…]" and word.get("alt_from") == "tracked_change"


def own_text(segment: dict) -> str:
    """The text without what Echoes wrote into it."""
    text = segment.get("text") or ""
    return text.replace("[…]", " ") if any(map(_own_sign, segment.get("words") or [])) else text


def one_line(text: str) -> str:
    return " ".join(text.split())


def indented(text: str) -> str:
    """Lines after the first one do not begin where the lines of the export begin."""
    return "\n        ".join(text.splitlines())


class View:
    """An export context with the lookups that all formats share."""

    def __init__(self, context: dict):
        self.c = context = clean(context)
        self.t = Labels(context.get("locale"))
        self.dates = Dates(context.get("timezone"), self.t.locale)
        self.item: dict = context.get("item") or {}
        self.segments: list[dict] = context.get("segments") or []
        self.by_id = {s["id"]: s for s in self.segments if s.get("id")}
        self.speakers = {s["label"]: s for s in context.get("speakers") or []}
        self.timed = any(s.get("start_ms") is not None for s in self.segments)
        self.spoken = any(s.get("speaker") for s in self.segments)
        lines = (context.get("rendition") or {}).get("segments") or []
        self.has_signs = any(has_signs(own_text(s)) for s in [*self.segments, *lines])
        self.capture = Capture(self)
        self.recorded = (self.item.get("kind") or ("audio" if self.timed else "")) in ("audio", "video")

    def short(self, text: object, most: int) -> str:
        """In one line, and cut with a sign when it is longer than that."""
        line = one_line(str(text).translate(_CONTROLS))
        return line if len(line) <= most else f"{_cut(line, most)}… ({self.t('shortened')})"

    def person(self, by: object) -> str:
        """A name that somebody typed, or a person as the API gives one."""
        name = by.get("name") if isinstance(by, dict) else by
        return self.short(name or "", _LONGEST_NAME) or "–"

    def quoted(self, text: object) -> str:
        """What somebody typed, in one paragraph between quotation marks, so that no line of it can stand like a line of ours."""
        line = one_line(str(text).translate(_CONTROLS)).translate(_INNER)
        return f"“{line}”" if len(line) <= _LONGEST_REMARK else f"“{_cut(line, _LONGEST_REMARK)}…” ({self.t('shortened_remark')})"

    def known(self, kind: str, value: object) -> str:
        """The label of a status, a role or a kind of signature. Another one than these is named as not known."""
        if not value:
            return self.t(f"no_{kind}")
        if value in _KNOWN_VALUES[kind]:
            return self.t(str(value))
        return self.t(f"unknown_{kind}", code=self.quoted(self.short(value, 40)))

    def name(self, label: str | None) -> str:
        if not label:
            return ""
        return self.person((self.speakers.get(label) or {}).get("name") or label)

    def speaker(self, segment: dict) -> str:
        """The name to print. Where others are named, words of nobody known say so, or they would read as the last speaker's."""
        return self.name(segment.get("speaker")) or (self.t("nobody_known") if self.spoken else "")

    def where(self, segment: dict) -> str:
        return place(segment, self.t.locale == "ms")

    def cites(self, ids: list[str] | None, most: int = 12) -> str:
        """Source references in reading order. Neighbours in a recording become one range."""
        found = sorted((self.by_id[i] for i in ids or [] if i in self.by_id), key=lambda s: s.get("idx") or 0)
        out: list[str] = []
        run: list[dict] = []

        def close() -> None:
            if run:
                first, last = self.where(run[0]), self.where({**run[-1], "start_ms": run[-1].get("end_ms")})
                out.append(first if run[-1].get("end_ms") is None or first == last else f"{first}–{last}")
                run.clear()

        for segment in found:
            if run and (segment.get("start_ms") is None or (segment.get("idx") or 0) != (run[-1].get("idx") or 0) + 1):
                close()
            run.append(segment)
        close()
        return "; ".join(out[:most]) + (f" (+{len(out) - most})" if len(out) > most else "")

    def level(self) -> str:
        """The name of the classification that people read. The stored value is not meant for them."""
        label = self.item.get("classification_label") or self.c.get("classification_label") or {}
        return label.get(self.t.locale) or label.get("en") or self.t.any(self.item.get("classification") or "")

    def open_marks(self) -> int:
        """Words still in dispute when the item was certified. Old certificates do not say; a certified text cannot change, so
        the marks in it still tell."""
        count = (self.c.get("certification") or {}).get("open_marks")
        if count is None:
            count = sum(1 for s in self.segments for w in s.get("words") or [] if w.get("d"))
        return int(count)

    def certificate(self) -> str:
        """Who certified the text and when, never without what was still open then."""
        t, item, count = self.t, self.item, self.open_marks()
        out = t("certified", who=self.person(item.get("certified_by")), when=self.dates.moment(item["certified_at"]))
        if count > 0:
            out += ". " + t("open_marks", count=t("one_word") if count == 1 else t("words", count=f"{count:,}"))
        note = str((self.c.get("certification") or {}).get("note") or "").strip()
        if note:
            out += ("" if out.endswith(".") else ".") + " " + t("certify_note", note=self.quoted(note))
        return out

    def notice(self, rendition: dict) -> str:
        """That a machine wrote a rendition, without saying so of the lines that a person corrected, and that its source was
        changed later."""
        if not rendition or rendition.get("kind") in (None, "transcript"):
            return ""
        lines = rendition.get("segments") or []
        old = ""
        if any(s.get("stale") for s in lines):
            old = self.t("older_lines") + " "
        elif rendition.get("stale"):
            old = self.t("older_whole") + " "
        if self._replaced(rendition) & {s.get("segment_id") for s in lines}:
            old += self.t("corrections_replaced") + " "
        if any(self._other_numbers(rendition, s) for s in lines):
            old += self.t("numbers_lines") + " "
        if rendition["kind"] != "translation":
            return old + self.t("machine_made")
        return old + self.t.translation_notice([bool(s.get("edited")) for s in lines])

    def contradiction(self) -> str:
        """What the server found when it compared the records of the item with the audit log."""
        found = (self.c.get("record_check") or {}).get("problems")
        if not found:
            return ""
        found = found if isinstance(found, list) else [found]
        named = [self.quoted(str(p)) for p in found[:SHOWN]]
        more = [self.t("contradiction_more", n=len(found) - SHOWN)] if len(found) > SHOWN else []
        return " ".join([self.t("contradiction"), *named, *more])

    def log_check(self) -> tuple[list[tuple[str, str]], bool]:
        """What the check of the two audit logs found, line by line, and whether one of them failed. Nothing where nobody says."""
        checked = self.c.get("audit_check")
        if not isinstance(checked, dict):
            return [], False
        rows, failed = [], False
        for key in _LOGS:
            found = checked.get(key) if isinstance(checked.get(key), dict) else {}
            if found.get("valid") is True:
                rows.append((self.t(f"log_{key}"), self.t("log_passed")))
                continue
            failed, why = True, str(found.get("problem") or "–")
            why = self.t(f"log_{why}") if why in _LOG_FAULTS else self.short(why, 40)
            rows.append((self.t(f"log_{key}"), self.t("log_fault", why=why)))
        return rows, failed

    def cautions(self) -> list[str]:
        """What was wrong with the logs and the records when this file was made. Every file of a pack can be taken out of it,
        so every one of them says it, whatever its format."""
        rows, failed = self.log_check()
        logs = self.t("log_failed") + " " + " ".join(f"{name}: {text}." for name, text in rows) if failed else ""
        return [text for text in (logs, self.contradiction()) if text]

    def line_marks(self, line: dict) -> list[str]:
        """Keys of the labels behind a line of a translation."""
        found = [key for key, name in (("edited", "edited"), ("older", "stale")) if line.get(name)]
        if not found and line.get("segment_id") in self._replaced(self.c.get("rendition") or {}):
            found.append("replaced")
        if self._other_numbers(self.c.get("rendition") or {}, line):
            found.append("numbers")
        return found

    @staticmethod
    def _other_numbers(rendition: dict, line: dict) -> bool:
        """What a person wrote is not checked."""
        return not line.get("edited") and line.get("segment_id") in (rendition.get("numbers_differ") or [])

    @staticmethod
    def _replaced(rendition: dict) -> set[str]:
        """Segments where a new machine translation took the place of what a person had written for an earlier source."""
        return set(rendition.get("corrections_left") or [])

    def about(self) -> list[tuple[str, str]]:
        """Facts about the source, used at the top of every export."""
        t, item, c = self.t, self.item, self.c
        if item.get("certified_at"):
            status = self.certificate()
        elif self.recorded and any(not s.get("edited") for s in self.segments):
            some = any(s.get("edited") for s in self.segments)
            status = f"{t('not_certified')} {t('machine_transcript_corrected' if some else 'machine_transcript')}"
        else:
            status = t("not_certified")
        # What was detected in the whole file comes first. A passage says only which language it is mostly in.
        spoken = [*(item.get("languages") or []), *(s["language"] for s in self.segments if s.get("language"))]
        languages = list(dict.fromkeys(spoken))
        rows = [
            *((t("records"), text) for text in self.cautions()),
            (t("department"), c.get("department") or ""),
            (t("workspace"), c.get("workspace") or ""),
            (t("file"), item.get("filename") or ""),
            (t("sha"), item.get("sha256") or ""),
            (t("languages"), ", ".join(t.language(code) for code in languages)),
            (t("status"), status),
        ]
        if item.get("duration_ms"):
            rows.insert(4, (t("duration"), duration(item["duration_ms"])))
        if c.get("generated_at"):
            made = self.dates.moment(c["generated_at"])
            rows.append(
                (t("made"), t("made_by", when=made, who=self.person(c["generated_by"])) if c.get("generated_by") else made)
            )
        return rows

    def people(self) -> list[tuple[str, str]]:
        out = []
        for speaker in self.speakers.values():
            role = speaker.get("role") or ""
            role = role and (self.t("other") if role == "other" else self.known("role", role))
            name = self.name(speaker["label"]) if speaker.get("name") else ""
            if name and name != speaker["label"]:
                out.append((speaker["label"], f"{name}, {role}" if role else name))
        return out


def other(view: View, word: dict) -> str:
    """What the other reading says, as it is printed behind the words."""
    source = str(word.get("alt_from") or "")
    name = (
        view.t(f"alt_{source}")
        if source in ("second_model", "text_layer", "stored_value", "tracked_change")
        else view.t("alt_other")
    )
    said = escaped(str(word["alt"]).strip())
    return f"[{name}: {said or view.t('alt_nothing')}]"


def parts(view: View, segment: dict) -> list[dict]:
    """Text of a segment cut where two readings disagreed. `alt` is what to print behind a part, once, in place: the other
    reading of it, and `long` says that the part has several words. When the words are not in the text any more, the
    other readings follow the whole text with their words."""
    text, words = segment["text"], segment.get("words") or []
    if not any(w.get("d") or w.get("alt") is not None for w in words):
        return [{"text": text, "differs": False, "alt": "", "long": False}]
    out: list[dict] = []
    end = 0
    run = False  # whether the word before belongs to a run with another reading
    for word in words:
        shown = word["t"].strip()
        at = text.find(shown, end)
        if at < 0 or text[end:at].strip():
            return _apart(view, text, words)
        differs, starts = bool(word.get("d")), word.get("alt") is not None
        goes_on = run and bool(word.get("alt_span"))
        space, end = text[end:at], at + len(shown)
        if out and not starts and out[-1]["differs"] == differs and run == goes_on:
            out[-1]["text"] += space + shown
            out[-1]["long"] = bool(out[-1]["alt"])
        else:
            if space:
                out.append({"text": space, "differs": False, "alt": "", "long": False})
            out.append({"text": shown, "differs": differs, "alt": other(view, word) if starts else "", "long": False})
        run = starts or goes_on
    if text[end:].strip():
        return _apart(view, text, words)
    return [*out, {"text": text[end:], "differs": False, "alt": "", "long": False}] if text[end:] else out


def _apart(view: View, text: str, words: list[dict]) -> list[dict]:
    others = []
    for at, word in enumerate(words):
        if word.get("alt") is not None:
            run = [word, *takewhile(lambda w: w.get("alt_span"), words[at + 1 :])]
            others.append(f"{join([w['t'] for w in run])} {other(view, word)}")
    return [{"text": text, "differs": False, "alt": "; ".join(others), "long": False}]


def own_word(word: dict) -> str:
    return word["t"] if _own_sign(word) else escaped(word["t"])


def in_line(view: View, segment: dict) -> str:
    """The text with the other readings in place, for formats without any styling. Nothing is underlined there, so signs show
    where several words begin and end that belong together."""
    cut = any(map(_own_sign, segment.get("words") or []))
    own = lambda p: p["text"] if cut and p["alt"] and p["text"] == "[…]" else escaped(p["text"])  # noqa: E731
    shown = lambda p: f"{RUN[0]}{own(p)}{RUN[1]}" if p["long"] else own(p)  # noqa: E731
    return "".join(shown(p) + (f" {p['alt']}" if p["alt"] else "") for p in parts(view, segment))


def marks(view: View, segment: dict) -> tuple[list[str], list[str]]:
    """Keys of the labels that warn about who is speaking and how it was heard, and about the text itself."""
    flags = segment.get("flags") or []
    who = [key for flag, key in _WHO.items() if flag in flags]
    text = [key for flag, key in _TEXT.items() if flag in flags] + (["edited"] if segment.get("edited") else [])
    disputed = "disagreement" in flags or any(w.get("d") for w in segment.get("words") or [])
    if disputed and not {"text_layer_only", "second_model_only"} & set(flags):
        text.append("differs" if view.recorded else "differs_document")
    if any(flag not in _KNOWN for flag in flags):
        text.append("unknown_mark")  # set by a newer version: said, not dropped
    return (who, text) if view.spoken else ([], who + text)


def legend(view: View, more: Iterable[str] = (), plain: bool = False) -> list[tuple[str, str]]:
    """Each mark that this document uses, with its meaning. `plain`: of a format without any styling."""
    used = {key for s in view.segments for group in marks(view, s) for key in group} | set(more)
    out = [(view.t(key), view.t(f"legend_{key}")) for key in _MARKS if key in used]
    if any(w.get("alt") is not None for s in view.segments for w in s.get("words") or []):
        out.append(("[…]", view.t("legend_alt")))
        if plain and any(w.get("alt_span") for s in view.segments for w in s.get("words") or []):
            out.append(("…".join(RUN), view.t("legend_run")))
    others = [str(w.get("alt") or "") for s in view.segments for w in s.get("words") or []]
    if plain:
        out.append(("[ ] ‹ ›", view.t("legend_own_signs")))
    elif any(map(has_signs, others)):
        out.append(("\\[ \\] \\‹ \\›", view.t("legend_other_signs")))
    if view.has_signs and not plain:
        out.append(("[ ] ‹ ›", view.t("legend_own_signs_styled")))
    if view.timed and any("no_timing" in (s.get("flags") or []) for s in view.segments):
        out.append(("≈", view.t("legend_rough")))
    return out
