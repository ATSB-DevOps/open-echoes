#!/usr/bin/env python3
"""Lets every single command of the daily backup, of the bundle, of init.sh and of the restore go wrong once, and looks what is left behind.

Usage: deploy/test/faults.py [cases|daily|mixed|bundle|init ...] [--only KIND:TEXT]     needs gpg; no Docker, no database, no root
       deploy/test/faults.py restore      the same for restore.sh, with real databases in six small containers that it removes again

Each command that a script calls gets a stand-in. A call is known by its command, its arguments and how often just that was called before
("sha256sum database.gpg files.gpg #2"), so it is the same call in every run. It fails without doing anything ("fail"), fails after it did
its work ("after"), or it and all others are ended with SIGKILL just before it ("kill"). The last one only imitates a power failure: what a
disk loses in a real one is not tried. A call that was chosen and not reached is a fault as well. --only takes every call with that text in it.
After each, also when the script reports a failure, the same rules hold: nothing foreign is gone or changed; no good backup is gone unless the
new one and its copy are there and whole; success is said only when every part is there; and nothing that the script says is untrue."""
import atexit, hashlib, json, os, queue, re, shlex, shutil, signal, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parents[2]
NAMES = """awk bash cat chmod chown cmp comm cp cut date dirname docker du find flock gpg grep head id ln mkdir mktemp mv openssl realpath rm sed
rmdir setfacl sh sha256sum sleep sort stat sync tail tar touch tr true wc xargs basename""".split()
KINDS = ("fail", "after", "kill")
STAND_IN = r'''#!/bin/bash
id="@NAME@ $*"; id=$(@SED@ -E -f "$FAULTS/plain" <<< "${id//$'\n'/ }")
exec 8>> "$FAULTS/lock"; @FLOCK@ 8; n=1
while IFS= read -r line; do [ "$line" != "$id" ] || n=$((n + 1)); done < "$FAULTS_CALLS"
echo "$id" >> "$FAULTS_CALLS"; exec 8>&-
if [ "$id #$n" = "$FAULT_AT" ]; then
  echo "$id #$n" > "$FAULTS/hit"
  code=1; case @NAME@ in grep | sort) code=2;; esac
  case $FAULT_KIND in
    fail) exit $code;;
    after) @REAL@ "$@"; exit $code;;
    kill) kill -9 -- "-$FAULT_GROUP"; read -r -t 9 <> <(:);;
  esac
fi
exec @REAL@ "$@"
'''.replace("@SED@", shutil.which("sed")).replace("@FLOCK@", shutil.which("flock"))
# What is different in every run, and would make another call of the same one.
PLAIN = r"""s#@DIR@#@#g
s/echoes-2026010([0-9])T000000Z/old\1/g
s/20[0-9]{2}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z/TIME/g
s/20[0-9]{6}[tT][0-9]{6}[zZ]?/TIME/g
s/@[0-9]{9,}/@TIME/g
s/[0-9a-f]{16,}/HEX/g
s/_[0-9a-f]{8}\b/_HEX/g
s/\btmp\.[A-Za-z0-9]{10}/tmp.X/g
s/(out\.tar|\.env|secrets\/\.?[a-z_]+)\.[A-Za-z0-9]{6}\b/\1.X/g
s/ [0-9]{3,} / BYTES /g
"""
BLOB = "0123456789abcdef0123456789abcdef"
DOCKER = r'''#!/bin/bash
# Stands in for Docker: the API is a folder, the database a few answers.
all=" $* "
while [ $# -gt 0 ] && [ "$1" != api ] && [ "$1" != postgres ]; do shift; done
service=$1; shift
if [ "$service" = api ]; then
  [ "$1" != -c ] || set -- sh "$@"
  args=(); for a in "$@"; do [ "$a" != /data ] || a=$DATA; args+=("$a"); done; exec "${args[@]}"
fi
case $all in
  *" pg_dump "*) echo PGDMP; head -c 3000 /dev/zero;;
  *"pg_restore "*) cat > /dev/null; printf 'COPY public.blobs (id, size, deleted_at) FROM stdin;\n@BLOB@\t100\t\\N\n\\.\n';;
  *"insert into backup_holds"*) echo 7;;
  *"delete from backup_holds"*) ;;
  *"pg_namespace"*) echo f;;
  *" select "* | *"select "*) echo t;;
  *) echo "unexpected:$all" >&2; exit 2;;
esac
'''.replace("@BLOB@", BLOB)


def manifest(folder: Path, version: int = 2, sso: bool | None = None) -> str:
    sso = (folder / "sso-database.gpg").exists() if sso is None else sso
    names = ["database.gpg", "files.gpg"] + ["sso-database.gpg", "sso-secret.gpg"] * sso
    sums = "".join(f"{hashlib.sha256((folder / n).read_bytes()).hexdigest()}  {n}\n" for n in names)
    return sums if version == 1 else f"# Echoes backup, {'with' if sso else 'without'} single sign-on\n{sums}# complete\n"


def sound(folder: Path, new: bool = False) -> bool:
    """A new one has to have all four parts: the database of the fixture says that there are accounts of single sign-on."""
    try:
        said = (folder / "SHA256SUMS").read_bytes().decode()
        if new:
            return said == manifest(folder, 2, True) and {f.name for f in folder.iterdir()} == OWN
        return said in (manifest(folder, 1), manifest(folder, 2))
    except OSError:
        return False


def make_set(folder: Path, version: int = 2) -> None:
    folder.mkdir(parents=True)
    for name in ("database.gpg", "files.gpg"):
        (folder / name).write_bytes(f"{folder.name} {name}".encode())
    (folder / "SHA256SUMS").write_text(manifest(folder, version))


def contents(folder: Path) -> dict[str, bytes]:
    return {str(f.relative_to(folder)): f.read_bytes() for f in folder.rglob("*") if f.is_file()}


