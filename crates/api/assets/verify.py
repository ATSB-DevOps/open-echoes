#!/usr/bin/env python3
"""Checks an Echoes evidence pack offline. Needs only Python 3.8 or newer.

    python3 verify.py evidence.zip [key fingerprint of the installation]

It ends with one of seven verdicts:

    Changed or damaged                                                          exit code 1
    Unchanged since it was signed, but NOT confirmed: the audit log that it
    comes from failed its check, by what the signer wrote into the pack         exit code 1
    Unchanged since it was signed, but NOT confirmed: its records contradict
    the audit log, so somebody may have changed them outside Echoes             exit code 1
    Not signed by this Echoes. The contents match the signature, but the
    signature was made with another key.                                        exit code 3
    Complete and unchanged since it was signed, but the signer is NOT confirmed exit code 2
    Genuine, but not fully checked: unchanged and signed by this Echoes, but
    the audit log does not say enough about some of its records. The line
    NOT CHECKED names them                                                      exit code 4
    Complete, unchanged and signed by this Echoes                               exit code 0

Anybody can make a pack and sign it with a key of their own. Only the fingerprint of the key shows who
signed it. Get it from the organisation itself, not from the pack or from whoever gave you the pack. Its
Echoes shows it to anybody at https://<address of its Echoes>/verify/, together with this program and its
SHA-256. A checker that comes with a pack may be forged like the pack: take the one from there.
"""
import base64
import datetime
import hashlib
import hmac
import json
import re
import sys
import zipfile

P = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
I = pow(2, (P - 1) // 4, P)


def _recover_x(y, sign):
    if y >= P:
        return None
    x2 = (y * y - 1) * pow(D * y * y + 1, P - 2, P) % P
    if x2 == 0:
        return None if sign else 0
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P:
        x = x * I % P
    if (x * x - x2) % P:
        return None
    return P - x if (x & 1) != sign else x


def _add(p, q):
    a = (p[1] - p[0]) * (q[1] - q[0]) % P
    b = (p[1] + p[0]) * (q[1] + q[0]) % P
    c = 2 * p[3] * q[3] * D % P
    d = 2 * p[2] * q[2] % P
    e, f, g, h = b - a, d - c, d + c, b + a
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def _mul(s, p):
    q = (0, 1, 1, 0)
    while s:
        if s & 1:
            q = _add(q, p)
        p = _add(p, p)
        s >>= 1
    return q


def _point(data):
    y = int.from_bytes(data, "little")
    sign = y >> 255
    y &= (1 << 255) - 1
    x = _recover_x(y, sign)
    return None if x is None else (x, y, 1, x * y % P)


_BY = 4 * pow(5, P - 2, P) % P
_B = (_recover_x(_BY, 0), _BY, 1, _recover_x(_BY, 0) * _BY % P)


def ed25519_ok(public, message, signature):
    if len(public) != 32 or len(signature) != 64:
        return False
    a, r = _point(public), _point(signature[:32])
    s = int.from_bytes(signature[32:], "little")
    if a is None or r is None or s >= L:
        return False
    h = int.from_bytes(hashlib.sha512(signature[:32] + public + message).digest(), "little") % L
    left, right = _mul(s, _B), _add(r, _mul(h, a))
    return (left[0] * right[2] - right[0] * left[2]) % P == 0 and (left[1] * right[2] - right[1] * left[2]) % P == 0


class Unclear(ValueError):
    """JSON that two readers could read in two ways."""


def _object(pairs):
    out = {}
    for name, value in pairs:
        if name in out:
            raise Unclear("the name %s stands twice in one object" % name)
        out[name] = value
    return out


def _no_number(name):
    raise Unclear("%s is not a number" % name)


def parse(text):
    """Reads JSON, but nothing in which a name stands twice: another reader could take the other value."""
    return json.loads(text, object_pairs_hook=_object, parse_constant=_no_number)


def sha256_text(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def checkpoint_problems(public, point, what):
    """Checks one signed checkpoint. Older ones have no number and a shorter message."""
    if point.get("number") is None:
        parts = ["echoes-checkpoint-v1", point["chain"], point["seq"], point["entry_hash"], point["at_ms"]]
    else:
        parts = ["echoes-checkpoint-v2", point["chain"], point["number"], point["seq"], point["entry_hash"], point["entries"], point["prev_hash"], point["at_ms"]]
    message = "\n".join(str(p) for p in parts)
    if ed25519_ok(public, message.encode(), base64.b64decode(point["signature"])):
        return []
    return ["The signature of the %s is wrong." % what]


def record_problems(pack, public, manifest, audit):
    """Checks that the certified text and the locked statements are the ones that the signed audit log names."""
    problems = []
    item = parse(pack.read("item.json"))
    originals = [[f["sha256"], f["size"]] for f in manifest["files"] if f["path"].startswith("original/")]
    if originals != [[item["sha256"], item["size"]]] or manifest["source_sha256"] != item["sha256"]:
        problems.append("The original file is not the one that the record of the item names.")
    open_now = [c for c in parse(pack.read("item.json"))["certifications"] if c["reopened_at"] is None]
    named = manifest["certification"]
    if [c["id"] for c in open_now] != ([named["id"]] if named else []):
        problems.append("The manifest and the record of the item name different certificates.")
    logged = [(e["action"], parse(e["detail"]), e["actor"].partition(":")[2]) for e in audit["entries"] if "action" in e]
    transcript = hashlib.sha256(pack.read("transcript.canonical.json")).hexdigest()
    if transcript != manifest["moment"]["transcript_sha256"]:
        problems.append("The transcript is not the one that the manifest names.")
    for c in parse(pack.read("item.json"))["certifications"]:
        sha = c["transcript_sha256"]
        if sha is None:
            continue  # certified before hashes were kept
        if c["reopened_at"] is None and sha != transcript:
            problems.append("The certificate is about another text than the present one.")
        same = [d for action, d, _ in logged if action == "item.certified" and d.get("transcript_sha256") == sha]
        if not same:
            problems.append("The audit log does not hold the certificate of %s." % c["certified_at"])
        elif not any(d.get("open_marks") == c.get("open_marks") for d in same):
            problems.append("The audit log names another number of words in dispute for the certificate of %s." % c["certified_at"])
    for s in parse(pack.read("statements.json"))["statements"]:
        back = [b for b in s.get("sent_back", []) if b["code"] is not None]
        kept = [[b["version"], b["content_sha256"], b["code"], b["signer"], [x["signer_role"] for x in b["signatures"]], b["by"]["id"]] for b in back]
        named = [(d["sent_back"], by) for a, d, by in logged if a == "statement.returned" and d.get("statement_id") == s["id"] and "sent_back" in d]
        if kept != [[n["version"], n["content_sha256"], n["code"], n["signer"], n["signed"], by] for n, by in named]:
            problems.append("The versions of the statement %s that were sent back are not the ones that the audit log names." % s["id"])
        if any(sha256_text(b["content"]) != b["content_sha256"] for b in back):
            problems.append("A version of the statement %s that was sent back was changed." % s["id"])
        if s["status"] != "locked" or s["document"] is None:
            continue
        message = "echoes-statement-v2\n%s\n%s" % (s["id"], s["sha256"])
        document = parse(s["document"])
        if sha256_text(s["document"]) != s["sha256"] or document["id"] != s["id"]:
            problems.append("The locked statement %s was changed." % s["id"])
        if not ed25519_ok(public, message.encode(), base64.b64decode(s["lock_signature"])):
            problems.append("The signature of the locked statement %s is wrong." % s["id"])
        if not any(a == "statement.locked" and d.get("statement_id") == s["id"] and d.get("sha256") == s["sha256"] for a, d, _ in logged):
            problems.append("The audit log does not hold the lock of the statement %s." % s["id"])
    return problems


def plain(value):
    """The same number is the same, however it was written."""
    if isinstance(value, bool) or value is None:
        return value
    if isinstance(value, (int, float)):
        return float(value)
    if isinstance(value, list):
        return [plain(x) for x in value]
    if isinstance(value, dict):
        return {k: plain(x) for k, x in value.items()}
    return value


def flat(value):
    return json.dumps(plain(value), sort_keys=True)


def bag(rows):
    return sorted(flat(r) for r in rows)


def capture_fits(told, item):
    have = item.get("capture")
    if told is None or have is None:
        return told is None and have is None
    reasons = {}
    for m in have["missing"]:
        reasons[m["reason"]] = reasons.get(m["reason"], 0) + 1
    if flat([have["ended_by"], have["reason"], len(have["missing"]), reasons]) != flat([told["ended_by"], told["reason"], told["missing"], told["missing_reasons"]]):
        return False
    if told.get("sha256") is None:
        return True
    document = item.get("capture_document") or ""
    if sha256_text(document) != told["sha256"]:
        return False

    def fields(c):
        missing = [[m["start_ms"], m["end_ms"], m["reason"]] for m in c["missing"]]
        return flat([c["started_at"], c["ended_at"], c["ended_by"], c.get("reason"), c.get("paused_ms"), missing])

    return fields(parse(document)["capture"]) == fields(have)


def warnings_that_differ(told, have, log, unknown):
    """The codes of the warnings that are there and not in the log, or the other way round."""
    expected = [(None, e["detail"]) for e in log if e["action"] == "item.warning_raised"]
    have, differ = list(have), set()
    # Before warnings about the source were logged by themselves, the report of the device was.
    if told and told.get("sha256") is None and (told["ended_by"] == "itself" or told["missing"] > 0):
        def same(w):
            p = w["params"]
            about = w["code"] == "recording_interrupted" and w["rendition_id"] is None
            return about and p.get("missing") == told["missing"] and p.get("ended_by_itself") == (told["ended_by"] == "itself")

        found = next((w for w in have if same(w)), None)
        if found:
            have.remove(found)
        else:
            differ.add("recording_interrupted")
    # Only the last pass counts, and for each translated file the job that made it.
    last = {}
    for e in log:
        if e["action"] == "item.processed":
            last[None] = e["detail"].get("warnings")
        elif e["action"] == "rendition.created":
            last[e["detail"].get("rendition_id")] = e["detail"].get("warnings")
    for subject, listed in last.items():
        if listed is not None:
            expected += [(subject, w) for w in listed]
            continue
        # Not written down by an earlier version. Nothing can be said about them, except about those of the source.
        raised = [d.get("warning_id") for _, d in expected]
        if any(w["rendition_id"] == subject and w["id"] not in raised for w in have):
            unknown("warnings of the last pass")
        have = [w for w in have if w["rendition_id"] != subject or w["id"] in raised]
    ids = {d["warning_id"] for _, d in expected if d.get("warning_id")}
    count = {}

    def add(subject, name, w, n):
        row = (flat([subject, name if name in ids else None, w["code"], w["serious"], w["params"]]), w["code"])
        count[row] = count.get(row, 0) + n

    for subject, d in expected:
        add(subject, d.get("warning_id"), d, 1)
    for w in have:
        add(w["rendition_id"], w["id"], w, -1)
    return differ | {code for (_, code), n in count.items() if n}


def recorded(sha, record, shown):
    """Whether what is shown is what the record says whose hash the log holds."""
    if sha256_text(record or "") != sha:
        return False
    kept = parse(record)
    return all(name in kept and flat(kept[name]) == flat(value) for name, value in shown.items())


def acknowledged_as_logged(w, log, unknown):
    entries = [e for e in log if e["action"] == "item.warning_acknowledged" and e["detail"].get("warning_id") == w["id"]]
    if w["acknowledged_at"] is None or not entries:
        return w["acknowledged_at"] is None and not entries
    sha, by = entries[-1]["detail"].get("record_sha256"), w["acknowledged_by"]["id"]
    if by != entries[-1]["by"]:
        return False
    if sha is None:
        unknown("notes and times of the acknowledgements")
        return True
    return recorded(sha, w.get("record"), {"warning_id": w["id"], "note": w["note"], "at": w["acknowledged_at"], "by": by})


READ = ("language", "method", "interpreter_name", "corrections", "confirmed", "at", "by")


def readbacks_fit(s, log, unknown):
    every = s["readbacks"]
    kept = [[r["version"], r["method"], r["language"], len(r["corrections"]), r["by"]["id"]] for r in every]
    if bag(kept) != bag([d["version"], d["method"], d["language"], d["corrections"], by] for by, d in log):
        return False
    for _, d in log:
        if d.get("record_sha256") is None:
            unknown("details of the read-backs")
            continue
        r = next((r for r in every if r["id"] == d["readback_id"]), None)
        if r is None:
            return False
        shown = {f: r[f] for f in READ + ("id", "version")}
        shown.update(statement_id=s["id"], by=r["by"]["id"])
        if not recorded(d["record_sha256"], r.get("record"), shown):
            return False

    def last(version):
        return next((r for r in reversed(every) if r["version"] == version), None)

    def as_read(shown, version, person=lambda p: p):
        r = last(version)
        if r is None or shown is None:
            return r is None and shown is None
        return all(flat(shown[f]) == flat(person(r[f]) if f == "by" else r[f]) for f in READ)

    if not all(as_read(b["readback"], b["version"]) for b in s["sent_back"]):
        return False
    if s["document"] is not None:
        if not as_read(parse(s["document"])["readback"], s["version"], lambda p: p["id"]):
            return False
    now, dropped = last(s["version"]), []
    if now and now["method"] != "interpreter" and s["status"] not in ("draft", "in_review"):
        dropped = sorted({r["version"] for r in every if r["method"] == "interpreter" and r["version"] < s["version"]})
    return dropped == s["interpreter_dropped"]


def every_signature(s):
    """Each signature with its version: those of the versions that were sent back, then those that count."""
    document = parse(s["document"]) if s.get("document") else {}
    present = s["signatures"] if "signatures" in s else document.get("signatures", [])
    return [(b["version"], g) for b in s.get("sent_back", []) for g in b["signatures"]] + [(s["version"], g) for g in present]


def without_handover(s):
    return [(version, g) for version, g in every_signature(s) if g["signer_role"] != "officer" and g.get("handed_over") is not True]


def signatures_fit(s, log):
    kept, logged = every_signature(s), {d["signature_id"]: (by, d) for by, d in log}
    for version, g in kept:
        if g["id"] not in logged:
            return False
        by, d = logged[g["id"]]
        if [d["version"], d["signer_role"], d["method"], by] != [version, g["signer_role"], g["method"], g["recorded_by"]["id"]]:
            return False
        # Earlier versions of Echoes wrote it only when it was true, and before that not at all.
        told, shown = d.get("handed_over"), g["handed_over"]
        if (told is None and shown is True) or (told is True and shown is False) or (told is False and shown is not False):
            return False
    ids, versions = {g["id"] for _, g in kept}, {b["version"] for b in s["sent_back"]} | {s["version"]}
    if any(d["version"] in versions and d["signature_id"] not in ids for _, d in log):
        return False
    listed = [[x["version"], x["signature_id"], x["signer_role"], x["signer_name"], x["handed_over"]] for x in s["signed_without_handover"]]
    return listed == [[version, g["id"], g["signer_role"], g["signer_name"], g["handed_over"]] for version, g in without_handover(s)]


def confirmations_fit(s, log):
    kept = {flat([c["version"], c["block_id"], c["how"], c["by"]["id"]]) for c in s["speaker_confirmations"]}
    named = {flat([d["version"], d["block_id"], d["how"], by]) for by, d in log}
    # Earlier versions also logged a part that was rewritten and had no link any more, which has no mark in the text.
    certain = {flat([d["version"], d["block_id"], d["how"], by]) for by, d in log if d.get("kept") or d["how"] != "rewritten"}
    return certain <= kept <= named


FORM = "echoes-record-v1"
LATER = ("signs",)  # kinds of marks that came later: an item that began without them does not have to have them in the log
ITEM = (
    "id", "title", "filename", "kind", "mime", "size", "sha256", "duration_ms", "classification", "uploaded_at", "uploaded_by", "certified_at",
    "certified_by", "certification_note", "last_edited_by", "legal_hold", "retention_until", "languages", "generation", "transcript_version",
    "capture_document",
)
CERTIFICATE = (
    "id", "pass", "transcript_version", "transcript_sha256", "transcript_format", "self_certified", "note", "open_marks", "certified_by",
    "certified_at", "reopened_by", "reopened_at", "reopen_reason",
)
SEGMENT = ("segment_id", "idx", "start_ms", "end_ms", "locator", "derived_from", "merged_into", "revision", "speaker", "language")
SIGNS = ("segment_id", "flags", "edited", "words_sha256")
REVISION = ("rev", "text", "speaker", "source", "action", "author", "at", "reason", "other_readings")
STATEMENT = (
    "id", "status", "version", "language", "template", "supplementary_to", "created_at", "created_by", "last_edited_by", "returned_reason",
    "content_sha256", "sha256", "lock_signature", "locked_at", "locked_by", "versions", "readbacks", "interpreter_dropped",
    "speaker_confirmations", "marks_removed", "speaker_named", "signatures", "signed_without_handover", "sent_back", "document",
)
WARNING = ("id", "rendition_id", "code", "serious", "params", "acknowledged_by", "acknowledged_at", "note")
CALL = (
    "id", "purpose", "provider", "host", "model", "prompt_id", "prompt_version", "prompt_sha256", "input_sha256", "request_sha256",
    "output_sha256", "input_tokens", "output_tokens", "audio_ms", "latency_ms", "attempts", "status", "error_code", "policy_decision",
    "policy_reason", "classification", "requested_by", "job_id", "created_at",
)
# What people call a record, and many of its kind.
CALLED = {
    "item": ("The record of the item", "record of the item"),
    "speakers": ("The record of the speakers", "record of the speakers"),
    "pictures": ("The picture history", "picture history"),
    "warnings": ("The list of warnings", "list of warnings"),
    "certificate": ("The certificate %s", "certificates"),
    "pass": ("Pass %s of the transcript with its revisions", "passes of the transcript"),
    "signs": ("The list of flags and word times of pass %s of the transcript", "flags and word times of the transcript"),
    "statement": ("The statement %s", "statements"),
    "call": ("The model call %s", "model calls"),
}


def by_id(value):
    """People are given by their ids, because a name can change later."""
    if isinstance(value, float):
        return int(value) if value.is_integer() else "%.6f" % value
    if isinstance(value, dict):
        return value["id"] if set(value) == {"id", "name"} else {k: by_id(v) for k, v in value.items()}
    return [by_id(v) for v in value] if isinstance(value, list) else value


def pick(value, fields):
    return [value.get(f) for f in fields]


def record_marks(pack, item):
    """The mark of every record in the pack: a keyed hash of what the pack shows of it."""
    key, marks = bytes.fromhex(item["record_key"]), {}

    def add(name, record):
        text = json.dumps([FORM, name, by_id(record)], sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        marks[name] = hmac.new(key, text.encode("utf-8"), hashlib.sha256).hexdigest()

    add("item", [item["status"] == "certified", pick(item, ITEM)])
    if item.get("picture_history"):
        add("pictures", item["picture_history"])
    add("speakers", [item["speakers"], item["speaker_changes"]])
    for c in item["certifications"]:
        add("certificate:" + c["id"], pick(c, CERTIFICATE))
    warnings = parse(pack.read("warnings.json"))["warnings"]
    if warnings:
        add("warnings", sorted((pick(w, WARNING) for w in warnings), key=lambda w: w[0]))
    passes, signs = {}, {}
    for s in parse(pack.read("revisions.json"))["segments"]:
        signs.setdefault(s["pass"], []).append(pick(s, SIGNS))
        revisions = [[pick(r, REVISION), (r["model_call"] or {}).get("id"), (r["second_model_call"] or {}).get("id")] for r in s["revisions"]]
        passes.setdefault(s["pass"], []).append([pick(s, SEGMENT), revisions])
    for number, segments in passes.items():
        add("pass:%d" % number, segments)
    for number, segments in signs.items():
        if any(None not in s for s in segments):  # a pack from before does not have them
            add("signs:%d" % number, segments)
    for s in parse(pack.read("statements.json"))["statements"]:
        add("statement:" + s["id"], pick(s, STATEMENT))
    for c in parse(pack.read("model-calls.json"))["calls"]:
        add("call:" + c["id"], pick(c, CALL) if c.get("masking") is None else [pick(c, CALL), c["masking"]])
    return marks


def record_check(manifest, notes, unchecked):
    """What Echoes itself found when it held the records against the log, and up to which entry. None in an earlier pack."""
    if "record_check" not in manifest:
        notes.append("This pack does not say whether its records were held against the audit log when it was made. Packs from earlier versions of Echoes do not say it.")
        unchecked.append(ALL_RECORDS)
        return None
    c = manifest["record_check"]
    exact = isinstance(c, dict) and set(c) == {"seq", "problems", "not_checked"} and type(c["seq"]) is int
    if not exact or not all(isinstance(c[f], list) and all(isinstance(x, str) for x in c[f]) for f in ("problems", "not_checked")):
        raise Unclear("it does not have the form that Echoes gives it")
    return c


def mark_problems(pack, audit, checked, unknown):
    """Holds the mark of every record against the marks that the log names, in both directions."""
    item = parse(pack.read("item.json"))
    log = []
    for e in audit["entries"]:
        if "action" in e and e["object_type"] == "item" and e["object_id"] == item["id"] and (checked is None or e["seq"] <= checked["seq"]):
            log.append((e["action"], parse(e["detail"])))
    problems = []
    told = [d for a, d in log if a in ("item.created", "item.stored")]
    sha = next((d["sha256"] for d in reversed(told) if d.get("sha256")), None)
    size = next((d["size"] for d in reversed(told) if d.get("size") is not None), None)
    if (sha is not None and sha != item["sha256"]) or (size is not None and size != item["size"]):
        problems.append("The original file is not the one that the audit log names.")

    def known(detail):
        return (detail.get("records") or {}).get("form") == FORM

    marked = [d["records"]["marks"] for _, d in log if known(d)]
    if item.get("record_key") is None:
        if marked or checked is not None:
            problems.append("The key to the marks in the audit log is missing.")
        return problems
    # From its first entry on, every record of the item is in the log, of the kinds that were known then.
    created = next((d["records"] for a, d in log if a == "item.created" and known(d)), None)

    def whole(name):
        kind = name.partition(":")[0]
        return created is not None and (kind not in LATER or kind in created.get("also", []))

    last, broken = {}, set()
    for marks in marked:
        for name, (before, after) in marks.items():
            if (last[name] != before) if name in last else (whole(name) and before is not None):
                broken.add(name)
            last[name] = after
    have = record_marks(pack, item)
    for name in sorted(set(have) | set(last)):
        kind, _, number = name.partition(":")
        if kind == "rendition":
            continue  # translations and summaries are not in a pack
        one, many = CALLED.get(kind, ("The record " + name, "records"))
        what = one % number if "%s" in one else one
        mark, logged = have.get(name), last.get(name)
        if mark is not None and logged is None and name not in last and not whole(name):
            unknown(many)
        elif mark is not None and logged is None:
            problems.append(what + " is not in the audit log.")
        elif mark is None and logged is not None:
            problems.append(what + " is missing. The audit log names it.")
        elif mark != logged:
            problems.append(what + " is not what the audit log says it was after its last change.")
        elif name in broken:
            problems.append(what + " was changed between two entries of the audit log.")
    return problems


def trace_problems(pack, audit, manifest, notes, unchecked, said):
    """Holds the report of the device, warnings, acknowledgements, read-backs and speaker marks against the audit log."""
    item = parse(pack.read("item.json"))
    problems, missing = [], []

    def unknown(what):
        if what not in missing:
            missing.append(what)

    log = []
    for e in audit["entries"]:
        if "action" in e and e["object_type"] == "item" and e["object_id"] == item["id"]:
            log.append({"action": e["action"], "by": e["actor"].partition(":")[2], "detail": parse(e["detail"])})
    told = next((e["detail"].get("capture") for e in log if e["action"] == "item.created"), None)
    if not capture_fits(told, item):
        problems.append("The report of the recording device is not the one that the audit log names.")
    if told and told.get("sha256") is None:
        unknown("times in the report of the recording device")
    warnings = parse(pack.read("warnings.json"))["warnings"]
    codes = warnings_that_differ(told, warnings, log, unknown)
    if codes:
        problems.append("The warnings about the source are not the ones that the audit log names: %s." % ", ".join(sorted(codes)))
    for w in warnings:
        if not acknowledged_as_logged(w, log, unknown):
            problems.append("The acknowledgement of the warning %s is not the one that the audit log names." % w["code"])
    for s in parse(pack.read("statements.json"))["statements"]:
        def of(action):
            return [(e["by"], e["detail"]) for e in log if e["action"] == action and e["detail"].get("statement_id") == s["id"]]

        if "readbacks" not in s:
            unknown("read-backs and speaker marks of the statements")
            continue
        marks = [[m["version"], m["block_id"], m["how"], m["by"]["id"], sorted(m["segment_ids"]), sorted(m["moved_to"]), m["confirmed"]] for m in s["marks_removed"]]
        told_marks = [[d["version"], d["block_id"], d["how"], by, sorted(d["segment_ids"]), sorted(d["moved_to"]), d["confirmed"]] for by, d in of("statement.speaker_mark_removed")]
        names = [[n["version"], n["segment_id"], sorted(n["block_ids"]), n["speaker"], n["by"]["id"]] for n in s["speaker_named"]]
        told_names = [[d["version"], d["segment_id"], sorted(d["block_ids"]), d["speaker"], by] for by, d in of("statement.speaker_named")]
        for what, fits in (
            ("read-backs", readbacks_fit(s, of("statement.read_back"), unknown)),
            ("signatures", "signatures" not in s or signatures_fit(s, of("statement.signed"))),
            ("speaker confirmations", confirmations_fit(s, of("statement.speaker_confirmed"))),
            ("removed speaker marks", bag(marks) == bag(told_marks)),
            ("speaker names", bag(names) == bag(told_names)),
        ):
            if not fits:
                problems.append("The %s of the statement %s are not the ones that the audit log names." % (what, s["id"]))
    checked = record_check(manifest, notes, unchecked)
    problems += mark_problems(pack, audit, checked, unknown)
    if checked is not None:
        problems += ["When this pack was made, Echoes itself found: " + p for p in checked["problems"] if p not in problems + said]
        for what in checked["not_checked"]:
            unknown(what)
    notes += ["Not checkable: the %s. An earlier version of Echoes did not write enough about them into the audit log." % what for what in missing]
    unchecked += missing
    return problems


CHANGED = "Changed or damaged"
OTHER_KEY = "Not signed by this Echoes. The contents match the signature, but the signature was made with another key."
LOG_FAILED = "Unchanged since it was signed, but NOT confirmed: the audit log that it comes from failed its check"
LOG_FAILED_MS = "Tidak berubah sejak ditandatangani, tetapi TIDAK disahkan: log audit asalnya gagal dalam semakan"
RECORD_FAILED = "Unchanged since it was signed, but NOT confirmed: its records contradict the audit log"
RECORD_FAILED_MS = "Tidak berubah sejak ditandatangani, tetapi TIDAK disahkan: rekodnya bercanggah dengan log audit"
NOT_ALL = "Genuine, but not fully checked: unchanged and signed by this Echoes, but the audit log does not say enough about some of its records"
NOT_ALL_MS = "Tulen, tetapi tidak disemak sepenuhnya: tidak berubah dan ditandatangani oleh Echoes ini, tetapi log audit tidak menyatakan cukup tentang sebahagian rekodnya"
UNCONFIRMED = "Complete and unchanged since it was signed, but the signer is NOT confirmed"
CONFIRMED = "Complete, unchanged and signed by this Echoes"
OWN = ("manifest.json", "manifest.sig", "public-key.txt")
WHERE = (
    "Anybody can make a pack like this and sign it with a key of their own. To confirm the signer, get the key fingerprint "
    "from the organisation itself, not from this pack: it is at https://<address of its Echoes>/verify/, with a copy of this "
    "check that did not come with the pack, and on the Governance page there. Then give it to this check."
)
CHECK_PRINT = (
    "Compare the fingerprint that was entered with the one the organisation gives. If it is right, this pack does not come from "
    "its Echoes."
)


# What could not be held against the audit log, and its name in Malay.
ALL_RECORDS = "all records of the item"
THE_LOGS = "the audit logs themselves"
UNCHECKED_MS = {
    ALL_RECORDS: "semua rekod item",
    THE_LOGS: "log audit itu sendiri",
    "record of the item": "rekod item",
    "record of the speakers": "rekod penutur",
    "picture history": "sejarah gambar",
    "list of warnings": "senarai amaran",
    "certificates": "pengesahan",
    "passes of the transcript": "pusingan transkrip",
    "flags and word times of the transcript": "tanda dan masa perkataan dalam transkrip",
    "statements": "pernyataan",
    "model calls": "panggilan model",
    "records": "rekod",
    "times in the report of the recording device": "masa dalam laporan peranti rakaman",
    "warnings of the last pass": "amaran pusingan terakhir",
    "notes and times of the acknowledgements": "catatan dan masa pengambilan maklum amaran",
    "details of the read-backs": "butiran pembacaan semula",
    "read-backs and speaker marks of the statements": "pembacaan semula dan tanda penutur dalam pernyataan",
}


def unchecked_lines(unchecked):
    return [
        "NOT CHECKED: %s. Nothing speaks against them, but this pack cannot show that nobody changed them before it was signed." % ", ".join(unchecked),
        "TIDAK DISEMAK: %s. Tiada apa-apa yang menyangkalnya, tetapi pakej ini tidak dapat menunjukkan bahawa tiada sesiapa mengubahnya sebelum ditandatangani." % ", ".join(UNCHECKED_MS.get(u, u) for u in unchecked),
    ] if unchecked else []


# What the server can have found, in English and in Malay.
FINDINGS = {
    "entry_changed": ("an entry or a signed checkpoint was changed or removed", "satu catatan atau titik semak bertandatangan telah diubah atau dibuang"),
    "shortened": ("entries are missing from the end", "catatan di hujung log telah hilang"),
    "no_checkpoint": ("it has not been signed", "log itu belum ditandatangani"),
    "checkpoint_missing": ("a signed checkpoint is missing", "satu titik semak bertandatangan telah hilang"),
    "not_checked": ("it could not be checked", "log itu tidak dapat disemak"),
}


def chain_ok(v):
    """Whether the finding about one log has the form that Echoes gives it."""
    if not isinstance(v, dict) or set(v) != {"valid", "problem", "broken_at"} or not isinstance(v["valid"], bool):
        return False
    problem, at = v["problem"], v["broken_at"]
    if v["valid"]:
        return problem is None and at is None
    return isinstance(problem, str) and problem != "" and (at is None or type(at) is int)


def time_ok(at):
    """Whether it is a time as Echoes writes it, and one that there is."""
    if not isinstance(at, str) or not re.fullmatch(r"[1-9][0-9]{3}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{1,9})?Z", at):
        return False
    try:
        datetime.datetime(*(int(n) for n in re.split("[-T:]", at[:19])))
        return True
    except ValueError:
        return False


def log_problems(manifest, found, notes):
    """What the server found when it checked its audit logs, right before it made the pack."""
    if "audit_check" not in manifest:
        notes.append("This pack does not say whether the audit logs passed their check when it was made. Packs from earlier versions of Echoes do not say it.")
        found["unchecked"].append(THE_LOGS)
        return []
    c = manifest["audit_check"]
    exact = isinstance(c, dict) and set(c) == {"checked_at", "department", "platform"}
    if not exact or not time_ok(c["checked_at"]) or not chain_ok(c["department"]) or not chain_ok(c["platform"]):
        return ["What the pack says about the check of the audit logs cannot be read."]
    at = c["checked_at"]
    for name, en, ms in (("department", "of the department", "jabatan"), ("platform", "of the whole system", "seluruh sistem")):
        v = c[name]
        if v["valid"]:
            continue
        words = FINDINGS.get(v["problem"], (v["problem"], v["problem"]))
        where = (" (entry %d)" % v["broken_at"], " (catatan %d)" % v["broken_at"]) if v["broken_at"] is not None else ("", "")
        found["log"].append("WARNING: The audit log %s FAILED ITS CHECK at %s, when this pack was made: %s%s. What it says about this item cannot be relied on until the organisation has looked into it." % (en, at, words[0], where[0]))
        found["log"].append("AMARAN: Log audit %s GAGAL DALAM SEMAKAN pada %s, semasa pakej ini dibuat: %s%s. Apa yang dinyatakannya tentang item ini tidak boleh dipercayai sehingga organisasi menyiasatnya." % (ms, at, words[1], where[1]))
    if not found["log"]:
        notes.append("The audit logs of the department and of the whole system passed their check at %s, when this pack was made." % at)
    return []


def clean_print(text):
    """The fingerprint as typed, or None if it is not one."""
    text = "".join((text or "").split()).replace(":", "").lower()
    return text if len(text) == 64 and all(c in "0123456789abcdef" for c in text) else None


def file_problems(pack, manifest):
    problems, names = [], pack.namelist()
    if len(set(names)) != len(names):
        problems.append("The pack holds two files with the same name.")
    listed = {f["path"]: f for f in manifest["files"]}
    # The signer wrote down what a pack of this kind has to hold.
    required = manifest.get("required_files", [])
    problems += ["Missing: " + name for name in required if name not in listed and (name not in OWN or name not in names)]
    for name, entry in listed.items():
        if name not in names:
            problems.append("Missing: " + name)
            continue
        digest, size = hashlib.sha256(), 0
        try:
            with pack.open(name) as fh:
                for part in iter(lambda: fh.read(1 << 20), b""):
                    digest.update(part)
                    size += len(part)
        except Exception:  # whatever a damaged file does to the reader, the finding is the same
            problems.append("Damaged: " + name)
            continue
        if digest.hexdigest() != entry["sha256"] or size != entry["size"]:
            problems.append("Changed: " + name)
    problems += ["Not listed in the manifest: " + name for name in names if name not in listed and name not in OWN]
    return problems


def audit_problems(public, audit):
    problems = []
    previous, seq = audit["start_prev_hash"], audit["start_seq"]
    for e in audit["entries"]:
        if "action" in e:
            fields = ("department_id", "actor", "action", "object_type", "object_id", "detail", "at_ms", "request_id")
            body = sha256_text("\n".join("" if e[f] is None else str(e[f]) for f in fields))
            if body != e["body_hash"]:
                problems.append("Audit entry %d was changed." % e["seq"])
        if e["seq"] != seq:
            problems.append("Audit entry %d is missing." % seq)
            break
        previous = sha256_text("%d\n%s\n%s" % (seq, previous, e["body_hash"]))
        seq += 1
    point = audit["checkpoint"]
    if previous != point["entry_hash"] or seq - 1 != point["seq"]:
        problems.append("The audit entries do not lead to the signed checkpoint.")
    problems += checkpoint_problems(public, point, "audit checkpoint")
    start = audit.get("start_checkpoint")
    if start:
        if start["chain"] != point["chain"] or start["seq"] + 1 != audit["start_seq"] or start["entry_hash"] != audit["start_prev_hash"]:
            problems.append("The audit entries do not begin at the signed checkpoint before them.")
        problems += checkpoint_problems(public, start, "audit checkpoint before the entries")
    elif "start_checkpoint" in audit and (audit["start_seq"] != 1 or audit["start_prev_hash"] != "genesis"):
        problems.append("The audit entries do not begin at the start of the log.")
    return problems


def who(person):
    return person["name"] if person else "unknown"


def summary(pack, manifest):
    """What a reader has to know besides the verdict: whether a person stands behind the text."""
    item = parse(pack.read("item.json"))
    certificates = item.get("certifications", [])
    now = next((c for c in certificates if c["reopened_at"] is None), None)
    lines = []
    if now:
        lines.append("CERTIFIED by %s at %s" % (who(now["certified_by"]), now["certified_at"]))
        if now["self_certified"]:
            lines.append("The person who certified it had also worked on the text.")
        marks = now.get("open_marks")
        lines.append("Words in dispute that were left open: %s" % ("not recorded" if marks is None else marks))
        if now.get("note"):
            lines.append("Note of the certifier: " + now["note"])
    elif not certificates and item.get("certified_at"):
        lines.append("CERTIFIED by %s at %s" % (who(item["certified_by"]), item["certified_at"]))
    else:
        lines.append("NOT CERTIFIED. No person has confirmed that the text is what was said or written.")
    for c in certificates:
        if c["reopened_at"] is not None:
            lines.append("A certificate by %s at %s was taken back by %s at %s." % (who(c["certified_by"]), c["certified_at"], who(c["reopened_by"]), c["reopened_at"]))
    c = item.get("capture")
    if c:
        how = "ended by a person" if c["ended_by"] == "person" else "ended by itself (%s)" % c["reason"]
        lost = "places where sound is missing or silent: %d, about %d ms together (it can be missing in short pieces, spread over the time before each place)" % (len(c["missing"]), c["missing_ms"]) if c["missing"] else "nothing missing"
        lines.append("The recording device reported: %s, %s. This is what the device says. Echoes did not measure it." % (how, lost))
    elif item.get("kind") in ("audio", "video"):
        lines.append("No recording device reported anything about interruptions of this recording. That does not say that there were none.")
    if "warnings.json" in pack.namelist():
        serious = [w for w in parse(pack.read("warnings.json"))["warnings"] if w["serious"]]
        for w in serious:
            p = w["params"]
            if w["code"] == "earlier_interruption_reported":
                now_said = "The report that came with this file is another one" if p["report_given"] else "No report came with this file"
                lines.append("AN EARLIER UPLOAD of this recording came with a report of an interruption: places where sound is missing or silent: %s, about %s ms together (it can be missing in short pieces, spread over the time before each place)%s. %s." % (p["missing"], p["missing_ms"], ", ended by itself" if p["ended_by_itself"] else "", now_said))
            elif w["code"] == "recording_length_differs":
                lines.append("By the report of the device the recording is %s ms long. The file is %s ms long." % (p["reported_ms"], p["measured_ms"]))
        seen = sum(1 for w in serious if w["acknowledged_at"] is not None)
        lines.append("Serious warnings about the source: %d, acknowledged: %d" % (len(serious), seen))
    statements = parse(pack.read("statements.json")).get("statements", []) if "statements.json" in pack.namelist() else []
    for s in statements:
        lines.append("Statement %s: %s, version %s" % (s["id"], "LOCKED" if s["status"] == "locked" else "not locked (%s)" % s["status"], s["version"]))
        for b in s.get("sent_back", []):
            about = (b["code"] or "no code") + (" (%s)" % b["signer"] if b["signer"] else "")
            had = ", ".join(x["signer_role"] for x in b["signatures"]) or "nobody"
            lines.append("Version %s of it was SENT BACK by %s at %s: %s. It had been signed by: %s." % (b["version"], who(b["by"]), b["at"], about, had))
        if s.get("interpreter_dropped"):
            lines.append("READ BACK WITHOUT AN INTERPRETER, although an earlier version was read back through one: version %s." % ", ".join(map(str, s["interpreter_dropped"])))
        for version, g in without_handover(s):
            if g.get("handed_over") is False:
                lines.append("SIGNED WITHOUT A HANDOVER: the signature of the %s (%s) under version %s of it was given in the officer's own session. Only the officer says who signed." % (g["signer_role"], g["signer_name"], version))
            else:
                lines.append("Not known whether the %s (%s) signed version %s of it on a device that had been handed over. It was not written down." % (g["signer_role"], g["signer_name"], version))
        for o in (parse(s["document"]) if s.get("document") else {}).get("other_unlocked", []):
            lines.append("When it was locked, ANOTHER STATEMENT of the same item was not: %s (%s, version %s)." % (o["id"], o["status"], o["version"]))
        for c in s.get("speaker_confirmations", []):
            how = {"confirmed": "confirmed it", "rewritten": "rewrote it", "readback": "recorded a correction of it while it was read back"}.get(c["how"], c["how"])
            lines.append("Nobody knew who said the words behind part %s of it. %s %s at %s, version %s." % (c["block_id"], who(c["by"]), how, c["at"], c["version"]))
        for n in s.get("speaker_named", []):
            lines.append("%s named %s at %s as the speaker of words that nobody was known to have said, behind part %s of it." % (who(n["by"]), n["speaker"], n["at"], ", ".join(n["block_ids"])))
        for m in s.get("marks_removed", []):
            what = "removed" if m["how"] == "block_removed" else "rewrote without its link"
            now_at = "The mark is now on part %s." % ", ".join(m["moved_to"]) if m["moved_to"] else "No part has the mark now."
            lines.append("%s %s part %s of it at %s, version %s, which rested on words of an unknown speaker. %s" % (who(m["by"]), what, m["block_id"], m["at"], m["version"], now_at))
    if not statements:
        lines.append("Statements: none")
    return lines


def attempt(problems, what, work):
    """Adds what the work finds. A pack is made by strangers, so any failure while reading it is a finding too."""
    try:
        problems += work()
    except Exception as e:
        problems.append("%s cannot be read (%s)." % (what, e if isinstance(e, Unclear) else type(e).__name__))


def check(path, expected=None):
    """Returns the verdict, the problems, what the pack says about the text, the key fingerprint with what is wrong with the audit logs, and notes."""
    problems, about, notes, found = [], [], [], {"log": [], "records": [], "unchecked": []}
    wanted = clean_print(expected)
    if expected and not wanted:
        notes.append("What was entered is not a key fingerprint. It has 64 characters, 0 to 9 and a to f.")

    def everything():
        with zipfile.ZipFile(path) as pack:
            manifest_bytes = pack.read("manifest.json")
            public = base64.b64decode(pack.read("public-key.txt"))
            found["key"] = hashlib.sha256(public).hexdigest()
            if not ed25519_ok(public, manifest_bytes, base64.b64decode(pack.read("manifest.sig"))):
                problems.append("The signature of the manifest is wrong.")
            manifest = parse(manifest_bytes)
            attempt(problems, "What the pack says about the check of the audit logs", lambda: log_problems(manifest, found, notes))
            attempt(problems, "The list of files", lambda: file_problems(pack, manifest))
            audit = {}
            attempt(problems, "The audit extract", lambda: audit.update(parse(pack.read("audit.json"))) or audit_problems(public, audit))
            if manifest["format"] != "echoes-evidence-v1":
                # What cannot be read is damaged. What can be read and contradicts the log was so when it was signed.
                records = found["records"]
                attempt(problems, "The record of the item", lambda: records.extend(record_problems(pack, public, manifest, audit)) or [])
                attempt(problems, "What the audit log says about the item", lambda: records.extend(trace_problems(pack, audit, manifest, notes, found["unchecked"], list(records))) or [])
            else:
                found["unchecked"].append(ALL_RECORDS)
            attempt(problems, "What the pack says about the text", lambda: about.extend(summary(pack, manifest)) or [])
            found["item"], found["source"] = manifest["item_id"], manifest["source_sha256"]
        return []

    attempt(problems, "The file", everything)
    other = bool(wanted) and found.get("key", wanted) != wanted
    if problems and other:
        problems.append("It was also signed with another key than the one whose fingerprint was entered.")
    verdict = CHANGED if problems else OTHER_KEY if other else LOG_FAILED if found["log"] else RECORD_FAILED if found["records"] else UNCONFIRMED if not wanted else NOT_ALL if found["unchecked"] else CONFIRMED
    problems += found["records"]
    if verdict in (LOG_FAILED, RECORD_FAILED):
        notes.append("It was signed with the key whose fingerprint was entered." if wanted else WHERE)
    return verdict, problems, about, found, notes


def show(text):
    """Names come from the pack, so nothing in them may steer the terminal."""
    print("".join(c if c.isprintable() else "?" for c in str(text)))


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        print(__doc__)
        sys.exit(1)
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="backslashreplace")
    verdict, problems, about, found, notes = check(*sys.argv[1:])
    show("VERDICT: " + verdict)
    malay = {LOG_FAILED: LOG_FAILED_MS, RECORD_FAILED: RECORD_FAILED_MS, NOT_ALL: NOT_ALL_MS}.get(verdict)
    if malay:
        show("KEPUTUSAN: " + malay)
    for line in found["log"]:
        show(line)
    for line in problems:
        show("PROBLEM: " + line)
    if verdict not in (CHANGED, OTHER_KEY):
        for line in unchecked_lines(found["unchecked"]):
            show(line)
    if about:
        show("")
        if verdict in (CHANGED, OTHER_KEY):
            show("The pack says the following. Do not rely on it.")
        for line in about:
            show(line)
    show("")
    for name, label in (("item", "Item"), ("source", "SHA-256 of the original file"), ("key", "Key fingerprint of the signer")):
        if name in found:
            show("%s: %s" % (label, found[name]))
    for line in notes + {UNCONFIRMED: [WHERE], OTHER_KEY: [CHECK_PRINT]}.get(verdict, []):
        show(line)
    sys.exit({CHANGED: 1, LOG_FAILED: 1, RECORD_FAILED: 1, UNCONFIRMED: 2, OTHER_KEY: 3, NOT_ALL: 4, CONFIRMED: 0}[verdict])
