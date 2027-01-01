"""Which function does which kind of job."""

from __future__ import annotations

from collections.abc import Callable

from .documents.describe import describe_pictures
from .documents.pipeline import ingest_document, ingest_web, translate_file
from .job import Job
from .llm.cited import extraction_job, statement_job, summary_job
from .llm.translate import translate_job
from .render.jobs import export_job, report_job
from .speech.pipeline import ingest_media

HANDLERS: dict[str, Callable[[Job], dict]] = {
    "ingest_media": ingest_media,
    "ingest_document": ingest_document,
    "ingest_web": ingest_web,
    "describe_pictures": describe_pictures,
    "translate": translate_job,
    "summary": summary_job,
    "extraction": extraction_job,
    "statement_draft": statement_job,
    "translate_file": translate_file,
    "export": export_job,
    "report": report_job,
}