class Run:
    """One run in a folder of its own."""

    def __init__(self, at: str, kind: str, docker: str = DOCKER):
        self.at, self.kind = at, kind
        self.dir = Path(tempfile.mkdtemp(prefix="echoes-faults."))
        self.bin = self.dir / "bin"
        self.bin.mkdir()
        (self.dir / "docker").write_text(docker)
        (self.dir / "docker").chmod(0o755)
        (self.dir / "plain").write_text(PLAIN.replace("@DIR@", str(self.dir)))
        self.calls: list[str] = []
        for name in NAMES:
            # Nothing waits here. That a wait fails is tried all the same.
            real = str(self.dir / "docker") if name == "docker" else shutil.which("true" if name == "sleep" else name)
            if real:
                # The rm of this machine may be a script that looks for others itself, so it gets the usual PATH back.
                real = f"{shutil.which('env')} PATH={shlex.quote(os.environ['PATH'])} {real}" if name == "rm" else real
                (self.bin / name).write_text(STAND_IN.replace("@NAME@", name).replace("@REAL@", real))
                (self.bin / name).chmod(0o755)

    def start(self, *command: str, at: str | None = None, **env: str) -> None:
        calls = self.dir / ("calls-again" if self.calls else "calls")
        calls.write_text("")
        shown = {k: v for k, v in os.environ.items() if not k.startswith(("ECHOES_", "COMPOSE_"))}
        shown |= {"PATH": str(self.bin), "FAULTS": str(self.dir), "FAULTS_CALLS": str(calls), "FAULT_AT": self.at if at is None else at, "FAULT_KIND": self.kind} | env
        # Only the stand-ins are to be found: a command without one fails, and that shows.
        go = 'export FAULT_GROUP=$$; exec /bin/bash "$@"'
        p = subprocess.Popen(["/bin/bash", "-c", go, "-", *command], env=shown, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True, text=True)
        try:
            self.said = p.communicate(timeout=120)[0]
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
            self.said = p.communicate()[0] + "\nIT HANGS"
        self.code = p.returncode
        if not self.calls:
            seen: dict[str, int] = {}
            for call in calls.read_text().splitlines():
                seen[call] = seen.get(call, 0) + 1
                self.calls.append(f"{call} #{seen[call]}")

    @property
    def hit(self) -> str:
        return (self.dir / "hit").read_text().strip() if (self.dir / "hit").exists() else ""

    def tree(self, *parts: str) -> Path:
        root = self.dir / "echoes"
        root.mkdir()
        for part in parts:
            (shutil.copytree if (HERE / part).is_dir() else shutil.copy2)(HERE / part, root / part)
        return root


def daily(at: str, kind: str, change=lambda run, sets, state: None, more: str = "", docker: str = DOCKER, **env: str):
    run = Run(at, kind, docker)
    root, data, sets, away = run.tree("deploy"), run.dir / "data", run.dir / "sets", run.dir / "away"
    blob = data / "blobs" / BLOB[:2] / BLOB
    blob.parent.mkdir(parents=True)
    blob.write_bytes(bytes(128))
    state = data / "last_backup.json"
    state.write_text('{"at":"2026-01-01T00:00:00Z","ok":true,"bytes":1,"copied":true}')
    away.mkdir()
    (root / "secrets").mkdir()
    (root / "secrets/authentik_secret_key").write_text("key")
    (run.dir / "pass").write_text("words\n")
    before = [f"echoes-2026010{n}T000000Z" for n in (1, 2, 3)]
    for n, name in enumerate(before):
        make_set(sets / name, 1 if n < 2 else 2)
    # What was cut off, and what somebody else keeps here.
    rests = ["echoes-20260104T000000Z.unfinished", "echoes-20260105T000000Z.removing"]
    for name, file in ((rests[0], "database.gpg"), (rests[1], "files.gpg"), (rests[1], "SHA256SUMS"), ("notes", "mine.txt"), ("notes", "files.gpg")):
        (sets / name).mkdir(exist_ok=True)
        (sets / name / file).write_text("half")
    (sets / "letter.txt").write_text("mine")
    (run.dir / "settings").write_text(
        f"ECHOES_BACKUP_DIR={sets}\nECHOES_BACKUP_PASSPHRASE_FILE={run.dir}/pass\nECHOES_BACKUP_KEEP=2\nECHOES_BACKUP_COPY='cp -r \"$1\" {away}/'\n"
        f"ECHOES_BACKUP_CHECK='cd \"{away}/$(basename \"$1\")\"; sha256sum *'\n{more}")
    change(run, sets, state)
    old, was, good = contents(sets), state.read_text() if state.exists() else "", [n for n in before if sound(sets / n)]
    # Everything that has the name of a backup, and is one or the rest of one. All else must be there afterwards, whatever happened.
    ours = [n for n in [*before, *rests] if (sets / n).is_dir() and not (sets / n).is_symlink() and (n in good if n in before else {f.name for f in (sets / n).iterdir()} <= OWN)]
    ours += [d.name for d in sets.iterdir() if d.name.endswith("Z.unfinished") and {f.name for f in d.iterdir()} <= OWN]
    odd = [d.name for d in sets.glob("echoes-*") if d.name not in ours]
    run.start(str(root / "deploy/backup-daily.sh"), ECHOES_BACKUP_SETTINGS=str(run.dir / "settings"), DATA=str(data), **env)

    now, wrong = contents(sets), []
    here = sorted(d.name for d in sets.iterdir() if re.fullmatch(r"echoes-\d{8}T\d{6}Z", d.name))
    new = [n for n in here if n not in before and "echoes-202602" < n < "echoes-2090"]
    run.here, run.new, run.state = here, new, json.loads(state.read_text()) if state.exists() else None
    run.kept = all(now.get(f) == content for f, content in old.items())
    made = bool(new) and sound(sets / new[0], True)
    copied = bool(new) and sound(away / new[0], True)
    said, changed = run.state or {}, (state.read_text() if state.exists() else "") != was
    fresh = changed and bool(said)
    all_well = fresh and said["ok"] is True and said["copied"] in (True, None) and said.get("old_ok", True) is True

    # Nothing foreign is gone or changed, and no good backup unless there is a better one.
    wrong += [f"{f} is gone or changed, and it is not ours" for f, content in old.items() if f.split("/")[0] not in ours and now.get(f) != content]
    wanted = "ECHOES_BACKUP_COPY=none" not in more
    if not run.kept and not (made and (copied or not wanted)):
        wrong.append(f"something old is gone, and the new backup and its copy are not there: {here}")
    if not run.kept and odd and kind == "kill":
        wrong.append(f"something old is gone although {odd} is there")
    if sum(sound(sets / n) for n in here) < min(len(good), 2):
        wrong.append(f"good backups are lost: {here}")
    wrong += [f"{n} looks finished and is not" for n in new if not sound(sets / n, True)]
    # What Echoes was told is so.
    if fresh and said["ok"] is True and not (made and said["at"].replace("-", "").replace(":", "") == new[0][7:]):
        wrong.append(f"Echoes was told of a backup that is not there: {said}")
    if fresh and said["copied"] is True and not copied:
        wrong.append("Echoes was told of a copy that is not there")
    # What was said is so.
    unsure = "MAY NOT KNOW" in run.said or "COULD NOT BE TOLD" in run.said
    for text, so in {"Nothing old was removed": run.kept, "BACKUP IS GOOD": made, "backup itself is good": made, "older ones. Only": not odd, "DID NOT START": not new and not changed, "Nothing was started": not new}.items():
        if text in run.said and not so:
            wrong.append(f"it says '{text}', and that is not so")
    wrong += [f"{n} was not removed" for n in re.findall(r"^removed (.*)$", run.said, re.M) if (sets / n).exists()]
    if run.code == 0 and not (all_well and made and (copied or not wanted) and not odd and here == [before[2], *new] and not any((sets / r).exists() for r in rests)):
        wrong.append(f"it says that all is well: {here} {said}")
    if run.code != 0 and kind != "kill" and not unsure and "still runs" not in run.said and (not changed or all_well or said.get("copied") == "pending"):
        wrong.append(f"it failed, and neither Echoes nor its last lines say so: {said}")
    if "IT HANGS" in run.said:
        wrong.append("it hangs")
    return run, wrong


