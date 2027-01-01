"""Entry point of a limited process: `python -I -m echoes_worker.sandbox.child <limits json> <mode> ...`.

mode "exec": replace this process with an outside program. mode "op": run one of our own functions on a JSON file.
"""

from __future__ import annotations

import json
import os
import sys

from . import limits


def main() -> int:
    spec = json.loads(sys.argv[1])
    mode, rest = sys.argv[2], sys.argv[3:]
    got = limits.apply(
        memory=spec["memory"],
        cpu_s=spec["cpu_s"],
        file_size=spec["file_size"],
        workdir=spec["workdir"],
        landlock=spec["landlock"],
    )
    if not got["seccomp"]:
        return 97
    os.chdir(spec["workdir"])
    if mode == "exec":
        os.execvp(rest[0], rest)  # noqa: S606
    request, response = rest
    return _op(request, response)


def _op(request: str, response: str) -> int:
    import importlib
    import logging

    from ..errors import JobError
    from ..log import where

    logging.disable(logging.CRITICAL)
    with open(request, encoding="utf-8") as fh:
        call = json.load(fh)
    try:
        module, _, name = call["op"].rpartition(".")
        fn = importlib.import_module("echoes_worker." + module).OPS[name]
        out: dict[str, object] = {"ok": fn(**call["args"])}
    except JobError as exc:
        out = {"error": {"code": exc.code, "message": exc.message, "retryable": exc.retryable}}
    except MemoryError:
        out = {"limit": "memory"}
    except RecursionError:
        out = {"limit": "depth"}
    except Exception as exc:
        out = {"crash": where(exc)}
    with open(response, "w", encoding="utf-8") as fh:
        json.dump(out, fh, ensure_ascii=False)
    return 0


if __name__ == "__main__":
    code = main()
    sys.stdout.flush()
    os._exit(code)
