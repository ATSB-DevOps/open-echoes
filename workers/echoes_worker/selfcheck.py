"""Start-up check: does the sandbox work here, and are ffmpeg and the fonts present?"""

from __future__ import annotations

from pathlib import Path

from .errors import JobError
from .log import log
from .sandbox import run as sandbox
from .sandbox import run_op, run_tool
from .sandbox.limits import landlock_abi

_NEEDED = {"Noto Sans", "Noto Serif", "Noto Sans Tamil", "Noto Serif Tamil", "Noto Sans CJK SC", "Noto Serif CJK SC"}


def _works(folder: Path) -> bool:
    try:
        code, _ = run_tool(["ffmpeg", "-hide_banner", "-loglevel", "error", "-version"], workdir=folder, timeout=60)
        run_op("render.ops.check", workdir=folder, timeout=120)
    except JobError:
        return False
    return code == 0


def _confined(folder: Path) -> bool:
    """Try what a parser must not be able to do: read a file of ours outside its job folder."""
    outside = folder.parent / f"{folder.name}.probe"
    outside.write_text("x", encoding="ascii")
    try:
        code, _ = run_tool(["cat", str(outside.resolve())], workdir=folder, timeout=30)
    except JobError:
        return False
    finally:
        outside.unlink()
    return code != 0


def check(folder: Path) -> bool:
    """Log what was found. Falls back to running without Landlock if this kernel's version of it breaks our tools."""
    ok = _works(folder)
    if not ok and landlock_abi():
        sandbox.USE["landlock"] = False
        ok = _works(folder)
        if ok:
            log("warn", "sandbox.landlock_off", reason="tools do not run with it on this kernel")
    sandbox.confined = ok and _confined(folder)
    if not sandbox.confined:
        log(
            "error",
            "sandbox.files_not_confined",
            landlock_abi=landlock_abi(),
            meaning="A parser taken over by a hostile file could read other files of the worker. Use a kernel with Landlock.",
        )
    code, out = run_tool(["fc-list", ":", "family"], workdir=folder, timeout=60)
    families = {name.strip() for line in out.decode("utf-8", "replace").splitlines() for name in line.split(",")}
    missing = sorted(_NEEDED - families) if code == 0 else ["fc-list"]
    log(
        "info" if ok and not missing else "error",
        "worker.checked",
        tools_ok=ok,
        fonts_missing=missing or None,
        landlock=sandbox.confined,
    )
    return ok