OWN = {"SHA256SUMS", "database.gpg", "files.gpg", "sso-database.gpg", "sso-secret.gpg"}


def foreign(run: Run, sets: Path, state: Path) -> None:
    """Something of somebody else in what was cut off."""
    (sets / "echoes-20260104T000000Z.unfinished/notes.txt").write_text("mine")
    (sets / "echoes-20260105T000000Z.removing/notes.txt").write_text("mine")


def mixed(at: str, kind: str):
    """The same run where nothing may be removed. It must never end well, and nothing that was there may change."""
    run, wrong = daily(at, kind, foreign)
    if not run.kept:
        wrong.append("something was removed")
    if run.code == 0:
        wrong.append("it says that all is well")
    if not at and not (run.state["ok"] and run.state["copied"] is True and run.state.get("old_ok") is False):
        wrong.append(f"Echoes was told {run.state}")
    return run, wrong


def cases(*_):
    """Whole runs that end in one certain way."""
    wrong = []

    def expect(name: str, holds, change=lambda run, sets, state: None, more: str = "", docker: str = DOCKER, kind: str = "", **env: str) -> None:
        run, broken = daily("", kind, change, more, docker, **env)
        try:
            fine = holds(run)
        except Exception as e:
            fine = repr(e)
        if fine is not True or broken:
            wrong.append(f"{name} ({fine}, {broken}, exit {run.code}, {run.here}, {run.state}): {run.said}")
        shutil.rmtree(run.dir)

    def named(name: str):
        return lambda r, sets, state: (sets / name).mkdir()

    failed = lambda r: r.code != 0 and r.state["ok"] is False and r.state["copied"] is None and r.kept and len(r.here) == 3
    expect("no settings", failed, lambda r, sets, state: (r.dir / "settings").unlink())
    expect("settings with a mistake", failed, more="if\n")
    expect("settings that end the run", failed, more="exit 0\n")
    expect("no folder set", failed, more="ECHOES_BACKUP_DIR=\n")
    expect("no number to keep", failed, more="ECHOES_BACKUP_KEEP=all\n")
    expect("an empty passphrase", failed, lambda r, sets, state: (r.dir / "pass").write_text(""))
    expect("a passphrase after an empty line", failed, lambda r, sets, state: (r.dir / "pass").write_text("\nwords\n"))
    expect("no passphrase", failed, lambda r, sets, state: (r.dir / "pass").unlink())
    expect("the folder is a file", failed, lambda r, sets, state: (r.dir / "file").write_text(""), more="ECHOES_BACKUP_DIR=$ECHOES_BACKUP_DIR/../file\n")
    expect("a passphrase with a Windows line end", failed, lambda r, sets, state: (r.dir / "pass").write_bytes(b"words\r\n"))
    expect("settings with Windows line ends", failed, lambda r, sets, state: (r.dir / "settings").write_bytes((r.dir / "settings").read_bytes().replace(b"\n", b"\r\n")))
    for value in ("0", "' '", "no"):
        expect(f"ECHOES_BARE={value}", failed, more=f"ECHOES_BARE={value}\n")
    for value in ("", "0", "no", "1", "11"):
        for more in ("", "unset ECHOES_BARE\n"):
            expect(f"ECHOES_BARE={value!r} for the command, where there is Docker {more!r}", lambda r: failed(r) and f"ECHOES_BARE is '{value}' for this command" in r.said, more=more, ECHOES_BARE=value)
    expect("ECHOES_BARE=11 where there is Docker", failed, more="ECHOES_BARE=11\n")
    expect("ECHOES_BARE=1 where there is Docker", failed, more="ECHOES_BARE=1\n")
    expect("a name that is no setting", lambda r: failed(r) and "ECHOES_BACKUP_KEPT" in r.said, more="ECHOES_BACKUP_KEPT=3\n")
    for value in ("' '", "backups", '"$ECHOES_BACKUP_DIR "'):
        expect(f"the folder is {value}", failed, more=f"ECHOES_BACKUP_DIR={value}\n")
    for value in ("blank", "' '", "14x"):
        expect(f"to keep: {value}", failed, more=f"ECHOES_BACKUP_KEEP={value}\n")
    expect("a blank key of single sign-on", failed, lambda r, sets, state: (r.dir / "echoes/secrets/authentik_secret_key").write_text(" \n"))

    def dotenv(line: str):
        return lambda r, sets, state: ((r.dir / "echoes/secrets").rename(r.dir / "echoes/my keys"), (r.dir / "echoes/.env").write_bytes(b"A=1\n" + line.encode()))

    for line in ('ECHOES_SECRETS_DIR="./my keys"\n', "ECHOES_SECRETS_DIR='./my keys'", '# ECHOES_SECRETS_DIR=x\n  # and ECHOES_SECRETS_DIR\nMY_ECHOES_SECRETS_DIR_2=x\nECHOES_SECRETS_DIR="./my keys"\n',
                 'B=a b\nC="a b # c"\nD=\'say "it"\'\nE="it\'s \\"so\\""\nF=Echoes <a@b.example>\nG=\nH=""\n\n \t\n  # it\'s "\nI=a#b\\c$d\nECHOES_SECRETS_DIR="./my keys"\n'):
        expect(f"in .env: {line!r}", lambda r: r.code == 0, dotenv(line))
    right = 'ECHOES_SECRETS_DIR="./my keys"'
    for number, line in (
        (2, "ECHOES_SECRETS_DIR=./my keys\n"), (2, f"{right} # mine\n"), (2, f"{right}\r\n"), (2, f"export {right}\n"), (2, f" {right}\n"), (2, 'ECHOES_SECRETS_DIR = "./my keys"\n'),
        (2, 'ECHOES_SECRETS_DIR: "./my keys"\n'), (2, 'ECHOES_SECRETS_DIR="./my" keys\n'), (2, 'ECHOES_SECRETS_DIR="./my keys\n'), (2, "ECHOES_SECRETS_DIR=$HOME/keys\n"), (2, "ECHOES_SECRETS_DIR=\n"),
        (2, 'ECHOES_SECRETS_DIR=""\n'), (2, "ECHOES_SECRETS_DIR=''\n"), (2, "ECHOES_SECRETS_DIR=' '\n"), (2, "ECHOES_SECRETS_DIR\n"), (3, f"{right}\n{right}\n"), (4, f"{right}\n\nexport {right}\n"),
        (2, f"{chr(0xFEFF)}{right}\n"), (2, f"B=x\\\n{right}\n"), (2, f'B="x\n{right}\n'),
        # Lines about something else, after which systemd or Compose may take the setting for a part of another one.
        (2, f'B= "x\n{right}\ny"\n'), (2, f"B= 'x\n{right}\ny'\n"), (2, f'  B="x\n{right}\ny"\n'), (2, f'B ="x\n{right}\ny"\n'), (2, f'B="x" "y\n{right}\nz"\n'), (2, f'B="x\\"\n{right}\n"\n'),
        (2, f"B='x\\'\n{right}\n'\n"), (2, f"# x\\\n{right}\n"), (2, f"# x\r{right}\n"), (2, f"export B=x\n{right}\n"), (2, f"B: x\n{right}\n"), (2, f"B = x\n{right}\n"), (2, f"B\n{right}\n"),
        (2, f"; x\n{right}\n"), (2, f'B="x" # y\n{right}\n'), (2, f"B=x\"y\n{right}\n"), (3, f"{right}\nB= 'x\n"), (3, f"{right}\nB=x\r\n"),
    ):
        expect(f"in .env: {line!r}", lambda r: failed(r) and f"Line {number} of " in r.said, dotenv(line))
    owed = '{"at":"2026-01-01T00:00:00Z","ok":true,"bytes":1,"copied":"pending","old_ok":false}'
    expect("a failure while a copy is owed and an old one is damaged", lambda r: r.state["ok"] is False and r.state["copied"] is False and r.state["old_ok"] is False,
           lambda r, sets, state: (state.write_text(owed), (r.dir / "pass").unlink()))

    good = lambda r: r.code == 0 and r.state["old_ok"] is True
    expect("all is well", lambda r: good(r) and r.state["copied"] is True)
    expect("all is well again", lambda r: good(r) and r.state["copied"] is True, lambda r, sets, state: state.write_text(owed))
    expect("settings of other programs", good, CDPATH="/tmp", TAR_OPTIONS="--exclude=*", PGHOST="elsewhere", ECHOES_BACKUP_KEEP="1", ECHOES_BACKUP_COPIED="x")
    expect("no copies wanted", lambda r: good(r) and r.state["copied"] is None, more="ECHOES_BACKUP_COPY=none\nunset ECHOES_BACKUP_CHECK\n")
    expect("an empty rest", good, named("echoes-20260106T000000Z.unfinished"))
    expect("somebody makes one right now", lambda r: good(r) and "unfinished" not in r.said.replace("echoes-20260104T000000Z.unfinished", ""),
           lambda r, sets, state: (sets / time.strftime("echoes-%Y%m%dT%H%M%SZ.unfinished", time.gmtime(time.time() - 7200))).mkdir())
    no_copy = lambda r: r.code != 0 and r.state["ok"] is True and r.state["copied"] is False and r.kept and len(r.here) == 4 and "THE COPY" in r.said
    expect("the line about the copy went missing", lambda r: no_copy(r) and "is missing or holds no command" in r.said, more="unset ECHOES_BACKUP_COPY\n")
    expect("the line about the copy is empty", no_copy, more="ECHOES_BACKUP_COPY=\n")
    for text in ("   ", " \t ", "# rsync", "\n  # one\n\t# two\n"):
        expect(f"a copy command that is only {text!r}", no_copy, more=f"ECHOES_BACKUP_COPY='{text}'\n")
    expect("a copy command that does nothing", lambda r: no_copy(r) and "did not show" not in r.said, more="ECHOES_BACKUP_COPY=true\n")
    expect("a copy that lacks a file", lambda r: no_copy(r) and "did not show files.gpg" in r.said, lambda r, sets, state: (r.dir / "settings").open("a").write(f"ECHOES_BACKUP_COPY='cp -r \"$1\" {r.dir}/away/; echo x > \"{r.dir}/away/$(basename \"$1\")/files.gpg\"'\n"))
    for how, name in (("rm \"{0}/SHA256SUMS\"", "SHA256SUMS"), ("echo >> \"{0}/SHA256SUMS\"", "SHA256SUMS"), ("rm \"{0}/sso-secret.gpg\"", "sso-secret.gpg")):
        expect(f"a copy after {how}", lambda r: no_copy(r) and f"did not show {name}" in r.said,
               lambda r, sets, state: (r.dir / "settings").open("a").write(f"ECHOES_BACKUP_COPY='cp -r \"$1\" {r.dir}/away/; {how.format(str(r.dir) + '/away/$(basename $1)')}'\n"))
    for name in ("DIR", "PASSPHRASE_FILE", "KEEP"):
        expect(f"{name} set to nothing", failed, more=f"ECHOES_BACKUP_{name}=''\n")
    expect("ECHOES_BARE set to nothing", failed, more="ECHOES_BARE=\n")
    expect("a check set to nothing", no_copy, more="ECHOES_BACKUP_CHECK=''\n")
    for text in ("", " # later"):
        expect(f"no copies wanted, and the check is {text!r}", no_copy, more=f"ECHOES_BACKUP_COPY=none\nECHOES_BACKUP_CHECK='{text}'\n")
    for check in ("false", "echo wrong"):
        expect(f"no copies wanted, and the check is {check}", lambda r: no_copy(r) and "nothing that ECHOES_BACKUP_CHECK could check" in r.said, more=f"ECHOES_BACKUP_COPY=none\nECHOES_BACKUP_CHECK='{check}'\n")
    expect("a check without a command", no_copy, more="ECHOES_BACKUP_CHECK=' # later'\n")
    expect("a check that sees nothing", no_copy, more="ECHOES_BACKUP_CHECK=true\n")
    expect("no check", lambda r: good(r) and r.state["copied"] is True and "Nobody checked the copy" in r.said, more="unset ECHOES_BACKUP_CHECK\n")
    expect("never a copy", no_copy, lambda r, sets, state: state.unlink(), more="unset ECHOES_BACKUP_COPY\n")
    expect("a copy that fails", no_copy, more="ECHOES_BACKUP_COPY='exit 7'\n")
    expect("a copy of which only the first part fails", no_copy, more="ECHOES_BACKUP_COPY='false; true'\n")
    expect("a copy that is stopped", no_copy, more="ECHOES_BACKUP_COPY='kill -TERM $PPID'\n")
    expect("everything is killed during the copy", lambda r: r.state["ok"] is True and r.state["copied"] == "pending" and r.kept, more="ECHOES_BACKUP_COPY='kill -KILL $PPID'\n", kind="kill")

    # Old ones that are not in order. All of it stays, and Echoes hears of it.
    alarm = lambda r: r.code != 0 and r.state["ok"] is True and r.state["copied"] is True and r.state["old_ok"] is False and r.kept and len(r.new) == 1 and "ARE NOT IN ORDER" in r.said

    def payload(r: Run, sets: Path, state: Path) -> None:
        f = sets / before3 / "files.gpg"
        at, data = f.stat(), f.read_bytes()
        f.write_bytes(b"XX" + data[2:])
        os.utime(f, ns=(at.st_atime_ns, at.st_mtime_ns))

    def sums(how):
        return lambda r, sets, state: [f.write_text(how(f.read_text())) for f in [sets / before3 / "SHA256SUMS"]]

    before3 = "echoes-20260103T000000Z"
    expect("a damaged file", lambda r: alarm(r) and f"{before3} IS DAMAGED" in r.said, payload)
    expect("sums that are cut off", alarm, sums(lambda t: t[:-10]))
    expect("sums without the last line", alarm, sums(lambda t: t.replace("# complete\n", "")))
    expect("sums with a wrong character", alarm, sums(lambda t: t.replace(t.splitlines()[1][0], "X", 1)))
    for place in (3, 70):
        expect(f"a zero byte at {place}", alarm, sums(lambda t: t[:place] + "\0" + t[place:]))
    expect("no sums", alarm, lambda r, sets, state: (sets / before3 / "SHA256SUMS").unlink())
    expect("a file is missing", alarm, lambda r, sets, state: (sets / before3 / "files.gpg").unlink())
    expect("only one file of single sign-on", alarm, lambda r, sets, state: (sets / before3 / "sso-secret.gpg").write_text("x"))
    expect("something else beside a backup", alarm, lambda r, sets, state: (sets / before3 / "notes.txt").write_text("mine"))
    expect("something else in what was cut off", alarm, foreign)
    expect("one from the future", alarm, lambda r, sets, state: make_set(sets / "echoes-20900101T000000Z"))

    def rest(hours: float, file: str = "", end: str = "unfinished"):
        def make(r: Run, sets: Path, state: Path) -> None:
            d = sets / time.strftime(f"echoes-%Y%m%dT%H%M%SZ.{end}", time.gmtime(time.time() + 3600 * hours))
            d.mkdir()
            if file:
                (d / file).write_text("mine")
        return make

    for hours in (-30, -2, -1):
        expect(f"something else in what was begun {hours} hours ago", alarm, rest(hours, "notes"))
    for hours in (1, 48):
        for file in ("", "database.gpg", "notes"):
            for end in ("unfinished", "removing"):
                expect(f"an {end} one with {file!r} from {hours} hours ahead", alarm, rest(hours, file, end))
    expect("half a backup that somebody makes right now", lambda r: good(r) and len([f for f in contents(r.dir / "sets") if ".unfinished/" in f]) == 1, rest(-1, "database.gpg"))
    for name in ("20250231T000000Z", "20250229T120000Z", "20251301T000000Z", "20250101T240000Z", "20250101T006000Z", "20250101T000060Z", "00000000T000000Z"):
        expect(f"a whole one from {name}", alarm, lambda r, sets, state: make_set(sets / f"echoes-{name}"))
        for end in ("unfinished", "removing"):
            expect(f"an {end} one from {name}", lambda r: alarm(r) and f"echoes-{name}.{end} is not" in r.said, lambda r, sets, state: (sets / f"echoes-{name}.{end}").mkdir())
    expect("one from 29 February 2024", good, lambda r, sets, state: (sets / "echoes-20240229T235959Z.unfinished").mkdir())
    expect("a name that is not known", alarm, lambda r, sets, state: make_set(sets / "echoes-20260106T000000Z.old"))
    expect("a link", alarm, lambda r, sets, state: (make_set(r.dir / "elsewhere"), (sets / "echoes-20260106T000000Z").symlink_to(r.dir / "elsewhere")))

    expect("a file that is called .lock", good, lambda r, sets, state: (sets / ".lock").write_text("mine"))

    def busy(r: Run, sets: Path, state: Path) -> None:
        (sets / ".lock").write_text("mine")
        r.lock = subprocess.Popen(["flock", str(sets / ".lock"), "sleep", "20"])
        while subprocess.run(["flock", "-n", str(sets / ".lock"), "true"]).returncode == 0:
            pass

    expect("the one before still runs", lambda r: (r.lock.kill(), r.code != 0 and r.state["at"].startswith("2026-01-01") and "still runs" in r.said)[1], busy)
    down = DOCKER.replace('all=" $* "\n', 'all=" $* "\ncase $all in *" exec "*" api "*) exit 1;; esac\n')
    expect("the API does not run", failed, docker=down)
    gone = DOCKER.replace('all=" $* "\n', 'all=" $* "\nexit 1\n')
    expect("nothing runs", lambda r: r.code != 0 and r.state["at"].startswith("2026-01-01") and "ECHOES MAY NOT KNOW" in r.said, docker=gone)
    full = DOCKER.replace('exec "$' + '{args[@]}"', 'ulimit -f 0; trap "" XFSZ; exec "$' + '{args[@]}"')
    expect("a failure that cannot be written down", lambda r: r.code != 0 and r.state is None, lambda r, sets, state: (r.dir / "pass").unlink(), docker=full)
    for name, more in (("copy", "ECHOES_BACKUP_COPY='exit 7'\n"), ("check", "ECHOES_BACKUP_CHECK='echo wrong'\n")):
        expect(f"a failed {name} that cannot be written down", lambda r: r.code != 0 and r.state is None and "THE COPY" in r.said and r.kept and len(r.new) == 1, more=more, docker=full)
    expect("old ones not in order, and that cannot be written down", lambda r: r.code != 0 and r.state is None and "ARE NOT IN ORDER" in r.said and r.kept and len(r.new) == 1, foreign, docker=full)
    expect("a success that cannot be written down", lambda r: r.code != 0 and r.state["at"].startswith("2026-01-01") and "ECHOES MAY NOT KNOW" in r.said, docker=full)
    run = Run("", "")
    run.code, run.said = 0, ""
    return run, wrong


