"""Functions that make files. Run through the sandbox, because they lay out text from untrusted sources."""

from __future__ import annotations

import base64
import hashlib
import io
import json
import re
from pathlib import Path

from jinja2 import Environment, FileSystemLoader, StrictUndefined
from markupsafe import Markup

from ..errors import JobError
from . import certificates, subtitles
from .alerts import alerts
from .common import SANS, SERIF, STATUSES, View, escaped, in_line, indented, legend, marks, one_line, parts
from .show import value


def _css(text: object) -> Markup:
    """Safe inside a CSS string."""
    return Markup(re.sub(r"[^\w .,:;()/\-·–]", lambda m: f"\\{ord(m[0]):x} ", str(text or "").replace("\n", " ")))  # noqa: S704


_MOST_ROWS = 3000  # in the tables of a report as PDF
_MOST_NAMED = 8  # tables named on the first page

_jinja = Environment(
    loader=FileSystemLoader(Path(__file__).parent / "templates"),
    autoescape=True,
    undefined=StrictUndefined,
    trim_blocks=True,
    lstrip_blocks=True,
)
_jinja.filters["css"] = _css
_jinja.tests["hash"] = lambda text: bool(re.fullmatch(r"[0-9a-fA-F]{40,128}", str(text)))


def _pdf(template: str, view: View, target: str, footer: str, **values: object) -> None:
    from .pdf import write_pdf

    values.setdefault("landscape", False)
    values.setdefault("alarm", False)  # the foot of every page says that something is wrong
    values.setdefault("lang", view.t.locale)
    values.setdefault("classification", view.item.get("classification"))
    values.setdefault("level", view.level())
    values.setdefault("organisation", view.c.get("organisation") or "")
    html = _jinja.get_template(template).render(t=view.t, item=view.item, footer=footer, sans=SANS, serif=SERIF, **values)
    write_pdf(html, target)


def _transcript_pdf(view: View, target: str) -> None:
    t, rendition = view.t, view.c.get("rendition") or {}
    kind = rendition.get("kind") or "transcript"
    translation = kind == "translation"
    translated = {s["segment_id"]: s for s in rendition.get("segments") or []}
    language = t.language(rendition.get("language"))
    rows = []
    if kind in ("transcript", "translation"):
        gaps = view.capture.lines()
        gap = lambda n: [{"gap": text, "where": at} for at, text in gaps.get(n, [])]  # noqa: E731
        for n, s in enumerate(view.segments):
            rows += gap(n)
            line = translated.get(s["id"]) or {}
            flags = s.get("flags") or []
            who, said = marks(view, s)
            if translation and not line.get("text") and not s["text"].strip():
                continue
            rows.append(
                {
                    "where": view.where(s),
                    "speaker": view.speaker(s),
                    "language": s.get("language"),
                    "parts": parts(view, s),
                    "who_marks": [t(key) for key in who],
                    "marks": [t(key) for key in said],
                    "rough": view.timed and "no_timing" in flags,
                    "translation": line.get("text") or "",
                    "translation_marks": [t(key) for key in view.line_marks(line)],
                }
            )
        rows += gap(len(view.segments))
    _pdf(
        "transcript.html",
        view,
        target,
        footer=f"Echoes · {view.item.get('id') or ''}",
        doc_title=view.item.get("title") or t("transcript"),
        landscape=translation,
        heading=t.any(kind) + (f": {language}" if language else ""),
        rows=view.about(),
        capture=view.capture,
        speakers=view.people(),
        points=[{"text": p["text"], "where": view.cites(p["segment_ids"])} for p in rendition.get("points") or []]
        if kind == "summary"
        else None,
        entities=[{**e, "where": view.cites(e["segment_ids"])} for e in rendition.get("entities") or []]
        if kind == "extraction"
        else None,
        gaps=rendition.get("gaps") or [],
        segments=rows,
        translation=translation,
        language=language,
        language_code=rendition.get("language") or "",
        timed=view.timed,
        spoken=view.spoken,
        alerts=alerts(view),
        notice=view.notice(rendition),
        legend=legend(view, [key for line in translated.values() for key in view.line_marks(line)]) if rows else [],
        warned=bool(rendition.get("stale")),
    )


