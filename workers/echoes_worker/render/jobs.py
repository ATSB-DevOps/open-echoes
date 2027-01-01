"""export and report jobs."""

from __future__ import annotations

from ..errors import JobError
from ..job import Job
from ..sandbox import run_op

_FILES = {
    "pictures_pdf": ("pictures.pdf", "application/pdf"),
    "docx": ("transcript.docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    "pdf": ("transcript.pdf", "application/pdf"),
    "txt": ("transcript.txt", "text/plain; charset=utf-8"),
    "json": ("transcript.json", "application/json"),
    "srt": ("transcript.srt", "application/x-subrip"),
    "vtt": ("transcript.vtt", "text/vtt"),
    "statement_pdf": ("statement.pdf", "application/pdf"),
    "section90a_pdf": ("section-90a-particulars.pdf", "application/pdf"),
    "disposal_certificate": ("disposal-certificate.pdf", "application/pdf"),
    "xlsx": ("report.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
}


def _make(job: Job, op: str, context: dict, form: str, name: str | None = None, sent_as: str | None = None) -> dict:
    default, mime = _FILES[form]
    name = name or default
    target = job.folder / name
    run_op(
        op,
        workdir=job.folder,
        timeout=900,
        check=job.check,
        context=context,
        format=form,
        target=str(target.resolve()),
    )
    blob = job.api.upload(target, kind="export", name=sent_as or name, mime=mime)
    target.unlink()
    return {"path": name, "blob_id": blob["id"], "sha256": blob["sha256"]}


def export_job(job: Job) -> dict:
    context = job.context
    form = context.get("format")
    if form != "evidence_pack":
        if form == "pdf" and context.get("statement"):
            form = "statement_pdf"
        if form not in _FILES or form == "xlsx":
            raise JobError("unknown_format", "This export format is not known.")
        for needed in ("statement", "disposal"):
            if form.startswith(needed) and not context.get(needed):
                raise JobError("bad_request", "The export job is missing its data.")
        name = sent_as = None
        if (rendition := context.get("rendition")) and form in ("docx", "pdf", "txt", "json", "srt", "vtt"):
            name = f"{rendition['kind']}.{form}"
            # The API gives a translated file such a name, too.
            sent_as = f"OUT-OF-DATE {name}" if rendition.get("stale") else None
        job.at("rendering", 0.1)
        return {"blob_id": _make(job, "render.ops.export", context, form, name, sent_as)["blob_id"]}

    plain = {k: v for k, v in context.items() if k not in ("rendition", "statement", "statements", "pictures")}
    plan: list[tuple[dict, str, str | None]] = [(plain, f, None) for f in ("pdf", "docx", "json", "section90a_pdf")]
    if context.get("pictures"):
        plan.append((context, "pictures_pdf", None))
    for number, statement in enumerate(context.get("statements") or [], 1):
        plan.append(({**plain, "statement": statement}, "statement_pdf", f"statement-{number}.pdf"))
    members = []
    for done, (data, each, name) in enumerate(plan):
        job.at("rendering", 0.05 + 0.9 * done / len(plan))
        members.append(_make(job, "render.ops.export", data, each, name))
    job.at("packing", 0.96)
    return {"members": members}


def report_job(job: Job) -> dict:
    form = job.context.get("format")
    if form not in ("pdf", "xlsx"):
        raise JobError("unknown_format", "This report format is not known.")
    job.at("rendering", 0.1)
    return {"blob_id": _make(job, "render.ops.report", job.context, form, f"report.{form}")["blob_id"]}