def bundle(at: str, kind: str):
    images = r'''#!/bin/bash
case " $* " in
  *" --images "*) sed -n 's/^ *image: *//p' "$(echo "$*" | sed 's/.* -f \([^ ]*compose.yaml\) .*/\1/')" | sed 's/^"\(.*\)"$/\1/';;
  *" save "*) while [ "$1" != -o ]; do shift; done; echo "$*" > "$2";;
esac
'''
    run = Run(at, kind, images)
    root = run.tree("deploy", "docs", ".env.example", "README.md")
    (root / "compose.yaml").write_text("services:\n  a:\n    image: echoes-api:local\n  pii:\n    image: echoes-pii:local\n  b:\n    image: postgres:18@sha256:" + "a" * 64 + "\n")
    out = run.dir / "out.tar"
    mine = [run.dir / "out.tar.unfinished", run.dir / "out.tar.new"]
    for f in mine:
        f.write_text("mine")
    run.start(str(root / "deploy/offline-bundle.sh"), str(out))
    wrong = [f"{f.name} is gone" for f in mine if not f.exists()]
    if out.exists():
        target = run.dir / "target"
        target.mkdir()
        fine = subprocess.run(f"tar -C {target} -xf {out} && cd {target}/echoes && sha256sum -c --quiet SHA256SUMS && test -s images.tar && grep -q echoes-pii:local images.tar && ! grep -q @sha256 compose.yaml && test -s docs/CONTRACT.md && test -x deploy/init.sh",
                              shell=True, capture_output=True).returncode == 0
        if not fine:
            wrong.append("there is a bundle, and it is not whole")
    elif run.code == 0:
        wrong.append("it says that it is done, and there is none")
    return run, wrong