def _picture(data: str | None) -> tuple[str, str]:
    """A signature picture, decoded and encoded again so that only clean pixels reach the document. When it cannot be shown, or
    shows nothing, a sentence with its SHA-256 stands in its place: one bad picture must not hold up the whole paper."""
    from PIL import Image

    code = str(data or "").split(",")[-1]
    raw = code.encode("utf-8", "replace")
    try:
        raw = base64.b64decode(code, validate=True)
        Image.MAX_IMAGE_PIXELS = 20_000_000
        with Image.open(io.BytesIO(raw), formats=("PNG",)) as image:
            image.thumbnail((1200, 600))
            layer = image.convert("RGBA")
            page = Image.new("RGB", layer.size, "white")  # PDF/A readers and printers handle no-alpha best
            page.paste(layer, mask=layer.getchannel("A"))
            out = io.BytesIO()
            page.save(out, "PNG")
            low, high = page.convert("L").getextrema()
    except Exception:  # whatever a damaged or hostile picture makes the decoder say
        return "", f"signature_unreadable {hashlib.sha256(raw).hexdigest()}"
    if high - low < 12:
        return "", f"signature_empty {hashlib.sha256(raw).hexdigest()}"
    return base64.b64encode(out.getvalue()).decode(), ""


# How the forms that came with Echoes ended until they said nothing about the read-back any more.
_CLOSINGS = (
    "This statement has been read back to me in a language I understand. I was invited to correct it, and it is a true record of "
    "what I said.",
    "Pernyataan ini telah dibacakan semula kepada saya dalam bahasa yang saya fahami. Saya telah diberi peluang membetulkannya "
    "dan ia adalah rekod yang benar tentang apa yang saya katakan.",
    "This record has been read back and agreed by those present.",
    "Rekod ini telah dibacakan semula dan dipersetujui oleh mereka yang hadir.",
)


def _closing(view: View, text: str, confirmed: bool) -> tuple[str, str]:
    """The last words of the form, and a remark about them. A form can say that the statement was read back and agreed. Unless
    that is recorded and still holds, our own old sentences are left out and other words get the remark."""
    if confirmed or not text.strip():
        return text, ""
    kept = " ".join(text.split())
    for sentence in _CLOSINGS:
        kept = kept.replace(sentence, "").strip()
    if kept == " ".join(text.split()):
        return text, view.t("closing_unproved")
    return kept, view.t("closing_left_out") + (f" {view.t('closing_unproved')}" if kept else "")


_CODES = ("signer_refused", "signer_unavailable", "signature_invalid", "text_wrong", "speaker_unclear", "other")


_CORRECTION = {"block_id", "before", "after"}
_OTHER = {"id", "status", "version", "template_name", "language"}
_READBACK = {"language", "method", "interpreter_name", "corrections", "confirmed", "at", "by"}
_SIGNATURE = {"id", "signer_name", "signer_role", "method", "image_png_base64", "consent_text", "signed_at", "recorded_by",
              "handed_over"}  # fmt: skip
# Every field of a statement that this export knows (contract section 16), also those that it leaves out on purpose.
_FIELDS: dict[str, set[str]] = {
    "": {
        "id", "item_id", "item_title", "classification", "language", "my_role", "status", "template", "header", "blocks",
        "version", "readback", "interpreter_dropped", "marks_removed", "speaker_named", "signed_without_handover",
        "other_unlocked", "other_unlocked_at_lock", "signatures", "sent_back", "gaps", "supplementary_to", "drafting",
        "locked_at", "sha256", "content_sha256", "returned_reason", "last_edited_by", "worked_on_by_me", "lockers",
        "lock_valid", "model_calls", "department_id", "created_at", "created_by",
    },
    "template": {"id", "name", "language", "style", "header_fields", "opening", "closing", "built_in", "department_id"},
    "template.header_fields": {"key", "label", "required"},
    "blocks.speaker_confirmed": {"by", "at", "how"},
    "readback": _READBACK,
    "readback.corrections": _CORRECTION,
    "signatures": _SIGNATURE,
    "signed_without_handover": {"version", "signature_id", "signer_role", "signer_name", "handed_over"},
    "sent_back": {"version", "by", "at", "code", "signer", "reason", "content_sha256", "readback", "signatures"},
    "sent_back.readback": _READBACK,
    "sent_back.readback.corrections": _CORRECTION,
    "sent_back.signatures": _SIGNATURE,
    "marks_removed": {"block_id", "segment_ids", "by", "at", "version", "how", "moved_to", "confirmed"},
    "speaker_named": {"segment_id", "block_ids", "speaker", "version", "by", "at"},
    "other_unlocked": _OTHER,
    "other_unlocked_at_lock": _OTHER,
}  # fmt: skip
_BLOCK = {"id", "type", "segment_ids", "origin", "speaker_unknown", "speaker_confirmed"}
_WORDS = {"qa": ("question", "answer"), "para": ("text",)}
_NO_WORDS = re.compile(r"[0-9a-fA-F-]{16,}|\d{4}-\d\d-\d\d(T[\d:.]+(Z|[+-]\d\d:\d\d)?)?")  # ids, hashes and times


