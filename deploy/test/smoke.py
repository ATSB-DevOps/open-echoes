"""Drives the test copy from outside, as people do: over HTTPS, with emailed codes.

  uv run --no-project --with httpx python deploy/test/smoke.py fill  state.json   first use, a full case, evidence pack
  uv run --no-project --with httpx python deploy/test/smoke.py check state.json   the same content is still readable (after a restore)
                                                                       with "older" behind it: made by an earlier version, so "not fully checked" will do
  uv run --no-project --with httpx python deploy/test/smoke.py part  state.json   sends one part of a new upload and leaves it
  uv run --no-project --with httpx python deploy/test/smoke.py drop  state.json   gives that upload up, so that its part is destroyed

Another copy than the usual one: SMOKE_SITE, SMOKE_MAIL and SMOKE_SECRETS.
"""
import base64, hashlib, io, json, os, pathlib, re, struct, subprocess, sys, tempfile, time, zipfile, zlib

import httpx

ROOT = pathlib.Path(__file__).resolve().parents[2]
SITE = os.environ.get("SMOKE_SITE", "https://localhost:18443")
BASE, MAIL = SITE + "/api/v1", os.environ.get("SMOKE_MAIL", "http://127.0.0.1:18498") + "/messages"
SECRETS = pathlib.Path(os.environ.get("SMOKE_SECRETS", ROOT / "secrets-test"))
PASSWORD = "correct horse battery staple"