def init(at: str, kind: str):
    run = Run(at, kind)
    root = run.tree("deploy", ".env.example")
    command, began = (str(root / "deploy/init.sh"), "case.example"), time.time() - 1
    run.start(*command, ECHOES_HTTPS_PORT="18443")
    first, said, secrets = run.code, run.said, root / "secrets"
    beside = [str(p) for p in (Path("/secrets"), Path("/audit-heads"), Path("/.env")) if p.exists() and p.stat().st_mtime > began]
    names = """db_admin_password db_owner_password db_app_password worker_secret pii_secret metrics_token oidc_client_secret authentik_db_password
        authentik_admin_password grafana_admin_password authentik_secret_key setup_token master_key database_url database_owner_url""".split()
    lengths = {"master_key": (44, 45), "setup_token": (24,), "authentik_secret_key": (80,)}

    def look(when: str) -> list[str]:
        bad = []
        for name in names:
            value = (secrets / name).read_text() if (secrets / name).exists() else ""
            fits = value.endswith("/echoes") and "app:@" not in value and "owner:@" not in value if name.startswith("database") else len(value) in lengths.get(name, (48,))
            if not fits and (value or when != "cut off"):
                bad.append(f"{when}: {name} is {value!r}")
        env = root / ".env"
        if (env.exists() or when != "cut off") and (not env.exists() or len(env.read_text().splitlines()) != len((HERE / ".env.example").read_text().splitlines()) or any(f"{line}\n" not in env.read_text() for line in ("ECHOES_HOST=case.example", "ECHOES_PUBLIC_URL=https://case.example:18443", "ECHOES_HTTPS_PORT=18443"))):
            bad.append(f"{when}: .env is not whole")
        return bad

    wrong = look("done" if first == 0 else "cut off") + [f"it wrote into {p}" for p in beside]
    key = (secrets / "master_key").read_text() if (secrets / "master_key").exists() else None
    run.start(*command, at="", ECHOES_HTTPS_PORT="18443")
    if run.code != 0:
        wrong.append(f"it does not go on: {run.said}")
    wrong += look("second time")
    if key is not None and key != (secrets / "master_key").read_text():
        wrong.append("there is another master key")
    run.code, run.said = first, said
    return run, wrong


