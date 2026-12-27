"""macOS: does `proc_listpidspath` name the processes of other users? Run: python3 -I pids.py

Each process uses its own program file, so for a running program the answer should name at least one process.
"""
import ctypes
import os
import subprocess
import tempfile

lib = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)


def ask(path):
    """The processes that use this file, as an ordinary user is told: PROC_ALL_PIDS, no flags."""
    buffer = (ctypes.c_int * 4096)()
    size = lib.proc_listpidspath(1, 0, os.fsencode(path), 0, buffer, ctypes.sizeof(buffer))
    assert size >= 0, os.strerror(ctypes.get_errno())
    return list(buffer[: size // 4])


with tempfile.NamedTemporaryFile() as f:
    print("a file that this process has open:", "named" if os.getpid() in ask(os.path.realpath(f.name)) else "NOT named")
table = subprocess.run(["ps", "-axo", "pid=,uid=,comm="], capture_output=True, text=True, check=True).stdout
found = {}
for line in table.splitlines():
    pid, uid, path = line.split(None, 2)
    if path.startswith("/") and os.path.isfile(path):
        whose = "own" if int(uid) == os.getuid() else "root" if uid == "0" else "other users"
        found.setdefault(whose, []).append((int(pid), path))
for whose, processes in found.items():
    named = sum(pid in ask(path) for pid, path in processes)
    print(f"processes of {whose}: {len(processes)}, of these named for their program file: {named}")