def _says(value: object) -> bool:
    """Whether there is text in it that somebody would miss."""
    if isinstance(value, dict):
        return any(map(_says, value.values()))
    if isinstance(value, list):
        return any(map(_says, value))
    return isinstance(value, str) and bool(value.strip()) and not _NO_WORDS.fullmatch(value.strip())


def _names(view: View, fields: list[str]) -> str:
    fields = list(dict.fromkeys(view.short(f, 40) for f in fields))
    return ", ".join(fields[:_MOST_NAMED]) + (f" (+{len(fields) - _MOST_NAMED})" if len(fields) > _MOST_NAMED else "")


def _inside(value: object, path: str) -> list[dict]:
    """The objects at a place like "sent_back.signatures", through lists. The whole itself at ""."""
    here = [value]
    for step in path.split(".") if path else []:
        found = [one.get(step) for one in here if isinstance(one, dict)]
        here = [x for one in found for x in (one if isinstance(one, list) else [one])]
    return [one for one in here if isinstance(one, dict)]


def _unknown_fields(view: View, statement: dict) -> str:
    """The names of fields with text that a later version of Echoes added. What they say may matter, so they are named."""
    found = []
    for place, known in _FIELDS.items():
        for one in _inside(statement, place):
            found += [f"{place}.{k}" if place else k for k, v in one.items() if k not in known and _says(v)]
    return _names(view, found)


def _block(view: View, block: dict) -> dict:
    """A part of the statement with what to print. Nothing in it that has words is left out without a word."""
    t, kind = view.t, str(block.get("type") or "")
    printed = _WORDS.get(kind, ("question", "answer", "text"))
    notes = []
    if kind not in _WORDS:
        notes.append(t("block_unknown", code=view.quoted(view.short(kind or "–", 40))))
    if left := [k for k, v in block.items() if k not in _BLOCK and k not in printed and _says(v)]:
        notes.append(t("block_fields_unknown", names=_names(view, left)))
    words = "\n".join(str(block[k]) for k in printed if block.get(k))
    more = {"text": words, "where": view.cites(block.get("segment_ids")), "unknown": block.get("speaker_unknown") is True}
    return {**block, **more, "notes": notes}


def _read_back(view: View, readback: dict) -> str:
    t, method, who = view.t, readback.get("method"), readback.get("interpreter_name")
    values = {"language": t.language(readback.get("language")) or "–", "when": view.dates.moment(readback.get("at")) or "–"}
    if method in ("officer_read", "interpreter", "self_read"):
        return t(f"readback_{method}", who=view.person(who), **values)
    known = (
        t("readback_unknown", code=view.quoted(view.short(method, 40)), **values) if method else t("readback_no_method", **values)
    )
    return known + (f" {t('interpreter')}: {view.person(who)}." if who else "")


def _hand(signature: dict, statement: dict) -> str:
    """Key of the line that says on whose device a witness or an interpreter signed. Only a plain yes counts as handed over."""
    if signature.get("signer_role") == "officer":
        return ""
    listed = {x.get("signature_id"): x.get("handed_over") for x in statement.get("signed_without_handover") or []}
    given = listed.get(signature["id"]) if signature.get("id") in listed else signature.get("handed_over")
    return "hand_true" if given is True else "hand_false" if given is False else "hand_unknown"


def _sent_back(view: View, version: dict, statement: dict) -> dict:
    """A version that no longer counts. Its signatures are named without their pictures, so that nobody takes them for valid."""
    t, d, code = view.t, view.dates, version.get("code")
    signer = view.known("role", version["signer"]) if version.get("signer") else "–"
    key = "none" if code is None else code if code in _CODES else "unknown"
    readback, by = version.get("readback"), version.get("by")
    rows = [
        (t("sent_back_why"), t(f"sent_back_{key}", signer=signer)),
        (
            t("sent_back_by"),
            t("made_by", when=d.moment(version.get("at")), who=view.person(by)),
        ),
        # Somebody typed this: in one line and in quotation marks, so that it cannot look like a row of ours.
        (t("sent_back_words"), view.quoted(version["reason"]) if version.get("reason") else ""),
    ]
    signed = [
        t(
            "sent_back_signature",
            name=view.person(g.get("signer_name")),
            role=view.known("role", g.get("signer_role")),
            when=d.moment(g.get("signed_at")) or t("no_time"),
            method=view.known("method", g.get("method")),
        )
        + (f" {t(hand)}" if (hand := _hand(g, statement)) else "")
        for g in version.get("signatures") or []
    ]
    rows += [(t("sent_back_signed") if n == 0 else " ", text) for n, text in enumerate(signed or [t("sent_back_nobody")])]
    if readback:
        said = t("readback_ok" if readback.get("confirmed") is True else "readback_unsaid")
        rows.append((t("readback"), f"{_read_back(view, readback)} {said}"))
    rows.append((t("content_sha"), version.get("content_sha256")))
    return {"title": t("sent_back_version", version=version.get("version")), "rows": rows}