def drawn():
    """A signature that can be seen: a dark wave on white."""
    wide, high, rows = 300, 120, []
    for y in range(high):
        rows.append(b"\0" + bytes(0 if abs(y - 60 - 35 * ((x // 20 % 2) * 2 - 1) * (1 - abs(x % 20 - 10) / 10)) < 4 and 20 < x < 280 else 255 for x in range(wide)))
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    head = struct.pack(">IIBBBBB", wide, high, 8, 0, 0, 0, 0)
    return base64.b64encode(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", head) + part(b"IDAT", zlib.compress(b"".join(rows))) + part(b"IEND", b"")).decode()


PNG = drawn()


def mailed(to, pattern, since):
    for _ in range(60):
        for m in reversed(httpx.get(MAIL).json()[since:]):
            if to in m["To"] and (hit := re.search(pattern, m["TextBody"])):
                return hit.group(1)
        time.sleep(0.5)
    raise SystemExit(f"no mail to {to} with {pattern}")


def mail_count():
    return len(httpx.get(MAIL).json())


class Person:
    def __init__(self, email):
        self.email, self.http = email, httpx.Client(base_url=BASE, headers={"x-echoes": "1", "origin": SITE}, verify=False, timeout=90)

    def __call__(self, method, path, body=None, expect=None, **kw):
        r = self.http.request(method, path, json=body, **kw)
        if expect:
            assert r.status_code == expect, f"{method} {path}: wanted {expect}, got {r.status_code} {r.text[:300]}"
        elif r.status_code >= 300:
            raise SystemExit(f"{method} {path} -> {r.status_code} {r.text[:600]}")
        return r.json() if r.headers.get("content-type", "").startswith("application/json") else r

    def code(self, step, since):
        assert step["next"] == "email_code", step
        self("POST", "/auth/code", {"ticket": step["ticket"], "code": mailed(self.email, r"\b(\d{6})\b", since)})
        return self

    def sign_in(self):
        since = mail_count()
        return self.code(self("POST", "/auth/login", {"email": self.email, "password": PASSWORD}), since)


def wait(who, path, done, seconds=240):
    end = time.time() + seconds
    while time.time() < end:
        v = who("GET", path)
        if v["status"] in done:
            return v
        if v["status"] == "failed":
            raise SystemExit(f"{path} failed: {v.get('error')}")
        time.sleep(1)
    raise SystemExit(f"{path} is still {v['status']}")


def fill(state):
    admin, since = Person("root@example.test"), mail_count()
    token = (SECRETS / "setup_token").read_text().strip()
    admin.code(admin("POST", "/setup", {"setup_token": token, "organisation": "Smoke test", "email": admin.email, "display_name": "Root Admin",
                                        "password": PASSWORD, "department": "Enforcement", "department_admin": True}), since)
    print("setup and emailed code: ok")
    dep = admin("GET", "/departments")["items"][0]

    officer, since = Person("amir@example.test"), mail_count()
    user = admin("POST", "/users", {"email": officer.email, "display_name": "Amir"})
    admin("POST", f"/users/{user['id']}/invite", {})
    invite = mailed(officer.email, r"#([A-Za-z0-9_\-=.]+)", since)
    since = mail_count()
    officer.code(officer("POST", "/auth/invite/accept", {"token": invite, "password": PASSWORD}), since)
    admin("POST", "/grants", {"user_id": user["id"], "scope": "department", "scope_id": dep["id"], "role": "operator"})
    print("invitation by email: ok")

    case = admin("POST", "/workspaces", {"department_id": dep["id"], "name": "Seri Bayu", "kind": "case"})
    with tempfile.TemporaryDirectory() as tmp:
        wav = pathlib.Path(tmp, "a.wav")
        subprocess.run(["espeak-ng", "-v", "ms", "-w", wav, "Selamat pagi. Nama saya Ali bin Abu. Saya bayar invois itu pada bulan Mac."], check=True)
        sound = wav.read_bytes()
    up = officer("POST", "/uploads", {"workspace_id": case["id"], "filename": "a.wav", "size": len(sound), "title": "Interview", "classification": "internal",
                                      "language_hints": ["ms"], "source": "upload", "options": {"diarize": True, "second_opinion": True, "translate_to": []}})
    officer("PUT", f"/uploads/{up['id']}/parts/0", content=sound, headers={"content-type": "application/octet-stream", "x-part-sha256": hashlib.sha256(sound).hexdigest()})
    done = officer("POST", f"/uploads/{up['id']}/complete", {})
    item = wait(officer, f"/items/{(done.get('item') or done)['id']}", ["needs_review"])
    path = f"/items/{item['id']}"
    assert item["sha256"] == hashlib.sha256(sound).hexdigest(), "the stored fingerprint differs from the file sent"
    print("upload in parts and transcription: ok,", len(officer("GET", path + "/segments")["items"]), "passages")

    for kind in ("translation", "summary", "extraction"):
        r = officer("POST", path + "/renditions", {"kind": kind, "language": "en"})
        wait(officer, f"/renditions/{r['id']}", ["done"])
    print("translation, summary, facts: ok")

    form = next(t for t in officer("GET", "/templates")["items"] if t["style"] == "qa" and t["language"] == "en")
    st = officer("POST", path + "/statements", {"template_id": form["id"], "language": "en", "ai_draft": True})
    sp = f"/statements/{st['id']}"
    for _ in range(120):
        st = officer("GET", sp)
        if (st.get("drafting") or {}).get("status", "done") in ("done", "failed"):
            break
        time.sleep(1)
    st = officer("GET", sp)  # the draft may have come while that answer was being put together: old text, and no job any more
    officer("PUT", sp, {"header": {f["key"]: "x" for f in form["header_fields"]}, "blocks": st["blocks"], "expected_version": st["version"],
                       "seen_segments": {s["id"]: s["revision"] for s in officer("GET", path + "/segments")["items"]}})
    now = lambda who: {"expected_version": who("GET", sp)["version"]}
    officer("POST", sp + "/submit", now(officer))
    officer("POST", sp + "/readback", {**now(officer), "language": "ms", "method": "officer_read", "confirmed": True, "corrections": []})
    seen = now(officer)
    sign = lambda role, expect=200: officer("POST", sp + "/sign", {**seen, "signer_name": "Ali", "signer_role": role, "method": "drawn", "image_png_base64": PNG, "consent_text": "True."}, expect=expect)
    sign("witness", 409)  # only on a device that was handed over
    officer("POST", "/me/handover", {**seen, "statement_id": st["id"], "role": "witness"})
    sign("witness")
    officer("POST", "/me/handover/end", {"password": PASSWORD}, expect=204)
    sign("officer")
    read = lambda who: {**now(who), "expected_signatures": len(who("GET", sp)["signatures"])}
    officer("POST", sp + "/lock", read(officer), expect=403)
    assert admin("POST", sp + "/lock", read(admin))["status"] == "locked"
    print("statement written, read back, signed, locked by a second person: ok")

    for w in admin("GET", path)["warnings"]:
        if w["serious"]:
            officer("POST", f"{path}/warnings/{w['id']}/acknowledge", {"note": "Listened to it"})
    seg = admin("GET", path + "/segments")
    body = {"expected_transcript_version": seg["transcript_version"], "warnings_read": [w["id"] for w in admin("GET", path)["warnings"] if w["acknowledged_at"]]}
    if seg["open_marks"]:
        admin("POST", path + "/certify", body, expect=409)
        body |= {"accept_open_marks": seg["open_marks"], "note": "Heard it twice"}
    admin("POST", path + "/certify", body)
    print("certified, open marks:", seg["open_marks"])

    pack = b""
    for fmt in ("txt", "srt", "docx", "pdf", "json", "section90a_pdf", "evidence_pack"):
        j = admin("POST", path + "/exports", {"format": fmt})
        wait(admin, f"/jobs/{j['id']}", ["done"])
        r = admin.http.get(f"/exports/{j['id']}/file")
        assert r.status_code == 200 and r.content, fmt
        pack = r.content
    verify(pack)
    print("exports and evidence pack: ok")
    pathlib.Path(state).write_text(json.dumps({"item": item["id"], "statement": st["id"], "sha256": item["sha256"], "segments": [s["text"] for s in seg["items"]], "case": case["id"]}))


def verify(pack, good=(0,)):
    key = httpx.get(BASE + "/signing-key", verify=False).json()["fingerprint"]
    with tempfile.TemporaryDirectory() as tmp:
        p, v = pathlib.Path(tmp, "pack.zip"), pathlib.Path(tmp, "verify.py")
        p.write_bytes(pack)
        v.write_bytes(zipfile.ZipFile(io.BytesIO(pack)).read("verify.py"))
        for args, codes in (([key], good), ([], (2,)), (["0" * 64], (3,))):
            r = subprocess.run([sys.executable, "-I", v, p, *args], capture_output=True, text=True)
            assert r.returncode in codes, f"verify.py {args}: {r.returncode}\n{r.stdout}{r.stderr}"


def check(state, made_by=""):
    assert made_by in ("", "older"), made_by
    was, admin = json.loads(pathlib.Path(state).read_text()), Person("root@example.test").sign_in()
    path = f"/items/{was['item']}"
    assert hashlib.sha256(admin("GET", path + "/original").content).hexdigest() == was["sha256"], "the original file changed"
    assert [s["text"] for s in admin("GET", path + "/segments")["items"]] == was["segments"], "the text changed"
    assert admin("GET", path)["status"] == "certified"
    assert admin("GET", f"/statements/{was['statement']}")["status"] == "locked"
    j = admin("POST", path + "/exports", {"format": "evidence_pack"})
    wait(admin, f"/jobs/{j['id']}", ["done"])
    # 4 only when an earlier version made the records: genuine, but its log does not say enough about them.
    verify(admin("GET", f"/exports/{j['id']}/file").content, (0, 4) if made_by else (0,))
    print("sign-in, original, text, certificate, statement and a new evidence pack: ok")


def part(state):
    was, who = json.loads(pathlib.Path(state).read_text()), Person("amir@example.test").sign_in()
    up = who("POST", "/uploads", {"workspace_id": was["case"], "filename": "b.wav", "size": 20_000_000, "title": "Left", "classification": "internal"})
    data = os.urandom(up["part_size"])
    who("PUT", f"/uploads/{up['id']}/parts/0", content=data, headers={"content-type": "application/octet-stream", "x-part-sha256": hashlib.sha256(data).hexdigest()})
    cookies = {c.name: c.value for c in who.http.cookies.jar}
    pathlib.Path(state).write_text(json.dumps(was | {"upload": up["id"], "cookies": cookies}))


def drop(state):
    was, who = json.loads(pathlib.Path(state).read_text()), Person("amir@example.test")
    who("DELETE", f"/uploads/{was['upload']}", headers={"cookie": "; ".join(f"{k}={v}" for k, v in was["cookies"].items())})


if __name__ == "__main__":
    {"fill": fill, "check": check, "part": part, "drop": drop}[sys.argv[1]](*sys.argv[2:])
