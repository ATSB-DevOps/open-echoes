"""Files that a sandboxed program left in the job folder, or that we put there for it.

Where the kernel has no Landlock, a parser that was taken over can put a link in the job folder that leads to any file the
worker may read. Nothing in that folder is therefore opened by name alone.
"""

from __future__ import annotations

import os
import stat
from pathlib import Path
from typing import BinaryIO

from ..errors import JobError
from ..log import log

_FLAGS = os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK


def _refused(reason: str) -> JobError:
    log("error", "sandbox.result_refused", reason=reason)
    return JobError("result_refused", "A result file was not made in the expected way, so it was not used.")


def _open(path: Path, folder: Path, flags: int) -> int:
    path, folder = Path(path), Path(folder)
    if ".." in path.parts or path.parent.resolve() != folder.resolve():
        raise _refused("outside")
    try:
        inside = os.open(folder, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
    except OSError:
        raise _refused("folder") from None
    try:
        return os.open(path.name, flags | _FLAGS, 0o600, dir_fd=inside)
    except OSError as exc:
        raise _refused(type(exc).__name__) from None
    finally:
        os.close(inside)


def open_made(path: Path, folder: Path) -> BinaryIO:
    """Open a regular file that lies directly in the folder and has no second name elsewhere."""
    fd = _open(path, folder, os.O_RDONLY)
    info = os.fstat(fd)
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        os.close(fd)
        raise _refused("not a plain file")
    return os.fdopen(fd, "rb")


def read_made(path: Path, folder: Path, most: int = 64 * 1024 * 1024) -> bytes:
    with open_made(path, folder) as fh:
        data = fh.read(most + 1)
    if len(data) > most:
        raise _refused("too large")
    return data


def create_made(path: Path, folder: Path) -> BinaryIO:
    """A new file in the folder. Whatever had that name is removed, never written through."""
    Path(path).unlink(missing_ok=True)
    return os.fdopen(_open(path, folder, os.O_RDWR | os.O_CREAT | os.O_EXCL), "w+b")