def _traces(view: View, statement: dict) -> tuple[str, list[dict]]:
    """What people changed about the marks for unknown speakers, their names and the interpreter: a sentence and boxes."""
    t = view.t
    numbers = {
        b.get("id"): f"{t('q')}{n}" if b.get("type") == "qa" else t("item_number", number=n)
        for n, b in enumerate(statement.get("blocks") or [], 1)
    }

    def parts_named(ids: list[str]) -> str:
        found = [numbers[i] for i in numbers if i in ids]  # in the order of the statement
        return ", ".join(found + [t("item_gone")] * (len(found) < len(set(ids))))

    def done(entry: dict) -> str:
        when = view.dates.moment(entry.get("at"))
        return t("in_version", when=when, who=view.person(entry.get("by")), version=entry.get("version"))

    boxes = []
    for m in statement.get("marks_removed") or []:
        what = {
            "block_removed": t("mark_block_removed"),
            "link_removed": t("mark_link_removed", block=parts_named([m["block_id"]])),
        }
        moved = m.get("moved_to") or []
        rows = [
            (t("mark_what"), what.get(m.get("how"), t("mark_other"))),
            (t("words_at"), view.cites(m.get("segment_ids")) or t("words_gone")),
            (t("mark_by"), done(m)),
            (t("mark_moved"), t("mark_moved_to", blocks=parts_named(moved)) if moved else t("mark_moved_nowhere")),
            (t("mark_confirmed"), t("mark_was_confirmed") if m.get("confirmed") is True else ""),
        ]
        boxes.append({"title": t("mark_removed"), "rows": rows})
    for n in statement.get("speaker_named") or []:
        label = str(n.get("speaker") or "–")
        name = view.name(label)
        rows = [
            (t("words_at"), view.cites([n["segment_id"]]) or t("words_gone")),
            (t("named_as"), name if name == view.person(label) else f"{name} ({view.person(label)})"),
            (t("named_by"), done(n)),
            (t("named_used"), parts_named(n.get("block_ids") or [])),
        ]
        boxes.append({"title": t("speaker_named"), "rows": rows})
    if others := statement.get("other_unlocked_at_lock"):
        rows = [
            (
                view.person(o.get("template_name") or t("statement")),
                t(
                    "other_statement",
                    version=o.get("version"),
                    status=view.known("status", o.get("status")),
                    language=t.language(o.get("language")) or "–",
                    id=o.get("id"),
                ),
            )
            for o in others
        ]
        boxes.append({"title": t("others_unlocked"), "rows": rows})
    dropped = [str(v) for v in statement.get("interpreter_dropped") or []]
    key = "interpreter_dropped" if len(dropped) == 1 else "interpreters_dropped"
    return t(key, versions=", ".join(dropped)) if dropped else "", boxes


