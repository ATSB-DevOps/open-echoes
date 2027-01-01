"""The job loop: leases, cancellation, refusal, retries, shutdown, logs and cleaning up."""

from __future__ import annotations

import io
import json
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest
from conftest import Voice
from fake_api import SECRET, Reply

from echoes_worker import log, runner
from echoes_worker.config import Config
from echoes_worker.runner import Workspace

SEGMENTS = [{"id": f"id-{n}", "text": f"RAHSIA ayat nombor {n} dalam rekod"} for n in range(5)]
JOB = {"target_language": "en", "segments": SEGMENTS}


def media(api) -> dict:
    data = Voice().pause(0.4).sentence(0).wav()
    return {
        "item": api.item(data, "a.wav"),
        "source_blob_id": api.blob(data),
        "language_hints": [],
        "options": {"diarize": True},
    }


def test_nothing_to_do(worker):
    assert worker.once() is False


def test_policy_refusal_fails_the_job_at_once(api, run):
    def refuse(data, count):
        raise Reply(403, "policy_denied", "This item is classified above the level allowed for AI.")

    api.on["translate"] = refuse
    failure = run.fails("translate", JOB)
    assert failure == {
        "code": "policy_denied",
        "message": "This item is classified above the level allowed for AI.",
        "retryable": False,
    }
    assert len(api.purpose_calls("translate")) == 1


def test_policy_refusal_of_sound_is_not_repeated(api, run):
    def refuse(*_):
        raise Reply(403, "policy_denied", "AI is off for this department.")

    api.on_transcribe = refuse
    assert run.fails("ingest_media", media(api))["retryable"] is False
    assert len(api.heard) == 1


def test_busy_service_is_waited_for_as_long_as_it_asks(api, run):
    def busy(data, count):
        if count < 3:
            raise Reply(429, "rate_limited", "Too many requests.", {"Retry-After": "0.3"})
        return {"segments": [{"id": s["id"], "text": "ok " + s["text"]} for s in data["segments"]]}

    api.on["translate"] = busy
    began = time.monotonic()
    assert len(run("translate", JOB)["segments"]) == 5
    assert time.monotonic() - began >= 0.6


def test_waiting_has_an_end(api, run):
    def busy(data, count):
        raise Reply(503, "model_unavailable", "The model is not available.")

    api.on["translate"] = busy
    failure = run.fails("translate", JOB)
    assert failure["code"] == "model_unavailable" and failure["retryable"]
    assert len(api.purpose_calls("translate")) == 7


def test_unusable_model_output_is_tried_three_times(api, run):
    def broken(data, count):
        raise Reply(502, "model_output_invalid", "The model gave an unusable answer.")

    api.on["summary"] = broken
    failure = run.fails("summary", {"language": "en", "segments": SEGMENTS})
    assert failure["code"] == "model_output_invalid" and failure["retryable"]
    assert len(api.purpose_calls("summary")) == 3


def test_cancelling_stops_a_job_that_is_waiting_for_a_model(api, run):
    release = threading.Event()

    def slow(*_):
        api.cancelled = True
        release.wait(20)
        return None

    api.on_transcribe = slow
    began = time.monotonic()
    failure = run.fails("ingest_media", media(api))
    release.set()
    assert failure["code"] == "cancelled" and not failure["retryable"]
    assert time.monotonic() - began < 8


def test_cancelling_kills_a_running_program(api, tmp_path):
    from echoes_worker.errors import Cancelled
    from echoes_worker.sandbox import run_tool

    calls = []

    def check():
        calls.append(1)
        if len(calls) > 5:
            raise Cancelled

    began = time.monotonic()
    with pytest.raises(Cancelled):
        run_tool(["sleep", "77.7"], workdir=tmp_path, timeout=60, check=check)
    assert time.monotonic() - began < 5
    assert "sleep\x0077.7" not in "".join(
        p.read_text(errors="ignore") for p in Path("/proc").glob("[0-9]*/cmdline") if os.access(p, os.R_OK)
    )


def test_a_lost_lease_ends_the_job_without_a_word(api, worker):
    def lose(data, count):
        api.tokens.clear()
        raise Reply(410, "lease_lost")

    api.on["translate"] = lose
    api.job("translate", JOB)
    assert worker.once()
    assert api.results == {} and api.fails == {}


def test_shutdown_hands_the_job_back(api, worker):
    def slow(data, count):
        worker.stop()
        time.sleep(3)
        return {}

    api.on["translate"] = slow
    key = api.job("translate", JOB)
    assert worker.once()
    assert api.fails[key]["code"] == "worker_stopped" and api.fails[key]["retryable"]


def test_unknown_error_is_reported_without_content(api, run, monkeypatch):
    out = io.StringIO()
    monkeypatch.setitem(log._state, "stream", out)
    api.on["translate"] = lambda data, count: {"segments": 5}
    broken = {"target_language": "en", "segments": [{"id": "x", "text": "RAHSIA besar sekali"}, {"text": "RAHSIA tanpa id"}]}
    api.on["translate"] = lambda data, count: {"segments": [{"id": s["id"], "text": "RAHSIA"} for s in data["segments"]]}
    failure = run.fails("translate", broken)
    assert failure["code"] == "internal_error" and failure["retryable"]
    lines = [json.loads(x) for x in out.getvalue().splitlines()]
    assert {"job.started", "job.crashed", "job.ended"} <= {x["event"] for x in lines}
    assert "RAHSIA" not in out.getvalue()
    crash = next(x for x in lines if x["event"] == "job.crashed")
    assert crash["error_type"] == "KeyError" and crash["at"]


def test_logs_of_a_normal_job_hold_no_content(api, run, monkeypatch):
    out = io.StringIO()
    monkeypatch.setitem(log._state, "stream", out)
    run("translate", JOB)
    assert "RAHSIA" not in out.getvalue() and "job.ended" in out.getvalue()


