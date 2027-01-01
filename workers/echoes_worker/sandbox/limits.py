"""Limits a process puts on itself before it touches a hostile file.

Three layers, none of which needs root:
- resource limits (memory, processor time, file size, open files);
- seccomp: no sockets, no look at other processes and no signals to them, no way out of the process group that is killed at the
  end, no namespaces and other doors into the kernel that no parser needs;
- Landlock, where the kernel has it: read only system and program folders, write only the job folder. This also hides
  the worker secret, other jobs and /proc from a parser that has been taken over.
"""

from __future__ import annotations

import ctypes
import os
import platform
import resource
import signal
import struct
import sys
from pathlib import Path

_PR_SET_PDEATHSIG = 1
_PR_SET_NO_NEW_PRIVS = 38
_PR_SET_SECCOMP = 22
_SECCOMP_MODE_FILTER = 2
_RET_ALLOW = 0x7FFF0000
_RET_EPERM = 0x00050000 | 1
_RET_ENOSYS = 0x00050000 | 38
_NAMESPACES = 0x7E020000  # the flags of clone() that make new ones

_AUDIT_ARCH = {"x86_64": 0xC000003E, "aarch64": 0xC00000B7}
# Calls that are refused: name to the numbers for x86_64 and aarch64.
_DENIED = {
    "socket": (41, 198), "ptrace": (101, 117), "process_vm_readv": (310, 270), "process_vm_writev": (311, 271),
    "io_uring_setup": (425, 425), "tkill": (200, 130), "rt_sigqueueinfo": (129, 138), "rt_tgsigqueueinfo": (297, 240),
    "pidfd_send_signal": (424, 424), "pidfd_open": (434, 434), "pidfd_getfd": (438, 438), "setsid": (112, 157),
    "setpgid": (109, 154), "unshare": (272, 97), "setns": (308, 268), "mount": (165, 40), "bpf": (321, 280),
    "add_key": (248, 217), "request_key": (249, 218), "keyctl": (250, 219), "perf_event_open": (298, 241),
    "userfaultfd": (323, 282), "setpriority": (141, 140), "ioprio_set": (251, 30), "sched_setscheduler": (144, 119),
    "sched_setattr": (314, 274), "shmget": (29, 194), "msgget": (68, 186), "semget": (64, 190),
}  # fmt: skip
_OWN_ONLY = {"kill": (62, 129), "tgkill": (234, 131), "prlimit64": (302, 261)}  # only with our own process number
_CLONE, _CLONE3 = (56, 220), 435

_libc = ctypes.CDLL(None, use_errno=True)


def _stmt(code: int, k: int) -> bytes:
    return struct.pack("HBBI", code, 0, 0, k)


def _jump(code: int, k: int, jt: int, jf: int) -> bytes:
    return struct.pack("HBBI", code, jt, jf, k)


class _Prog(ctypes.Structure):
    _fields_ = (("len", ctypes.c_ushort), ("filter", ctypes.c_char_p))


def _seccomp() -> bool:
    machine = platform.machine()
    if machine not in _AUDIT_ARCH:
        return False
    here = list(_AUDIT_ARCH).index(machine)
    ld, jeq, jge, jset, ret = 0x20, 0x15, 0x35, 0x45, 0x06
    prog = [_stmt(ld, 4), _jump(jeq, _AUDIT_ARCH[machine], 1, 0), _stmt(ret, _RET_EPERM), _stmt(ld, 0)]
    # The x32 numbering would get around the checks below.
    prog += [_jump(jge, 0x40000000, 0, 1), _stmt(ret, _RET_EPERM)]
    for numbers in _DENIED.values():
        prog += [_jump(jeq, numbers[here], 0, 1), _stmt(ret, _RET_EPERM)]
    # The C library then uses clone(), whose flags can be looked at.
    prog += [_jump(jeq, _CLONE3, 0, 1), _stmt(ret, _RET_ENOSYS)]
    first = 16  # where the first argument is
    for name, numbers in _OWN_ONLY.items():
        prog += [
            _jump(jeq, numbers[here], 0, 5),
            _stmt(ld, first),
            _jump(jeq, os.getpid(), 2, 0),
            _jump(jeq, 0 if name == "prlimit64" else os.getpid(), 1, 0),
            _stmt(ret, _RET_EPERM),
            _stmt(ret, _RET_ALLOW),
        ]
    prog += [
        _jump(jeq, _CLONE[here], 0, 3),
        _stmt(ld, first),
        _jump(jset, _NAMESPACES, 0, 1),
        _stmt(ret, _RET_EPERM),
        _stmt(ret, _RET_ALLOW),
    ]
    raw = b"".join(prog)
    program = _Prog(len(prog), raw)
    return _libc.prctl(_PR_SET_SECCOMP, _SECCOMP_MODE_FILTER, ctypes.byref(program), 0, 0) == 0