def _statement_pdf(view: View, target: str) -> None:
    t, d, s = view.t, view.dates, view.c["statement"]
    # The document speaks the language of the statement, whatever language its exporter reads.
    language = s.get("language") or (s.get("template") or {}).get("language")
    if language in ("en", "ms") and language != t.locale:
        view = View({**view.c, "locale": language})
        t, d = view.t, view.dates
    template = s.get("template") or {}
    status = s.get("status")
    known = status in STATUSES
    kind = view.item.get("kind") or ""
    fields = template.get("header_fields") or []
    header = s.get("header") or {}
    rows = [(f["label"], header.get(f["key"]) or "–") for f in fields]
    rows += [(k, v) for k, v in header.items() if k not in {f["key"] for f in fields}]
    blocks = s.get("blocks") or []
    number = {b.get("id"): n for n, b in enumerate(blocks, 1)}
    readback = s.get("readback")
    # Going back to the text takes a read-back its force, whatever the record still holds.
    counts = status not in ("draft", "in_review")
    text = _read_back(view, readback) if readback else None
    confirmed = counts and (readback or {}).get("confirmed") is True
    closing, closing_note = _closing(view, template.get("closing") or "", confirmed)
    pictures = {n: _picture(g.get("image_png_base64")) for n, g in enumerate(s.get("signatures") or [])}
    unseen = {n: note.split() for n, (_, note) in pictures.items()}
    # The API checks the lock. Only its plain yes lets a lock pass without a word.
    broken = s.get("lock_valid") is False
    # Said only of what this record shows: a signature of the witness, and a yes at the read-back.
    lead = t("source_lead")
    dropped, traces = _traces(view, s)
    if not broken and any(g.get("signer_role") == "witness" for g in s.get("signatures") or []):
        lead = t("source_lead_signed", did=t("did_confirm_and_sign" if confirmed else "did_sign"))
    ai = [f"{t('q') if b.get('type') == 'qa' else ''}{n}" for n, b in enumerate(blocks, 1) if b.get("origin") == "ai"]
    at = d.moment(s.get("locked_at"))
    holds = status == "locked" and not broken
    label = t("lock_failed") if broken else t("locked_on", when=at) if at and holds else view.known("status", status)
    label += f". {t('version')} {s.get('version')}" + (f". {t('was_locked', when=at)}." if at and not holds else "")
    name = view.person(template.get("name") or t("statement"))
    parent = s.get("supplementary_to")
    _pdf(
        "statement.html",
        view,
        target,
        # Also on every page, because pages are copied one by one.
        footer=(t("lock_failed").upper() if broken else "Echoes")
        + f" · {t('statement')} {s.get('id')} · {t('version')} {s.get('version')}",
        alarm=broken,
        doc_title=name,
        lang=language or t.locale,
        status=label,
        lock=t("lock_broken") if broken else t("lock_unchecked") if holds and s.get("lock_valid") is not True else "",
        broken=broken,
        # Only of a status that is known can it be said that it is not the last one.
        not_final="" if status == "locked" else t("not_final" if known else "final_unknown"),
        left_out=t("fields_unknown", names=fields) if (fields := _unknown_fields(view, s)) else "",
        supplementary=t("supplementary", id=parent) if parent else None,
        header=rows,
        # Repeated above the signatures on every page that has some, so that none stands there without what was signed.
        signed_text=". ".join([name, f"{t('statement_no')} {s.get('id')}", f"{t('version')} {s.get('version')}"]),
        opening=template.get("opening") or "",
        closing=closing,
        closing_note=closing_note,
        contradiction=" ".join(view.cautions()),
        blocks=[_block(view, b) for b in blocks],
        readback=text,
        # Only a plain yes counts. What a witness did is never filled in from what is missing.
        confirmed=t("readback_ok") if confirmed else t("readback_unsaid") if counts else t("readback_void"),
        corrections=[{**c, "number": number.get(c.get("block_id"), "–")} for c in (readback or {}).get("corrections") or []],
        signatures=[
            {
                "name": view.person(g.get("signer_name")),
                "hand": _hand(g, s),
                "role": view.known("role", g.get("signer_role")),
                "method": view.known("method", g.get("method")),
                "when": d.moment(g.get("signed_at")) or t("no_time"),
                "consent": view.quoted(g["consent_text"]) if g.get("consent_text") else "",
                "image": pictures[n][0],
                "unseen": t(unseen[n][0], sha=unseen[n][1]) if unseen[n] else "",
            }
            for n, g in enumerate(s.get("signatures") or [])
        ],
        alerts=alerts(view),
        alerts_lead=lead,
        dropped=dropped,
        traces=traces,
        traces_title=t("traces_and_others" if s.get("other_unlocked_at_lock") else "traces"),
        sent_back=[_sent_back(view, version, s) for version in s.get("sent_back") or []],
        record=[
            (t("statement_no"), s.get("id")),
            (t("version"), str(s.get("version"))),
            (t("content_sha"), s.get("content_sha256") or s.get("sha256")),
            (t("file"), view.item.get("filename")),
            (t("sha"), view.item.get("sha256")),
            (t("made"), d.moment(view.c.get("generated_at"))),
        ],
        ai_note=t(
            "ai_blocks" if status in ("read_back", "signed", "locked") else "ai_blocks_open" if known else "ai_blocks_unknown",
            source=t({"document": "from_document", "image": "from_image", "web": "from_web"}.get(kind, "from_recording")),
            list=", ".join(ai),
        )
        if ai
        else "",
    )


def _certificate(view: View, target: str, content: dict) -> None:
    _pdf("certificate.html", view, target, footer=f"Echoes · {view.item.get('id') or ''}", **content)


