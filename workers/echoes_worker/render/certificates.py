"""Section 90A particulars sheet and disposal certificate."""

from __future__ import annotations

from .alerts import alerts
from .common import SHOWN, View
from .show import duration, size


def _both(view: View, english: str, malay: str) -> str:
    return malay if view.t.locale == "ms" else english


def section90a(view: View) -> dict:
    """Facts for a certificate under section 90A of the Evidence Act 1950. It makes no declaration for anybody."""
    item, c, d = view.item, view.c, view.dates
    evidence = c.get("evidence") or {}
    b = lambda en, ms: _both(view, en, ms)  # noqa: E731
    edited = sum(1 for s in view.segments if s.get("edited"))
    log_warning, log_part = _log_check(view)
    plain = b(
        "This sheet lists facts recorded by the system. It is not a certificate and makes no declaration. The "
        "wording needs review by a legal officer before anyone signs.",
        "Helaian ini menyenaraikan fakta yang direkodkan oleh sistem. Ia bukan perakuan dan tidak membuat sebarang "
        "perisytiharan. Kandungannya perlu disemak oleh pegawai undang-undang sebelum ditandatangani.",
    )
    warnings = alerts(view, every=True)
    engine = ", ".join(evidence.get("model_names") or [])
    unknown = b("not recorded", "tidak direkodkan")
    # From the record of each call. What the settings name today says nothing about them.
    hosts = [host or unknown for host in evidence.get("hosts") or ([None] if evidence.get("model_calls") else [])]
    return {
        "doc_title": b("Section 90A particulars", "Butiran Seksyen 90A"),
        "title": b("Particulars for a section 90A certificate", "Butiran untuk perakuan seksyen 90A"),
        "lead": b("Evidence Act 1950 (Act 56)", "Akta Keterangan 1950 (Akta 56)"),
        "warning": " ".join(filter(None, (log_warning, view.contradiction(), plain))),
        "parts": [
            {
                "title": b("The document", "Dokumen"),
                "rows": [
                    (b("Item ID", "ID item"), item.get("id")),
                    (b("Title", "Tajuk"), item.get("title")),
                    (b("Original file", "Fail asal"), item.get("filename")),
                    (b("File type", "Jenis fail"), item.get("mime")),
                    (b("Size", "Saiz"), size(item.get("size"))),
                    (b("Duration", "Tempoh"), duration(item["duration_ms"]) if item.get("duration_ms") else ""),
                    (b("SHA-256 of original", "SHA-256 fail asal"), item.get("sha256")),
                    (b("Received by the system", "Diterima oleh sistem"), d.moment(item.get("created_at"))),
                ],
            },
            {
                "title": b("The computer", "Komputer"),
                "texts": [
                    b(
                        "Models and hosts are from the record of each call. Names are those of the time of export.",
                        "Model dan hos adalah daripada rekod setiap panggilan. Nama adalah seperti semasa eksport.",
                    )
                ],
                "rows": [
                    (b("Organisation", "Organisasi"), c.get("organisation")),
                    (b("Department", "Jabatan"), c.get("department")),
                    (b("System at the time of export", "Sistem semasa eksport"), f"Echoes {c.get('app_version') or ''}".strip()),
                    (b("Recognition and text models", "Model pengecaman dan teks"), engine),
                    (b("Models run at", "Model dijalankan di"), ", ".join(hosts)),
                    (b("Exported", "Dieksport"), d.moment(c.get("generated_at"))),
                    (b("Exported by", "Dieksport oleh"), c.get("generated_by")),
                ],
            },
            {
                "title": b("How the transcript was produced", "Cara transkrip dihasilkan"),
                "texts": [
                    b(
                        "The original file was stored unchanged and its SHA-256 value was recorded on receipt. A "
                        "machine made the first text. Every later change by a person was recorded with name and time. "
                        "The first machine text is kept.",
                        "Fail asal disimpan tanpa perubahan dan nilai SHA-256 direkodkan semasa diterima. Teks pertama "
                        "dihasilkan oleh mesin. Setiap perubahan oleh manusia selepas itu direkodkan dengan nama dan "
                        "masa. Teks mesin yang pertama disimpan.",
                    )
                ],
                "rows": [
                    (b("Segments", "Segmen"), f"{len(view.segments):,}"),
                    (b("Segments changed by a person", "Segmen diubah oleh manusia"), f"{edited:,}"),
                    (b("Recorded revisions", "Pindaan direkodkan"), _count(evidence.get("revisions"))),
                    (b("Model calls", "Panggilan model"), _count(evidence.get("model_calls"))),
                    (
                        b("Certified in the system", "Disahkan dalam sistem"),
                        view.certificate() if item.get("certified_at") else view.t("not_certified"),
                    ),
                    (b("Last audit checkpoint", "Titik semak audit terakhir"), d.moment(evidence.get("checkpoint_at"))),
                ],
            },
            *_capture(view),
            *log_part,
            {
                "title": view.t("warnings"),
                "texts": [] if warnings else [view.t("no_warnings")],
                "notes": warnings,
            },
            {
                "title": b("For the responsible officer", "Untuk pegawai yang bertanggungjawab"),
                "texts": [
                    b(
                        "Left blank on purpose. To be completed by the person responsible for the management of the "
                        "operation of the computer, or for the conduct of the activities for which it was used.",
                        "Sengaja dibiarkan kosong. Untuk diisi oleh orang yang bertanggungjawab ke atas pengurusan "
                        "operasi komputer itu, atau ke atas perjalanan aktiviti yang komputer itu digunakan.",
                    )
                ],
                "blanks": [
                    b("Name", "Nama"),
                    b("Position", "Jawatan"),
                    b("Declaration", "Perisytiharan"),
                    "",
                    "",
                    b("Signature", "Tandatangan"),
                    b("Date", "Tarikh"),
                ],
            },
        ],
    }


