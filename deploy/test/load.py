"""Many files, several workers, and mishaps, in the copy that load.sh starts.

1. echoes-import sends a folder of 1,000 small files. It is interrupted twice, and the API is killed once while it sends.
2. Four workers read them. Soon after they begin, another department adds one file: it has to start next.
3. The same mixed files (recordings and documents) with 1, 2 and 4 workers, first undisturbed, then with a worker killed and the API killed.

4. Four recordings of an hour at the same time, for the memory.

Behind the name: thousand, mixed or hours, to run only that.

After each run every file has to be there exactly once, read exactly once, and with the same text as in the first run.
"""
import concurrent.futures, hashlib, json, os, pathlib, random, signal, subprocess, sys, tempfile, threading, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
os.environ.update(SMOKE_SITE="https://localhost:21443", SMOKE_MAIL="http://127.0.0.1:21498", SMOKE_SECRETS=str(ROOT / "secrets-test/load"))
import docx  # noqa: E402
import httpx  # noqa: E402
from smoke import PASSWORD, SECRETS, SITE, Person, mail_count, mailed  # noqa: E402

COMPOSE = ["docker", "compose", "-p", "echoes-batch", "--env-file", "deploy/test/load.env", "-f", "compose.yaml",
           "-f", "deploy/test/compose.test.yaml", "-f", "deploy/test/compose.load.yaml"]  # fmt: skip
RECORDINGS, DOCUMENTS = 40, 80
GOOGLE_MS = 4000  # how long each answer of the stand-in takes


def dc(*args):
    done = subprocess.run([*COMPOSE, *args], cwd=ROOT, capture_output=True, text=True)
    assert done.returncode == 0, f"{args}: {done.stderr[-2000:]}"
    return done.stdout


def sql(query):
    out = dc("exec", "-T", "postgres", "psql", "-U", "postgres", "-d", "echoes", "-Atc", query).strip()
    return [line.split("|") for line in out.splitlines()]


def workers(number):
    dc("up", "-d", "--no-deps", "--no-build", "--wait", "--scale", f"worker={number}", "worker")


def containers(service):
    return dc("ps", "-q", service).split()


def kill(container, seconds=3):
    """As when the machine takes it away: no goodbye. It is started again as the restart policy would."""
    subprocess.run(["docker", "kill", "-s", "KILL", container], check=True, capture_output=True)
    time.sleep(seconds)
    subprocess.run(["docker", "start", container], check=True, capture_output=True)