def _cells(rows: list[dict]) -> list[tuple[list[str], list[str]] | None]:
    """The cells of each row of a table and of its translation, where both have as many as the other rows of that table.
    A row that somebody wrote with more or fewer bars is None and shown as it was written: no cell moves to another column."""
    from collections import Counter

    from ..documents.tables import cells_of, plain

    counts = [len(cells_of(row["source"])) for row in rows]
    names = [found[0] if (found := re.match(r"page\d+/t\d+(?=/r)", row.get("locator") or "")) else None for row in rows]
    of_table: dict[str, Counter[int]] = {}
    for count, name in zip(counts, names, strict=True):
        if name:
            of_table.setdefault(name, Counter())[count] += 1
    usual = {name: some.most_common(1)[0][0] for name, some in of_table.items()}
    out: list[tuple[list[str], list[str]] | None] = []
    for n, row in enumerate(rows):
        ours, theirs = cells_of(row["source"]), cells_of(row["translation"] or "")
        beside = counts[max(n - 1, 0) : n] + counts[n + 1 : n + 2]  # a page that a model read has no names for its tables
        fits = counts[n] == usual[names[n]] if names[n] else counts[n] in beside
        whole = len(ours) > 1 and len(ours) == len(theirs) and fits
        out.append(([plain(c) for c in ours], [plain(c) for c in theirs]) if whole else None)
    return out


_OF_TABLE = re.compile(r"(page\d+)/t(\d+)(?=/r)")


def _is_head(rows: list[list[str]]) -> bool:
    """Whether the first row of a table names its columns: it has words only, and the rows below have figures."""
    first, below = rows[0], rows[1:]
    if len(below) < 2 or sum(map(bool, first)) < 2 or any(ch.isdigit() for cell in first for ch in cell):
        return False
    counted = [any(ch.isdigit() for ch in (row[-1] if len(row) == 2 else " ".join(row))) for row in below]
    return 2 * sum(counted) >= len(below)


def _sections(pairs: list[dict]) -> list[dict]:
    """The rows in order, each table that names its columns by itself, so that the names stand on each sheet that it goes over.
    A table that goes on over a page of the source without them stays one."""
    out: list[dict] = [{"head": None, "pairs": []}]
    at = 0
    while at < len(pairs):
        found = _OF_TABLE.match(pairs[at].get("locator") or "") if pairs[at]["cells"] else None
        end = at
        while found and end < len(pairs) and pairs[end]["cells"] and len(pairs[end]["cells"][0]) == len(pairs[at]["cells"][0]):
            now = _OF_TABLE.match(pairs[end].get("locator") or "")
            named = not any(map(str.isdigit, "".join(pairs[end]["cells"][0])))
            if not now or (now[0] != found[0] and (now[1] == found[1] or named)):
                break
            found, end = now, end + 1
        if end > at and _is_head([pair["cells"][0] for pair in pairs[at:end]]):
            out += [{"head": pairs[at], "pairs": pairs[at + 1 : end]}, {"head": None, "pairs": []}]
            at = end
        else:
            end = max(end, at + 1)
            out[-1]["pairs"] += pairs[at:end]
            at = end
    return [section for section in out if section["pairs"]] or out[:1]


def bilingual(context: dict, rows: list[dict], language: str, target: str) -> None:
    from .common import clean

    rows = [{**row, "text": row["source"]} for row in rows]
    view = View({**context, "segments": rows})
    t = view.t
    pairs = []
    last = 0
    rows = clean(rows)
    for row, cells in zip(rows, _cells(rows), strict=True):
        if not row["source"].strip() and not (row["translation"] or "").strip():
            continue
        who, said = marks(view, row)
        shown = parts(view, row)
        pairs.append(
            {
                **row,
                "mark": row["page"] if row["page"] and row["page"] != last else None,
                "parts": shown,
                "cells": cells if not any(part["differs"] or part["alt"] for part in shown) else None,
                "marks": [t(key) for key in who + said],
            }
        )
        last = row["page"]
    facts = [(t("records"), text) for text in view.cautions()]
    facts += [(t("file"), view.item.get("filename")), (t("sha"), view.item.get("sha256"))]
    if view.item.get("certified_at") and context.get("certification"):
        facts.append((t("status"), view.certificate()))
    _pdf(
        "bilingual.html",
        view,
        target,
        footer=f"Echoes · {view.item.get('id') or ''}",
        doc_title=view.item.get("title") or view.t("bilingual"),
        landscape=True,
        rows=facts,
        sections=_sections(pairs),
        heading=f"{t('bilingual')}: {t('original_text')} – {t.language(language)}",
        alerts=alerts(view),
        notice=(t("older_lines") + " ") * any(row.get("older_translation") for row in pairs)
        + (t("numbers_lines") + " ") * any(row.get("numbers_translation") for row in pairs)
        + t.translation_notice([bool(row.get("edited_translation")) for row in pairs]),
        legend=legend(
            view, [key for key in ("edited", "older", "numbers") if any(row.get(f"{key}_translation") for row in pairs)]
        ),
        language=view.t.language(language),
        language_code=language,
    )


