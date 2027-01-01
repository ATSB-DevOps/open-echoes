"""Picture opinions are independent of OCR and never produce transcript lines."""

from __future__ import annotations

import base64
import hashlib
import json
from pathlib import Path

from ..errors import JobError
from ..job import Job
from ..sandbox import run_op
from ..sandbox.made import read_made


def describe(job: Job, data: bytes, mime: str) -> dict:
    request = {"mime": mime, "image_base64": base64.b64encode(data).decode(), "language": job.context["language"]}
    try:
        answer = job.api.generate("describe_picture", request)
    except JobError as error:
        # Error responses do not expose a call id. Match the register by job and canonical input.
        fingerprint = hashlib.sha256(json.dumps(request, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        if error.code == "policy_denied":
            reason = "ai_off" if error.message.startswith("AI is switched off") else "policy"
            return {"reason": reason, "input_sha256": fingerprint}
        if error.retryable and error.code not in ("model_output_invalid", "model_error"):
            raise
        return {"reason": "failed", "input_sha256": fingerprint}
    result = answer.get("output") or {}
    call = answer.get("model_call_id")
    if isinstance(result, dict):
        kind, title, body = (result.get(k) for k in ("kind", "title", "description"))
        if kind in ("decoration", "text_only") and title == body == "":
            return {"outcome": kind, "model_call_id": call}
        if kind == "content" and all(isinstance(v, str) and v.strip() and len(v) <= n for v, n in ((title, 120), (body, 1500))):
            return {"outcome": "described", "model_call_id": call, "title": title, "description": body}
    return {"reason": "failed"}


def describe_pictures(job: Job) -> dict:
    job.at("reading", 0.01)
    context = job.context
    item = context["item"]
    source = job.api.download(context["source_blob_id"], job.folder / "source", item.get("sha256"))
    found = run_op(
        "documents.ops.inventory",
        workdir=job.folder,
        timeout=600,
        check=job.check,
        path=str(source.resolve()),
        filename=item.get("filename") or "",
        mime=item.get("mime") or "",
        folder=str(job.folder.resolve()),
        index=context.get("index"),
        page_counts=context.get("page_counts"),
    )
    pictures = found["pictures"]
    if context.get("index") is not None and not 0 <= context["index"] < len(pictures):
        raise JobError("result_refused", "A result file was not made in the expected way, so it was not used.")
    results = []
    for index, picture in enumerate(pictures):
        job.at("reading", (index + 1) / (len(pictures) + 1))
        if context.get("index") not in (None, index):
            continue
        if context.get("index") == index and (picture["places"] != context.get("places") or not picture.get("path")):
            raise JobError("result_refused", "A result file was not made in the expected way, so it was not used.")
        entry = {k: picture.get(k) for k in ("places", "original_sha256", "width", "height", "reason")}
        entry.update(outcome=picture.get("outcome", "not_described"), index=index)
        if picture.get("path"):
            path = job.folder / Path(picture["path"]).name
            mime = picture["mime"]
            data = read_made(path, job.folder)
            blob = job.api.upload(path, kind="picture", name="picture" + path.suffix, mime=mime)
            if context.get("clean_sha256") and blob["sha256"] != context["clean_sha256"]:
                raise JobError("result_refused", "A result file was not made in the expected way, so it was not used.")
            entry["blob_id"] = blob["id"]
            if context.get("index") == index or (not entry["reason"] and entry["outcome"] != "blank"):
                entry.update(reason=None, outcome="not_described")
                entry.update(describe(job, data, mime))
        results.append(entry)
    return {"pictures": results, "tiny": found["tiny"]}
