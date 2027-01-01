"""Limits around programs and parsers that touch uploaded files."""

from __future__ import annotations

import sys

import pytest

from echoes_worker.errors import JobError
from echoes_worker.sandbox import run_tool

PY = [sys.executable, "-I", "-c"]


def test_no_network(tmp_path):
    code, _ = run_tool([*PY, "import socket; socket.socket(socket.AF_INET)"], workdir=tmp_path, timeout=20)
    assert code != 0
    code, _ = run_tool([*PY, "import socket; socket.socket(socket.AF_INET6)"], workdir=tmp_path, timeout=20)
    assert code != 0
    code, _ = run_tool([*PY, "print(1)"], workdir=tmp_path, timeout=20)
    assert code == 0


def test_no_secrets_in_the_environment(tmp_path, monkeypatch):
    monkeypatch.setenv("ECHOES_WORKER_SECRET", "hidden-value")
    code, out = run_tool([*PY, "import os; print(sorted(os.environ))"], workdir=tmp_path, timeout=20)
    assert code == 0 and b"ECHOES" not in out


def test_memory_file_size_and_time_have_limits(tmp_path):
    code, _ = run_tool([*PY, "x = bytearray(900_000_000)"], workdir=tmp_path, timeout=20, memory=400 * 1024 * 1024)
    assert code != 0
    with pytest.raises(JobError) as late:
        run_tool([*PY, "while True: pass"], workdir=tmp_path, timeout=1)
    assert late.value.code == "file_too_complex"