def _text(view: View) -> str:
    t, rendition = view.t, view.c.get("rendition") or {}
    kind = rendition.get("kind") or "transcript"
    lines = [one_line(view.item.get("title") or t("transcript")), ""]
    lines += [f"{name}: {one_line(str(text))}" for name, text in view.about() if text]
    warnings = alerts(view)
    if warnings:
        lines += ["", t("warnings"), *(one_line(f"! {w['text']} {w['answer']}") for w in warnings)]
    report = view.capture.rows()
    if report:
        lines += ["", view.capture.title, view.capture.lead, *(f"{name}: {text}" for name, text in report)]
    language = t.language(rendition.get("language"))
    lines += ["", t.any(kind) + (f": {language}" if language else ""), ""]
    if view.notice(rendition):
        lines += [view.notice(rendition), ""]
    own = lambda text: indented(escaped(text))  # noqa: E731
    if kind == "summary":
        lines += [f"{n}. {own(p['text'])} [{view.cites(p['segment_ids'])}]" for n, p in enumerate(rendition["points"], 1)]
    elif kind == "extraction":
        lines += [f"{own(e['type'])}: {own(e['text'])} [{view.cites(e['segment_ids'])}]" for e in rendition["entities"]]
        if rendition.get("gaps"):
            lines += ["", t("gaps"), *(f"- {own(g['question'])} {own(g['why'])}" for g in rendition["gaps"])]
    else:
        translated = {s["segment_id"]: s for s in rendition.get("segments") or []}
        gaps = view.capture.lines()
        gap = lambda n: [line for at, text in gaps.get(n, []) for line in (f"[{at}] [{text}]", "")[: 1 + (kind == "translation")]]  # noqa: E731
        for n, s in enumerate(view.segments):
            lines += gap(n)
            name = escaped(one_line(view.speaker(s)))
            line = translated.get(s["id"]) or {}
            text = indented(in_line(view, s))
            who, said = marks(view, s)
            doubted = "; ".join(escaped(one_line(p["text"])) for p in parts(view, s) if p["differs"] and not p["alt"])
            notes = [t(key) + (f": {doubted}" if key.startswith("differs") and doubted else "") for key in said]
            rough = " ≈" if view.timed and "no_timing" in (s.get("flags") or []) else ""
            # Everything that Echoes adds stands in brackets, also the name. So no line of a document can look like it.
            ahead = [f"{view.where(s)}{rough}", name, "; ".join(t(key) for key in who)]
            lines.append(" ".join([*(f"[{a}]" for a in ahead if a), text, *(f"[{n}]" for n in notes)]))
            if kind == "translation":
                other = own(line["text"]) if line.get("text") else f"[{t('not_translated')}]"
                lines += [f"    [{language}] {other}" + "".join(f" [{t(key)}]" for key in view.line_marks(line)), ""]
        lines += gap(len(view.segments))
        means = legend(view, [key for line in translated.values() for key in view.line_marks(line)], plain=True)
        if means:
            lines += ["", t("legend"), *(f"{mark}: {meaning}" for mark, meaning in means)]
    if kind in ("summary", "extraction"):
        lines += ["", t("legend"), f"[ ] ‹ ›: {t('legend_own_signs')}"]
    return "\n".join(lines) + "\n"


def _json(view: View) -> str:
    c = view.c
    out = {
        "schema": "echoes.export/1",
        # In words, for whoever opens only this file. What they stand for follows as data.
        "notices": [*view.cautions(), *(f"{w['text']} {w['answer']}" for w in alerts(view))],
        "audit_check": c.get("audit_check"),
        "record_check": c.get("record_check"),
        "generated_at": c.get("generated_at"),
        "generated_by": c.get("generated_by"),
        "organisation": c.get("organisation"),
        "item": view.item,
        "speakers": c.get("speakers") or [],
        "segments": view.segments,
        "warnings": c.get("warnings") or [],
    }
    if view.item.get("certified_at"):
        out["certification"] = {
            "certified_by": view.item.get("certified_by"),
            "certified_at": view.item["certified_at"],
            "open_marks": view.open_marks(),
            "note": (c.get("certification") or {}).get("note"),
            "statement": view.certificate(),
        }
    if c.get("rendition"):
        out["rendition"] = c["rendition"]
        out["rendition_notice"] = view.notice(c["rendition"])
    return json.dumps(out, ensure_ascii=False, indent=2) + "\n"