def _capture(view: View) -> list[dict]:
    rows = view.capture.rows()
    return [{"title": view.capture.title, "texts": [view.capture.lead], "rows": rows}] if rows else []


def _count(value: object) -> str:
    return "" if value is None else f"{int(value):,}"  # type: ignore[call-overload]


def _log_check(view: View, records: bool = True) -> tuple[str, list[dict]]:
    """A warning when one of the two audit logs did not pass its check, and the part that says what was checked. `records`: also
    which records could not be held against the log."""
    b = lambda en, ms: _both(view, en, ms)  # noqa: E731
    checked, compared = view.c.get("audit_check"), view.c.get("record_check")
    rows, failed = view.log_check()
    texts = []
    if rows:
        rows.append((b("Checked at", "Disemak pada"), view.dates.moment(checked.get("checked_at"))))
    else:
        texts.append(
            b(
                "This sheet does not say whether the audit logs passed a check.",
                "Helaian ini tidak menyatakan sama ada log audit lulus semakan.",
            )
        )
    if records and not isinstance(compared, dict):
        texts.append(
            b(
                "This sheet does not say whether the records of the item agree with the log.",
                "Helaian ini tidak menyatakan sama ada rekod item ini sepadan dengan log.",
            )
        )
    elif records and compared.get("not_checked"):
        kinds = "; ".join(view.short(kind, 120) for kind in compared["not_checked"][:SHOWN])
        name = b("Records that could not be compared with the log", "Rekod yang tidak dapat dibandingkan dengan log")
        rows.append((name, kinds))
    warning = b(
        "NOT CONFIRMED: the audit log that this sheet relies on failed its check.",
        "TIDAK DISAHKAN: log audit yang menjadi asas helaian ini gagal dalam semakan.",
    )
    title = b("Check of the audit log", "Semakan log audit")
    return warning if failed else "", [{"title": title, "texts": texts, "rows": rows}]