_LL_CREATE, _LL_ADD, _LL_RESTRICT = 444, 445, 446
_LL_EXECUTE, _LL_WRITE_FILE, _LL_READ_FILE, _LL_READ_DIR = 1, 2, 4, 8
_LL_READ = _LL_EXECUTE | _LL_READ_FILE | _LL_READ_DIR
_LL_FILE_ONLY = _LL_EXECUTE | _LL_WRITE_FILE | _LL_READ_FILE


def landlock_abi() -> int:
    return max(0, _libc.syscall(_LL_CREATE, None, ctypes.c_size_t(0), 1))


def _landlock(read: list[str], write: list[str]) -> bool:
    abi = landlock_abi()
    if abi < 1:
        return False
    everything = (1 << 13) - 1  # the rights of the first version
    if abi >= 2:
        everything |= 1 << 13  # rename and link between folders
    if abi >= 3:
        everything |= 1 << 14  # truncate
    attr = ctypes.create_string_buffer(struct.pack("Q", everything))
    ruleset = _libc.syscall(_LL_CREATE, attr, ctypes.c_size_t(8), 0)
    if ruleset < 0:
        return False
    try:
        for paths, rights in ((read, _LL_READ), (write, everything), (["/dev/null"], _LL_READ | _LL_WRITE_FILE)):
            for path in paths:
                try:
                    fd = os.open(path, os.O_PATH | os.O_CLOEXEC)
                except OSError:
                    continue
                allowed = rights
                if not os.path.isdir(path):
                    allowed &= _LL_FILE_ONLY | (1 << 14 if abi >= 3 else 0)
                rule = ctypes.create_string_buffer(struct.pack("=Qi", allowed, fd))
                _libc.syscall(_LL_ADD, ruleset, 1, rule, 0)
                os.close(fd)
        return _libc.syscall(_LL_RESTRICT, ruleset, 0) == 0
    finally:
        os.close(ruleset)


def _readable() -> list[str]:
    package = Path(__file__).resolve().parents[2]
    found = {"/usr", "/lib", "/lib64", "/bin", "/etc/fonts", "/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d"}
    found |= {"/etc/alternatives", "/etc/localtime", "/etc/mime.types", "/var/cache/fontconfig", "/dev/urandom"}
    found |= {sys.prefix, sys.base_prefix, str(package / "echoes_worker")}
    found |= {p for p in sys.path if p.endswith("site-packages")}
    return sorted(found)


def hide_process() -> None:
    """Stop other processes of the same user, such as a parser, from reading our memory and environment in /proc."""
    _libc.prctl(4, 0, 0, 0, 0)  # PR_SET_DUMPABLE


def apply(*, memory: int, cpu_s: int, file_size: int, workdir: str, landlock: bool) -> dict[str, bool]:
    _libc.prctl(_PR_SET_PDEATHSIG, signal.SIGKILL, 0, 0, 0)
    for what, value in (
        (resource.RLIMIT_AS, memory),
        (resource.RLIMIT_CPU, cpu_s),
        (resource.RLIMIT_FSIZE, file_size),
        (resource.RLIMIT_NOFILE, 256),
        (resource.RLIMIT_CORE, 0),
    ):
        hard = resource.getrlimit(what)[1]
        value = value if hard == resource.RLIM_INFINITY else min(value, hard)
        resource.setrlimit(what, (value, value))
    os.nice(5)
    _libc.prctl(_PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)
    locked = landlock and _landlock(_readable(), [workdir])
    return {"landlock": locked, "seccomp": _seccomp()}