def test_folders_of_a_crashed_worker_are_removed_but_not_those_in_use(tmp_path):
    crashed = Workspace(tmp_path)
    left = crashed.create()
    (left / "source").write_bytes(b"secret")
    os.close(crashed._locks.pop(left))  # what the kernel does when a process dies
    busy = Workspace(tmp_path)
    used = busy.create()
    assert Workspace(tmp_path).sweep() == 1
    assert not left.exists() and used.exists()
    busy.remove(used)


def test_workers_that_share_a_work_folder_never_remove_what_another_uses(tmp_path):
    from concurrent.futures import ThreadPoolExecutor

    def work(_: int) -> int:
        space, lost = Workspace(tmp_path), 0
        for _ in range(150):
            space.sweep()
            folder = space.create()
            lost += not folder.exists() or not folder.with_suffix(".lock").exists()
            space.remove(folder)
        return lost

    with ThreadPoolExecutor(8) as pool:
        assert sum(pool.map(work, range(8))) == 0
    assert not list((tmp_path / "jobs").iterdir())


def test_a_busy_worker_removes_what_others_left(api, worker, monkeypatch):
    monkeypatch.setattr(runner, "_SWEEP_S", 0.05)
    reading, go_on = threading.Event(), threading.Event()

    def slow(data, count):
        reading.set()
        assert go_on.wait(20)
        raise Reply(403, "policy_denied", "No.")

    api.on["translate"] = slow
    api.job("translate", JOB)
    loop = threading.Thread(target=worker.run)
    loop.start()
    try:
        assert reading.wait(20)
        work = worker.cfg.work_dir
        others = Workspace(work)
        used, left = others.create(), others.create()
        os.close(others._locks.pop(left))  # its worker was killed
        old = work / "alive-gone"
        old.touch()
        os.utime(old, (0, 0))
        until = time.monotonic() + 10
        while (left.exists() or old.exists()) and time.monotonic() < until:
            time.sleep(0.02)
        assert not left.exists() and not old.exists()
        assert used.exists() and worker.current.folder.exists()
        others.remove(used)
    finally:
        go_on.set()
        worker.stop()
        loop.join(20)
    assert not loop.is_alive()


def test_secret_file_and_wrong_kinds(tmp_path, monkeypatch):
    path = tmp_path / "secret"
    path.write_text("from-a-file\n")
    monkeypatch.setenv("ECHOES_WORKER_SECRET_FILE", str(path))
    monkeypatch.setenv("ECHOES_WORKER_KINDS", "export, report")
    cfg = Config.from_env()
    assert cfg.worker_secret == "from-a-file" and cfg.kinds == ("export", "report")
    assert "from-a-file" not in repr(cfg)
    monkeypatch.setenv("ECHOES_WORKER_KINDS", "exprot")
    with pytest.raises(SystemExit):
        Config.from_env()


def test_the_real_process_runs_a_job_and_stops_on_sigterm(api, tmp_path):
    key = api.job("translate", JOB)
    work = tmp_path / "work"
    env = {
        "PATH": os.environ["PATH"],
        "ECHOES_INTERNAL_URL": api.url,
        "ECHOES_WORKER_SECRET": SECRET,
        "ECHOES_WORK_DIR": str(work),
        "ECHOES_WORKER_ID": "second",
    }
    process = subprocess.Popen([sys.executable, "-m", "echoes_worker"], env=env, stderr=subprocess.PIPE, text=True)
    try:
        deadline = time.monotonic() + 60
        while key not in api.results and time.monotonic() < deadline:
            time.sleep(0.1)
        assert key in api.results
        assert time.time() - (work / "alive-second").stat().st_mtime < 10
        process.send_signal(signal.SIGTERM)
        _, err = process.communicate(timeout=20)
    finally:
        process.kill()
    assert process.returncode == 0
    assert api.goodbyes == ["second"]
    events = [json.loads(line)["event"] for line in err.splitlines()]
    assert "worker.checked" in events[:2] and events[-1] == "worker.stopped"
    assert SECRET not in err


def test_a_worker_stopped_after_the_api_is_not_missed(api, tmp_path):
    """An update takes the API away first. The next worker passes the goodbye on, but only of one that was stopped in order."""
    work = tmp_path / "work"

    def start(worker_id: str, url: str) -> subprocess.Popen:
        env = {
            "PATH": os.environ["PATH"],
            "ECHOES_INTERNAL_URL": url,
            "ECHOES_WORKER_SECRET": SECRET,
            "ECHOES_WORK_DIR": str(work),
            "ECHOES_WORKER_ID": worker_id,
        }
        return subprocess.Popen([sys.executable, "-m", "echoes_worker"], env=env, stderr=subprocess.PIPE, text=True)

    def until(process: subprocess.Popen, event: str) -> None:
        for line in process.stderr:
            if json.loads(line)["event"] == event:
                return
        raise AssertionError(event)

    for worker_id, end in ("stopped", signal.SIGTERM), ("killed", signal.SIGKILL):
        old = start(worker_id, "http://127.0.0.1:9")
        until(old, "claim.failed")
        old.send_signal(end)
        old.communicate(timeout=20)
    assert [note.name for note in work.glob("gone-*")] == ["gone-stopped"]
    (work / "gone-not an id").touch()
    (work / "gone-folder").mkdir()
    new = start("new", api.url)
    try:
        until(new, "goodbye.passed_on")
        new.send_signal(signal.SIGTERM)
        new.communicate(timeout=20)
    finally:
        new.kill()
    assert api.goodbyes == ["stopped", "new"]
    assert not (work / "gone-stopped").exists()