def disposal(view: View) -> dict:
    item, c, d, x = view.item, view.c, view.dates, view.c["disposal"]
    b = lambda en, ms: _both(view, en, ms)  # noqa: E731
    destroyed = x.get("key_destroyed") is True
    removed = x.get("files_removed")
    log_warning, log_part = _log_check(view, records=False)
    warnings = [
        view.contradiction(),
        log_warning,
        ""
        if destroyed
        else b("The encryption key was not confirmed as destroyed.", "Pemusnahan kunci penyulitan belum disahkan."),
        b(
            "Not all stored files are gone yet: their removal is under way.",
            "Belum semua fail simpanan dipadam: pemadamannya sedang berjalan.",
        )
        if removed is False
        else "",
    ]
    key_text = b(
        "The encryption key of this item was destroyed. The content that was encrypted with it, such as the original file, the "
        "transcript, translations, summaries and statements, cannot be read without it. Copies of that content in backups stay "
        "encrypted, and become unreadable once backups that hold the old key have expired.",
        "Kunci penyulitan item ini telah dimusnahkan. Kandungan yang disulitkan dengannya, seperti fail asal, transkrip, "
        "terjemahan, ringkasan dan pernyataan, tidak boleh dibaca tanpanya. Salinan kandungan itu dalam sandaran kekal "
        "disulitkan, dan tidak boleh dibaca lagi setelah sandaran yang mengandungi kunci lama luput.",
    )
    kept_text = b(
        "Kept and still readable: this disposal record, with the item ID, the SHA-256 and size of the original, the dates, the "
        "reason and the person who disposed of it; the data about the item that are no content, such as its kind, "
        "classification and times; and the audit log, with who did what and when, and the reasons that people gave.",
        "Disimpan dan masih boleh dibaca: rekod pelupusan ini, dengan ID item, SHA-256 dan saiz fail asal, tarikh, sebab dan "
        "orang yang melupuskannya; data tentang item yang bukan kandungan, seperti jenis, pengelasan dan masa; serta log audit, "
        "dengan siapa melakukan apa dan bila, dan sebab yang diberikan.",
    )
    if removed is True:
        files_text = b(
            "The stored files were removed. When this certificate was made, none of them was left on the server's disk.",
            "Fail simpanan telah dipadam. Semasa sijil ini dibuat, tiada satu pun yang tinggal dalam cakera pelayan.",
        )
    elif removed is False:
        files_text = b(
            "The removal of the stored files was ordered and is under way. When this certificate was made, not all of them were "
            "gone.",
            "Pemadaman fail simpanan telah diarahkan dan sedang berjalan. Semasa sijil ini dibuat, belum semuanya dipadam.",
        )
    else:
        files_text = b(
            "The removal of the stored files was ordered. This record does not say whether they are gone already.",
            "Pemadaman fail simpanan telah diarahkan. Rekod ini tidak menyatakan sama ada semuanya sudah dipadam.",
        )
    return {
        "doc_title": b("Disposal certificate", "Sijil pelupusan"),
        "title": b("Disposal certificate", "Sijil pelupusan"),
        "lead": "",
        "warning": " ".join(filter(None, warnings)) or None,
        "parts": [
            {
                "title": b("What was disposed of", "Apa yang dilupuskan"),
                "rows": [
                    (b("Item ID", "ID item"), item.get("id")),
                    (b("Kind", "Jenis"), view.t.any(item.get("kind") or "")),
                    (b("Classification", "Pengelasan"), view.level()),
                    (b("SHA-256 of original", "SHA-256 fail asal"), item.get("sha256")),
                    (b("Size", "Saiz"), size(item.get("size"))),
                    (b("Received", "Diterima"), d.moment(item.get("created_at"))),
                    (b("Kept until at least", "Disimpan sekurang-kurangnya hingga"), d.day(x.get("retention_until"))),
                    (
                        b("Stored files, removed", "Fail simpanan, telah dipadam")
                        if removed is True
                        else b("Stored files, removal ordered", "Fail simpanan, pemadaman diarahkan"),
                        _count(x.get("blobs")),
                    ),
                    (
                        b("Segments made unreadable", "Segmen dijadikan tidak boleh dibaca")
                        if destroyed
                        else b("Segments", "Segmen"),
                        _count(x.get("segments")),
                    ),
                    (b("Translations and summaries", "Terjemahan dan ringkasan"), _count(x.get("renditions"))),
                    (b("Statements", "Pernyataan"), _count(x.get("statements"))),
                ],
            },
            {
                "title": b("Decision", "Keputusan"),
                "texts": [
                    b(
                        "The names of the organisation and the department are those of the time of export.",
                        "Nama organisasi dan jabatan ialah yang digunakan semasa eksport.",
                    )
                ],
                "rows": [
                    (b("Organisation", "Organisasi"), c.get("organisation")),
                    (b("Department", "Jabatan"), c.get("department")),
                    (b("Disposed by", "Dilupuskan oleh"), x.get("disposed_by")),
                    (b("Disposed at", "Dilupuskan pada"), d.moment(x.get("disposed_at"))),
                    (b("Reason", "Sebab"), x.get("reason")),
                ],
            },
            {
                "title": b("How", "Cara"),
                "texts": [*([key_text] if destroyed else []), files_text, kept_text],
                "rows": [
                    (b("Audit entry", "Catatan audit"), _count(x.get("audit_seq"))),
                    (b("Audit entry hash", "Cincangan catatan audit"), x.get("audit_hash")),
                ],
            },
            *log_part,
        ],
    }