SERVERS: list[str] = []
FREE: "queue.Queue[str]" = queue.Queue()
SCHEMA = """create table settings (key text primary key, value jsonb); create table users (id int); create table _sqlx_migrations (version bigint, description text);
insert into _sqlx_migrations values (1, 'schema'); create table blobs (id uuid, size bigint, deleted_at timestamptz); create table backup_holds (id uuid);"""


# What sqlx makes before the first migration.
NEW = """create table _sqlx_migrations (version bigint primary key, description text not null, installed_on timestamptz not null default now(), success boolean not null, checksum bytea not null,
execution_time bigint not null); insert into _sqlx_migrations values (1, 'schema', now(), true, '', 0);"""


def psql(server: str, db: str, sql: str) -> str:
    return subprocess.run(["docker", "exec", "-i", "-u", "postgres", server, "psql", "-v", "ON_ERROR_STOP=1", "-qd", db, "-At"], input=sql, capture_output=True, text=True, check=True).stdout.strip()


def servers(count: int) -> None:
    for n in range(count):
        name = f"echoes-faults-{os.getpid()}-{n}"
        subprocess.run(["docker", "run", "-d", "--rm", "--name", name, "-e", "POSTGRES_PASSWORD=x", "--network", "none", "postgres:18.7-alpine", "-c", "fsync=off"], check=True, capture_output=True)
        SERVERS.append(name)
    for name in SERVERS:
        for _ in range(60):
            # Over TCP, because the server that only sets things up does not listen there.
            if subprocess.run(["docker", "exec", name, "pg_isready", "-qh", "127.0.0.1"]).returncode == 0:
                break
            time.sleep(1)
        psql(name, "postgres", "create role echoes_owner; create role echoes_app; create role authentik;")
        psql(name, "postgres", "create database seed owner echoes_owner;")
        psql(name, "seed", "set role echoes_owner; " + NEW + "".join(f.read_text() + "\n" for f in sorted((HERE / "migrations").glob("*.sql"))) + "insert into settings values ('mine', '7');")
        FREE.put(name)


def restore(at: str, kind: str, change=lambda source: None, more: str = "", sso: str = "", late: str = ""):
    """A whole restore, with single sign-on, into real databases. Only the containers of Echoes are stand-ins."""
    server = FREE.get()
    try:
        return restore_on(server, at, kind, change, more, sso, late)
    finally:
        FREE.put(server)


# A new Authentik, as it fills its database by itself. "id" 7 is there to know it again.
UNUSED = """set role authentik; create table person (id int); insert into person values (7); create table authentik_core_user (username text not null, type text not null);
    insert into authentik_core_user values ('AnonymousUser', 'internal'), ('akadmin', 'internal'), ('ak-outpost-0a1b', 'internal_service_account');"""


