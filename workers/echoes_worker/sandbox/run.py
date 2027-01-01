"""Parent side: start a limited process, watch it, and kill it on timeout or cancellation."""

from __future__ import annotations

import contextlib
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable
from pathlib import Path
from typing import IO

from ..errors import JobError
from ..log import log
from .made import create_made, read_made

MB = 1024 * 1024
USE = {"landlock": True}  # switched off by the start-up check when this kernel's Landlock breaks our tools
confined = False  # the start-up check found that a parser really cannot read outside its job folder
TOO_COMPLEX = "The file is too large or too complex to process safely."


def _env(workdir: Path) -> dict[str, str]:
    # Nothing is inherited, so the worker secret never reaches a parser.
    return {
        "PATH": "/usr/local/bin:/usr/bin:/bin",
        "HOME": str(workdir),
        "TMPDIR": str(workdir),
        "XDG_CACHE_HOME": str(workdir),
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "OPENBLAS_NUM_THREADS": "1",
        "PYTHONDONTWRITEBYTECODE": "1",
    }


def _spawn(
    argv: list[str],
    *,
    workdir: Path,
    timeout: float,
    memory: int,
    file_size: int,
    check: Callable[[], None],
    stdin: Path | None = None,
    stdout: Path | None = None,
    complaints: list[int] | None = None,
    max_stdout: int = 32 * MB,
) -> tuple[int, bytes]:
    spec = json.dumps(
        {
            "memory": memory,
            "cpu_s": int(timeout * 4) + 5,
            "file_size": file_size,
            "workdir": str(workdir.resolve()),
            "landlock": USE["landlock"],
        }
    )
    command = [sys.executable, "-I", "-m", "echoes_worker.sandbox.child", spec, *argv]
    with contextlib.ExitStack() as stack:
        source = stack.enter_context(open(stdin, "rb")) if stdin else subprocess.DEVNULL
        sink = stack.enter_context(create_made(stdout, workdir) if stdout else tempfile.TemporaryFile(dir=workdir))  # noqa: SIM115
        process = subprocess.Popen(
            command,
            stdin=source,
            stdout=sink,
            stderr=subprocess.DEVNULL if complaints is None else subprocess.PIPE,
            env=_env(workdir),
            cwd=workdir,
            start_new_session=True,
        )
        counter = threading.Thread(target=_count_lines, args=(process.stderr, complaints), daemon=True)
        if complaints is not None:
            counter.start()
        deadline = time.monotonic() + timeout
        try:
            pause = 0.01
            while process.poll() is None:
                check()
                if time.monotonic() > deadline:
                    raise JobError("file_too_complex", TOO_COMPLEX)
                time.sleep(pause)
                pause = min(0.2, pause * 1.5)
        finally:
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            if complaints is not None:
                counter.join(timeout=10)
        if process.returncode == 97:
            raise JobError("sandbox_unavailable", "The processing sandbox could not be started on this server.")
        if stdout:
            return process.returncode, b""
        sink.seek(0)
        return process.returncode, sink.read(max_stdout)


def _count_lines(stream: IO[bytes], complaints: list[int]) -> None:
    """How many error lines a program wrote. The lines themselves can quote content, so they are thrown away."""
    count = 0
    with stream:
        while part := stream.read(65536):
            count += part.count(b"\n")
    complaints.append(count)


def _no_check() -> None:
    return None


def run_tool(
    argv: list[str],
    *,
    workdir: Path,
    timeout: float,
    check: Callable[[], None] = _no_check,
    memory: int = 1200 * MB,
    file_size: int = 8192 * MB,
    stdin: Path | None = None,
    stdout: Path | None = None,
    complaints: list[int] | None = None,
) -> tuple[int, bytes]:
    """Run an outside program such as ffmpeg. Returns its exit code and output. `complaints` gets its number of error lines."""
    return _spawn(
        ["exec", *argv],
        workdir=workdir,
        timeout=timeout,
        memory=memory,
        file_size=file_size,
        check=check,
        stdin=stdin,
        stdout=stdout,
        complaints=complaints,
    )


def run_op(
    op: str,
    *,
    workdir: Path,
    timeout: float = 120,
    memory: int = 1400 * MB,
    file_size: int = 1024 * MB,
    check: Callable[[], None] = _no_check,
    **args: object,
):
    """Run one of our own functions, named "module.function", and return its result."""
    fd, request = tempfile.mkstemp(prefix="op-", suffix=".json", dir=workdir)
    response = Path(request + ".out")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump({"op": op, "args": args}, fh, ensure_ascii=False)
        code, _ = _spawn(
            ["op", str(Path(request).resolve()), str(response.resolve())],
            workdir=workdir,
            timeout=timeout,
            memory=memory,
            file_size=file_size,
            check=check,
        )
        try:
            out = json.loads(read_made(response, workdir, 1024 * MB)) if response.is_symlink() or response.exists() else None
        except ValueError:
            out = None
        if not isinstance(out, dict):
            log("warn", "sandbox.died", op=op, exit_code=code)
            raise JobError("file_too_complex", TOO_COMPLEX)
    finally:
        Path(request).unlink(missing_ok=True)
        response.unlink(missing_ok=True)
    if "ok" in out:
        return out["ok"]
    if "error" in out:
        raise JobError(**out["error"])
    if "limit" in out:
        log("warn", "sandbox.limit", op=op, limit=out["limit"])
        raise JobError("file_too_complex", TOO_COMPLEX)
    log("error", "sandbox.crash", op=op, **out["crash"])
    raise JobError("processing_failed", "The file could not be read. It may be damaged or in an unusual format.")