def export(context: dict, format: str, target: str) -> None:
    if context.get("redacted"):
        from .redacted import write

        write(context, format, target)
        return
    view = View(context)
    if format == "pictures_pdf":
        title = "Gambar" if view.t.locale == "ms" else "Pictures"
        _pdf("pictures.html", view, target, title, doc_title=title, paper=context["pictures"], where=view.where)
    elif format == "pdf":
        _transcript_pdf(view, target)
    elif format == "statement_pdf":
        _statement_pdf(view, target)
    elif format == "section90a_pdf":
        _certificate(view, target, certificates.section90a(view))
    elif format == "disposal_certificate":
        _certificate(view, target, certificates.disposal(view))
    elif format == "docx":
        from .docx_out import transcript

        transcript(view, target)
    elif format in ("srt", "vtt"):
        if not view.timed:
            raise JobError("no_times", "Subtitles can only be made from a recording.")
        if (view.c.get("rendition") or {}).get("kind") not in (None, "translation"):
            raise JobError("no_times", "Subtitles can only be made from a transcript or a translation.")
        Path(target).write_text(subtitles.render(view, format), encoding="utf-8")
    elif format in ("txt", "json"):
        Path(target).write_text(_text(view) if format == "txt" else _json(view), encoding="utf-8")
    else:
        raise JobError("unknown_format", "This export format is not known.")


def report(context: dict, format: str, target: str) -> None:
    r = context["report"]
    view = View({**context, "locale": r.get("locale"), "timezone": r.get("timezone"), "organisation": r.get("organisation")})
    r, t, d = view.c["report"], view.t, view.dates
    if format == "xlsx":
        from .xlsx_out import report as write

        write(view, target)
        return
    if format != "pdf":
        raise JobError("unknown_format", "This report format is not known.")
    show = lambda raw, kind: value(raw, kind, d, t("yes"), t("no"))  # noqa: E731
    right = {"int", "number", "percent", "usd", "duration_ms", "bytes"}
    sections = []
    room = _MOST_ROWS  # nobody reads thousands of rows on paper, and laying them out takes longer than a job may
    for s in r.get("sections") or []:
        every = s.get("rows") or []
        rows, room = every[:room], max(0, room - len(every))
        left_out = t("rows_left_out", all=f"{len(every):,}", shown=f"{len(rows):,}") if len(rows) < len(every) else None
        sections.append(
            {
                **s,
                "columns": [{**c, "right": c.get("type") in right} for c in s["columns"]],
                "rows": [[show(row.get(c["key"]), c.get("type", "text")) for c in s["columns"]] for row in rows],
                "left_out": left_out,
            }
        )
    short = [str(s["title"]) for s in sections if s["left_out"]]
    notes = [*(r.get("notes") or [])]
    first = t(
        "tables_cut",
        tables="; ".join(short[:_MOST_NAMED]) + (f" (+{len(short) - _MOST_NAMED})" if len(short) > _MOST_NAMED else ""),
    )
    for s in sections:
        s["widths"] = _widths(s["columns"], s["rows"]) if len(s["rows"]) > 150 else None
    widest = max((len(s["columns"]) for s in sections), default=0)
    period = r.get("period") or {}
    _pdf(
        "report.html",
        view,
        target,
        footer=f"Echoes · {r.get('kind')} · {d.moment(r.get('run_at'))}",
        doc_title=r["title"],
        landscape=widest > 6,
        dense=widest > 8,
        r=r | {"scope": r.get("scope") or "", "notes": notes},
        cut=first if short else "",
        rows=[
            (t("period"), f"{d.day(period.get('from'))} – {d.day(period.get('to'))}"),
            (t("scope"), r.get("scope")),
            (t("run_by"), r.get("run_by")),
            (t("run_at"), d.moment(r.get("run_at"))),
        ],
        figures=[{"label": f["label"], "value": show(f.get("value"), f.get("type", "text"))} for f in r.get("summary") or []],
        sections=sections,
    )


def _widths(columns: list[dict], rows: list[list[str]]) -> list[float]:
    """Shares of the page for a long table, from the longest texts. Short tables are fitted by the layout engine itself."""
    need = []
    for n, column in enumerate(columns):
        lengths = sorted(len(row[n]) for row in rows)
        need.append(min(60, max(6, len(column["label"]) * 0.7, lengths[-1] if column["right"] else lengths[-len(rows) // 50])))
    return [round(100 * x / sum(need), 2) for x in need]


def check() -> bool:
    """Lay out one line in three scripts, to prove at start-up that rendering works in the sandbox."""
    from .pdf import write_pdf

    write_pdf("<!DOCTYPE html><html lang='en'><title>check</title><p>Semak <span lang='ta'>கொ</span> 查</p>", "check.pdf")
    Path("check.pdf").unlink()
    return True


OPS = {"check": check, "export": export, "report": report, "bilingual": bilingual}