def restore_on(server: str, at: str, kind: str, change, more: str, sso: str, late: str):
    docker = shutil.which("docker")
    run = Run(at, kind, r'''#!/bin/bash
all=" $* "; echo "$*" >> "$FAULTS/log"
case $all in
  *" stop api worker "*) echo stop >> "$FAULTS/events"; exit;;
  *" up "*" postgres "*) exit;;
  *" up "*) echo start >> "$FAULTS/events"; exit;;
  *" stop "*) [ -z "$LATE" ] || @DOCKER@ exec -u postgres @SERVER@ psql -v ON_ERROR_STOP=1 -qd authentik -c "$LATE"; exit;;
  *" verify-audit "*) [ "$(@DOCKER@ exec -u postgres @SERVER@ psql -qd echoes -Atc 'select id from users')" = 42 ] && echo check >> "$FAULTS/events"; exit;;
esac
while [ $# -gt 0 ] && [ "$1" != api ] && [ "$1" != postgres ]; do shift; done
service=$1; shift
if [ "$service" = postgres ]; then [ "$1" != postgres ] || shift; exec @DOCKER@ exec -i -u postgres @SERVER@ "$@"; fi
[ "$1" != -c ] || set -- sh "$@"
args=(); for a in "$@"; do case $a in /data) a=$DATA;; /heads) a=$HEADS;; esac; args+=("$a"); done; exec "${args[@]}"
'''.replace("@DOCKER@", docker).replace("@SERVER@", server))
    root, data, heads, source = run.tree("deploy"), run.dir / "data", run.dir / "heads", run.dir / "backup"
    for d in (data, heads, source, root / "secrets", run.dir / "old/blobs" / BLOB[:2]):
        d.mkdir(parents=True)
    for db in psql(server, "postgres", "select datname from pg_database where datname not in ('postgres', 'template0', 'template1', 'seed')").splitlines():
        psql(server, "postgres", f'drop database "{db}" with (force)')
    psql(server, "postgres", "create database old owner echoes_owner;")
    psql(server, "old", f"set role echoes_owner; {SCHEMA} insert into users values (42); insert into settings values ('setup_done', 'true'), ('signing_key', '{{\"fingerprint\": \"new\"}}'); insert into blobs values ('{BLOB}', 100, null);")
    dump = lambda db: subprocess.run(["docker", "exec", "-u", "postgres", server, "pg_dump", "-Fc", db], capture_output=True, check=True).stdout
    (run.dir / "old/blobs" / BLOB[:2] / BLOB).write_bytes(bytes(128))
    (run.dir / "old/last_backup.json").write_text('{"at":"2026-01-01T00:00:00Z","ok":true,"bytes":1,"copied":true}')
    parts = {"database.gpg": dump("old"), "files.gpg": subprocess.run(["tar", "-C", run.dir / "old", "-cf", "-", "."], capture_output=True, check=True).stdout, "sso-secret.gpg": b"key of then"}
    psql(server, "postgres", "drop database old; create database old owner authentik;")
    psql(server, "old", "set role authentik; create table person (id int); insert into person values (42);")
    parts["sso-database.gpg"] = dump("old")
    psql(server, "postgres", "drop database old; create database authentik owner authentik;")
    psql(server, "postgres", "create database echoes owner echoes_owner template seed;")
    psql(server, "echoes", more)
    psql(server, "authentik", UNUSED + sso)
    (run.dir / "pass").write_text("words\n")
    home = run.dir / "gpg"
    home.mkdir(mode=0o700)
    for name, content in parts.items():
        subprocess.run(["gpg", "--homedir", home, "-q", "--batch", "--pinentry-mode", "loopback", "--passphrase-file", run.dir / "pass", "--symmetric", "-o", source / name], input=content, check=True, capture_output=True)
    (source / "SHA256SUMS").write_text(manifest(source))
    change(source)
    (root / "secrets/authentik_secret_key").write_text("key of now")
    (heads / "heads-2026-01-01.json").write_text('{"key_fingerprint": "other"}')
    (run.dir / "events").write_text("")
    command = (str(root / "deploy/restore.sh"), str(source), str(run.dir / "pass"))
    env = {"DATA": str(data), "HEADS": str(heads), "LATE": late}

    def look(success: bool, said: str, known: bool) -> list[str]:
        bad, events = [], (run.dir / "events").read_text().split()
        names = psql(server, "postgres", "select datname from pg_database where datname not in ('postgres', 'template0', 'template1', 'seed')").splitlines()
        of = lambda name, sql: psql(server, name, sql) if name in names else None
        new = of("echoes", "select count(*) from users where id::text = '42'") == "1"
        kept = [n for n in names if n.startswith("echoes") and "restore" not in n and of(n, "select count(*) from settings where key = 'mine'") == "1"]
        people = [n for n in names if n.startswith("authentik") and of(n, "select id from person") == "7"]
        keys = [f.read_text() for f in (root / "secrets").iterdir()]
        if len(kept) != 1 or len(people) != 1 or "key of now" not in keys or not list(heads.rglob("heads-2026-01-01.json")):
            bad.append(f"something from before is gone: {names} {keys}")
        if success:
            fine = (new and of("authentik", "select id from person") == "42" and (root / "secrets/authentik_secret_key").read_text() == "key of then"
                    and (data / "blobs" / BLOB[:2] / BLOB).stat().st_size == 128 and not (data / "last_backup.json").exists() and events[-2:] in (["start", "check"], ["check", "start"])
                    and "check" in events and not (heads / "heads-2026-01-01.json").exists()
                    and psql(server, "postgres", "select count(*) from pg_database where shobj_description(oid, 'pg_database') like 'echoes-restore%'") == "0")
            if not fine:
                bad.append(f"it says that all is well: {names} {events}")
            if [n for n in names if "restore" in n]:
                bad.append(f"left behind: {names}")
        elif known:
            lines = {"RESTORE NOT STARTED": not new and "stop" not in events, "RESTORE NOT FINISHED": not new, "THE DATA IS IN PLACE": new,
                     "ECHOES IS RESTORED AND CHECKED": new and "check" in events, "IT IS NOT KNOWN WHETHER": True}
            stops = [e for e in events if e != "check"]
            for text, so in {"Nothing was stopped": "stop" not in events, "Echoes is stopped. ": stops[-1:] == ["stop"], "and Echoes is stopped": stops[-1:] == ["stop"]}.items():
                if text in said and not so:
                    bad.append(f"it says '{text}', and that is not so: {events}")
            told = [k for k in lines if k in said]
            if len(told) != 1 or not lines[told[0]]:
                bad.append(f"what it says is not so: {told} new={new} {events}")
        return bad

    run.start(*command, **env)
    first, said = run.code, run.said
    wrong = look(first == 0, said, kind != "kill")
    if first:
        # What was going on in the server when everything was cut off ends by itself.
        run.start(*command, at="", **env)
        if run.code and "already in use" in run.said and not look(True, "", True):
            pass  # It was cut off after the very last step.
        elif run.code:
            wrong.append(f"the same command does not go on: {run.said[-600:]}")
        else:
            wrong += look(True, run.said, True)
    run.code, run.said = first, said
    return run, wrong