class Memory:
    """The most memory that each service used, without what the kernel only keeps of files. The highest of its containers."""

    LOOK = "while awk '$1 == \"anon\" || $1 == \"shmem\" || $1 == \"slab\" { s += $2 } END { print s }' /sys/fs/cgroup/memory.stat; do sleep 0.3; done"

    def __enter__(self):
        self.most, self.over, self.open = {}, threading.Event(), []
        self.threads = [threading.Thread(target=self._look, args=(s, c), daemon=True) for s in ("api", "worker", "postgres") for c in containers(s)]
        for t in self.threads:
            t.start()
        return self

    def _look(self, service, container):
        while not self.over.is_set():
            p = subprocess.Popen(["docker", "exec", container, "sh", "-c", self.LOOK], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
            self.open.append(p)
            for line in p.stdout:
                self.most[service] = max(self.most.get(service, 0), int(line) / 2**20)
                if self.over.is_set():
                    break
            p.kill()
            self.over.wait(1)  # it was killed and comes back

    def __exit__(self, *_):
        self.over.set()
        for t in self.threads:
            t.join()

    def __str__(self):
        return ", ".join(f"{k} {v:.0f} MB" for k, v in sorted(self.most.items()))


class Site:
    def __init__(self, tmp):
        self.tmp = tmp
        root, since = Person("root@example.test"), mail_count()
        token = (SECRETS / "setup_token").read_text().strip()
        root.code(root("POST", "/setup", {"setup_token": token, "organisation": "Load test", "email": root.email, "display_name": "Root",
                                          "password": PASSWORD, "department": "Alpha", "department_admin": True}), since)
        self.root, self.alpha = root, root("GET", "/departments")["items"][0]["id"]
        root("PATCH", f"/departments/{self.alpha}", {"settings": {"daily_cost_cap_usd": 100000}})
        self.other, since = Person("beta@example.test"), mail_count()
        user = root("POST", "/users", {"email": self.other.email, "display_name": "Beta"})
        root("POST", f"/users/{user['id']}/invite", {})
        invite = mailed(self.other.email, r"#([A-Za-z0-9_\-=.]+)", since)
        since = mail_count()
        self.other.code(self.other("POST", "/auth/invite/accept", {"token": invite, "password": PASSWORD}), since)
        beta = root("POST", "/departments", {"name": "Beta"})["id"]
        root("POST", "/grants", {"user_id": user["id"], "scope": "department", "scope_id": beta, "role": "admin"})
        self.beta = self.other("POST", "/workspaces", {"department_id": beta, "name": "Beta", "kind": "case"})["id"]
        account = root("POST", "/service-accounts", {"name": "Import", "description": "load test"})["id"]
        root("POST", "/grants", {"user_id": account, "scope": "department", "scope_id": self.alpha, "role": "operator"})
        since = mail_count()
        ticket = root("POST", "/auth/step-up", {})["ticket"]
        step = {"ticket": ticket, "code": mailed(root.email, r"\b(\d{6})\b", since)}
        scopes = ["items:read", "items:write", "transcripts:read"]
        self.key = root("POST", f"/service-accounts/{account}/keys", {"name": "k", "expires_days": 2, "scopes": scopes, "step_up": step})["key"]
        self.ca = tmp / "ca.crt"
        self.ca.write_text(dc("exec", "-T", "proxy", "cat", "/data/caddy/pki/authorities/local/root.crt"))

    def case(self, name):
        return self.root("POST", "/workspaces", {"department_id": self.alpha, "name": name, "kind": "case"})["id"]

    def send(self, folder, case, state):
        argv = [sys.executable, ROOT / "tools/echoes-import", folder, "--server", SITE, "--workspace", case, "--classification", "internal",
                "--language", "ms", "--ca-file", self.ca, "--state", state]
        return subprocess.Popen(argv, env={**os.environ, "ECHOES_API_KEY": self.key}, stderr=subprocess.PIPE, text=True)

    def batch(self, case):
        return self.root("GET", f"/batches?workspace_id={case}")["items"][0]

    def single(self, n):
        data = f"One file of another department, number {n}. {random.random()}".encode()
        up = self.other("POST", "/uploads", {"workspace_id": self.beta, "filename": "one.txt", "size": len(data), "classification": "internal"})
        self.other("PUT", f"/uploads/{up['id']}/parts/0", content=data, headers={"content-type": "application/octet-stream", "x-part-sha256": hashlib.sha256(data).hexdigest()})
        item = self.other("POST", f"/uploads/{up['id']}/complete", {})["item_id"]
        self.there = sql("SELECT clock_timestamp()")[0][0]  # a worker that asked before this may not have seen it yet
        return item

    def finished(self, case, seconds=3600):
        end = time.time() + seconds
        while time.time() < end:
            try:
                if (b := self.batch(case))["finished_at"]:
                    return b
            except (httpx.HTTPError, SystemExit):
                pass  # the API was just killed
            time.sleep(2)
        raise SystemExit(f"not finished: {b}")

    def check(self, case, folder, single):
        """Every file once, read once; the one of the other department went before what waited. Returns what was read, by file."""
        want = {hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.rglob("*") if p.is_file()}
        got = sql(f"SELECT i.sha256, i.id FROM batch_files f JOIN batches b ON b.id = f.batch_id JOIN items i ON i.id = f.item_id WHERE b.workspace_id = '{case}' AND i.generation = 1 AND i.status = 'needs_review'")
        assert {s for s, _ in got} == want and len(got) == len(want), f"{len(got)} of {len(want)}"
        assert sql(f"SELECT count(*) FROM items WHERE workspace_id = '{case}'") == [[str(len(want))]]
        jobs = f"FROM jobs j JOIN items i ON i.id = j.item_id WHERE i.workspace_id = '{case}' AND j.kind LIKE 'ingest%'"
        assert sql(f"SELECT count(*), count(DISTINCT j.item_id), count(*) FILTER (WHERE j.status = 'done') {jobs}") == [[str(len(want))] * 3]
        before = sql(f"SELECT count(*) {jobs} AND j.started_at > '{self.there}' AND j.started_at < (SELECT started_at FROM jobs WHERE item_id = '{single}')")
        assert before == [["0"]], f"{before} files of the batch began before the single one"
        waited = float(sql(f"SELECT extract(epoch FROM started_at - run_after) FROM jobs WHERE item_id = '{single}'")[0][0])

        key = httpx.Client(base_url=SITE + "/api/v1", headers={"authorization": f"Bearer {self.key}"}, verify=False, timeout=60)

        def read(row):
            while (r := key.get(f"/items/{row[1]}/segments")).status_code == 429:
                time.sleep(float(r.headers.get("retry-after", 5)))
            assert r.status_code == 200, r.text
            return row[0], [(s["text"], s["start_ms"], s["language"]) for s in r.json()["items"]]

        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            texts = dict(pool.map(read, got))
        assert all(texts.values()), "a file without text"
        return texts, waited

    def seconds(self, case):
        jobs = f"FROM jobs j JOIN items i ON i.id = j.item_id WHERE i.workspace_id = '{case}'"
        return float(sql(f"SELECT extract(epoch FROM max(j.finished_at) - min(j.started_at)) {jobs}")[0][0])


def mixed(folder):
    folder.mkdir()
    dice = random.Random(1)
    words = "bulan Mac invois akaun syarikat bayar surat pengarah mesyuarat dokumen Isnin pejabat wang bank tandatangan".split()
    text = lambda count: " ".join(dice.choice(words) for _ in range(count))
    for n in range(RECORDINGS):
        wav = folder / f"{n}.wav"
        subprocess.run(["espeak-ng", "-v", "ms", "-w", wav, f"Rakaman {n}. {text(dice.randrange(60, 260))}"], check=True)
        if n % 2:
            subprocess.run(["ffmpeg", "-loglevel", "error", "-i", wav, folder / f"{n}.mp3"], check=True)
            wav.unlink()
    for n in range(DOCUMENTS):
        if n % 2:
            (folder / f"{n}.txt").write_text(f"Nota {n}. {text(400)}")
        else:
            d = docx.Document()
            for _ in range(30):
                d.add_paragraph(f"Surat {n}. {text(60)}")
            d.save(folder / f"{n}.docx")


def thousand(site, tmp):
    folder = tmp / "small"
    folder.mkdir()
    for n in range(1000):
        (folder / f"box{n % 10}").mkdir(exist_ok=True)
        (folder / f"box{n % 10}" / f"{n}.txt").write_text(f"Nota kecil nombor {n}. Saya bayar invois itu pada bulan Mac.")
    case, state = site.case("Thousand"), tmp / "thousand.json"
    began = time.time()
    arrived = lambda: int(sql(f"SELECT count(*) FROM items WHERE workspace_id = '{case}'")[0][0])
    for stop, at in ((signal.SIGKILL, 250), (signal.SIGINT, 550)):
        p = site.send(folder, case, state)
        while arrived() < at:
            assert p.poll() is None, p.stderr.read()
            time.sleep(0.3)
        p.send_signal(stop)
        p.communicate()
        print(f"  interrupted with {arrived()} files there")
    p = site.send(folder, case, state)
    while arrived() < 750:
        assert p.poll() is None, p.stderr.read()
        time.sleep(0.3)
    kill(containers("api")[0])
    said = p.communicate()[1]
    assert p.returncode == 0, said
    b = site.batch(case)
    print(f"  1,000 files sent in {time.time() - began:.0f} s, interrupted twice, with the API killed once; missing {b['counts']['missing']}")
    workers(4)
    with Memory() as memory:
        time.sleep(2)
        one = site.single("thousand")
        site.finished(case)
    _, waited = site.check(case, folder, one)
    print(f"  read by 4 workers in {site.seconds(case):.0f} s; the file of another department waited {waited:.1f} s; {memory}")


def run(site, tmp, folder, number, disturbed, expected):
    workers(0)
    case = site.case(f"{number} {disturbed}")
    p = site.send(folder, case, tmp / f"{case}.json")
    said = p.communicate()[1]
    assert p.returncode == 0, said
    while (b := site.batch(case))["counts"]["received"] < b["files"]:
        time.sleep(1)
    workers(number)
    with Memory() as memory:
        time.sleep(3)
        one = site.single(case)
        if disturbed:
            done = lambda: sum(site.batch(case)["counts"][s] for s in ("ready", "failed"))
            while done() < b["files"] * 0.3:
                time.sleep(1)
            kill(containers("worker")[0])
            while done() < b["files"] * 0.6:
                time.sleep(1)
            kill(containers("api")[0])
        site.finished(case)
    texts, waited = site.check(case, folder, one)
    assert expected is None or texts == expected, [k for k in texts if texts[k] != expected.get(k)]
    again = sql(f"SELECT coalesce(sum(attempt - 1), 0) FROM jobs j JOIN items i ON i.id = j.item_id WHERE i.workspace_id = '{case}'")[0][0]
    how = "a worker and the API killed" if disturbed else "undisturbed"
    print(f"  {number} workers, {how}: {site.seconds(case):.0f} s, {again} files begun again, the single file waited {waited:.1f} s; {memory}")
    return texts


def hours(site, tmp):
    """Recordings of an hour, one for each worker: what the memory has to be enough for."""
    folder = tmp / "hours"
    folder.mkdir()
    for n in range(4):
        subprocess.run(["espeak-ng", "-v", "ms", "-w", tmp / "part.wav", f"Rakaman panjang {n}. " + "Saya bayar invois itu pada bulan Mac di pejabat syarikat. " * 20], check=True)
        subprocess.run(["ffmpeg", "-loglevel", "error", "-stream_loop", "-1", "-i", tmp / "part.wav", "-t", "3600", folder / f"{n}.mp3"], check=True)
    workers(0)
    case = site.case("Hours")
    said = (p := site.send(folder, case, tmp / "hours.json")).communicate()[1]
    assert p.returncode == 0, said
    workers(4)
    with Memory() as memory:
        b = site.finished(case)
    assert b["counts"]["ready"] == 4, b
    print(f"4 recordings of an hour, 4 workers: {site.seconds(case):.0f} s; {memory}")


def main():
    stages = sys.argv[1:] or ["thousand", "mixed", "hours"]
    with tempfile.TemporaryDirectory(prefix="echoes-load-") as name:
        tmp = pathlib.Path(name)
        site = Site(tmp)
        slow = {"fault": "slow", "times": 20000, "delay_ms": GOOGLE_MS}
        code = f"import urllib.request as u; u.urlopen(u.Request('http://127.0.0.1:8499/_stub/faults', {json.dumps(slow).encode()!r}, {{'content-type': 'application/json'}}))"
        dc("exec", "-T", "google-stub", "python", "-c", code)
        workers(0)
        if "thousand" in stages:
            print("A thousand small files")
            thousand(site, tmp)
        if "hours" in stages:
            hours(site, tmp)
        if "mixed" in stages:
            folder = tmp / "mixed"
            mixed(folder)
            print(f"{RECORDINGS} recordings and {DOCUMENTS} documents, Google answers after {GOOGLE_MS / 1000:.0f} s")
            texts = None
            for disturbed in (False, True):
                for number in (1, 2, 4):
                    texts = run(site, tmp, folder, number, disturbed, texts)


if __name__ == "__main__":
    main()