def sets(*_):
    """Which backups restore.sh takes, and that it says what is in them."""
    wrong = []

    def drop_sso(source: Path) -> None:
        (source / "sso-database.gpg").unlink()
        (source / "sso-secret.gpg").unlink()

    def write(how):
        return lambda source: (source / "SHA256SUMS").write_text(how(source))

    lines = lambda source, version: manifest(source, version).splitlines(True)
    refused = {
        "cut off after two sums": write(lambda f: "".join(lines(f, 2)[:3])), "an old one cut off after two sums": write(lambda f: "".join(lines(f, 1)[:2])),
        "without one line": write(lambda f: "".join(x for x in lines(f, 2) if "sso-database" not in x)), "an old one without one line": write(lambda f: "".join(x for x in lines(f, 1) if "sso-database" not in x)),
        "without the first line": write(lambda f: "".join(lines(f, 2)[1:])), "without the last line": write(lambda f: "".join(lines(f, 2)[:-1])),
        "without one file of single sign-on": lambda f: (f / "sso-secret.gpg").unlink(), "without both of them": drop_sso,
        "an old one without one of them": lambda f: (write(lambda f: manifest(f, 1))(f), (f / "sso-database.gpg").unlink()),
    }
    taken = {
        "an old one": (write(lambda f: manifest(f, 1)), "the accounts and the key of single sign-on", True),
        "an old one without single sign-on": (lambda f: (drop_sso(f), write(lambda f: manifest(f, 1))(f)), "nothing of single sign-on", True),
        "one without single sign-on": (lambda f: (drop_sso(f), write(lambda f: manifest(f, 2))(f)), "nothing of single sign-on", False),
    }
    for name, change in refused.items():
        run, _ = restore("", "", change)
        if run.code == 0 or "RESTORE NOT STARTED" not in run.said or (run.dir / "events").read_text():
            wrong.append(f"{name}: {run.said}")
        shutil.rmtree(run.dir)
    # What stands in the way in the database. Not a list of what is known: these are only examples.
    for sql, says in (
        ("create collation x from \"C\"", "holds collation public.x"), ("create text search configuration x (copy = english)", "holds text search configuration public.x"),
        ("create extension pg_trgm", "holds extension pg_trgm"), ("create schema x", "holds schema x"), ("create domain x as int", "holds type public.x"), ("create type x as enum ('a')", "holds type public.x"),
        ("create function pg_catalog.x() returns int language sql as 'select 1'", "holds function pg_catalog.x()"), ("create view x as select 1 as n", "holds column public.x.n"),
        ("create cast (int as inet) with inout", "holds cast"), ("create publication x", "holds publication x"), ("create operator === (leftarg = int, rightarg = int, function = int4eq)", "holds operator"),
        ("create statistics x on id, created_at from users", "holds statistics object"), ("select lo_from_bytea(4711, 'x')", "holds large object 4711"), ("alter table users add column x int", "holds column public.users.x"),
        ("create index x on users (id)", "holds index public.x"), ("alter table users owner to postgres", "holds table public.users"), ("alter default privileges grant select on tables to echoes_app", "holds default acl"),
        ("set role echoes_owner; create function x() returns int language sql as 'select 1'", "holds function public.x()"), ("drop view model_call_log", "lacks "),
        ("insert into departments (id, name, wrapped_dek, settings) values (gen_random_uuid(), 'x', '', '{}')", "departments in the database echoes already holds data"),
    ):
        run, _ = restore("", "", more=sql)
        if run.code == 0 or "RESTORE NOT STARTED" not in run.said or says not in run.said or (run.dir / "events").read_text():
            wrong.append(f"{sql}: {run.said}")
        shutil.rmtree(run.dir)
    # The same in the database of single sign-on: people whom somebody entered, and what is no Authentik.
    entered = lambda name, kind: f"insert into authentik_core_user values ('{name}', '{kind}');"
    for sql, says in ((entered("alice", "internal"), "already in use here"), (entered("bob", "external"), "already in use here"), (entered("ak-outpost-mine", "service_account"), "already in use here"),
                      ("drop table authentik_core_user;", "Authentik did not make"), ("alter table authentik_core_user drop column type;", "gave no answer"), ("reset role; alter database authentik owner to postgres;", "does not belong")):
        run, _ = restore("", "", sso=sql)
        if run.code == 0 or "RESTORE NOT STARTED" not in run.said or says not in run.said or (run.dir / "events").read_text():
            wrong.append(f"{sql}: {run.said}")
        shutil.rmtree(run.dir)
    run, then = restore("", "", late=entered("alice", "internal"))
    if run.code == 0 or "RESTORE NOT FINISHED" not in run.said or "already in use here" not in run.said or len(then) != 1 or "does not go on" not in then[0] or "already in use here" not in then[0]:
        wrong.append(f"somebody is entered while it loads: {then} {run.said}")
    shutil.rmtree(run.dir)
    for name, (change, holds, old) in taken.items():
        run, _ = restore("", "", change)
        if run.code or holds not in run.said or ("Version 0.1.0" in run.said) is not old or run.said.index(holds) > run.said.index("Restore finished"):
            wrong.append(f"{name}: {run.said}")
        shutil.rmtree(run.dir)
    run = Run("", "")
    run.code, run.said = 0, ""
    return run, wrong


def main() -> int:
    args = sys.argv[1:]
    only = args.pop(args.index("--only") + 1).split(":", 1) if "--only" in args else None
    chosen = [a for a in args if a != "--only"] or ["cases", "daily", "mixed", "bundle", "init"]
    if only and (len(only) != 2 or only[0] not in KINDS or not only[1]):
        print(f"--only KIND:TEXT, where KIND is one of {', '.join(KINDS)}")
        return 2
    failed = 0
    if "restore" in chosen:
        atexit.register(lambda: subprocess.run(["docker", "stop", "-t", "1", *SERVERS], capture_output=True))
        servers(6)
        chosen.insert(chosen.index("restore"), "sets")
    for name in chosen:
        test = {"restore": restore, "sets": sets, "cases": cases, "daily": daily, "mixed": mixed, "bundle": bundle, "init": init}[name]
        plain, wrong = test("", "")
        if (plain.code != 0) != (name == "mixed") or wrong:
            print(f"{name}: not as it should be, without any fault:", *wrong, plain.said, sep="\n")
            failed += 1
            continue
        shutil.rmtree(plain.dir)
        if name in ("cases", "sets"):
            print(f"{name}: as they should be")
            continue
        jobs = [(call, kind) for kind in KINDS for call in plain.calls]
        if only:
            # One that no run has is tried as well, and then it is one that was not reached.
            jobs = [(call, only[0]) for call in plain.calls if only[1] in call] or [(only[1], only[0])]

        def one(job):
            run, wrong = test(*job)
            result = (job, run.hit, run.code, wrong, run.said)
            shutil.rmtree(run.dir, ignore_errors=True)
            return result

        with ThreadPoolExecutor(max_workers=6) as pool:
            for (call, kind), hit, code, wrong, said in pool.map(one, jobs):
                if only:
                    print(call, code, said, sep="\n")
                if not hit:
                    wrong = ["this call was not reached"]
                if wrong:
                    failed += 1
                    print(f"{name} {kind}:{call[:200]} (exit {code}): {'; '.join(wrong)}")
        print(f"{name}: {len(jobs)} faults tried")
    print("FAULTS FOUND" if failed else "FAULTS PASSED")
    return bool(failed)


sys.exit(main())
