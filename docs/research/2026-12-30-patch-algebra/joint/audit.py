"""Recheck every parts row on a private image before each original status/retry."""
from collections import Counter
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
PREV = HERE.parent / "handover"
COPY = Path("audit.redb")


def check_image(script):
    import check

    assert not any(Path(f).exists() for f in (COPY, check.DB, check.BASE, check.STABLE,
                                              "offline", "A", "B", "C"))
    observed = Counter()
    status = check.status

    def read_all():
        # Copy before even opening the original. The previous test still checks
        # the root, receipt, pending state, draft, attempts and counts.
        shutil.copyfile(check.DB, COPY)
        try:
            state = status()
            n = subprocess.check_output(["./reader", state["rows"], state["attempt"]],
                                        timeout=30, text=True)
            observed[state["active"]] += 1
            observed["rows"] += int(n)
            return state
        finally:
            COPY.unlink()

    with patch.object(check, "status", read_all):
        if script == "reuse":
            check.reuse()
            assert observed["B"] == 1 and observed["C"] == 2
        else:
            check.interrupt()
            assert observed["D35"] and observed["C"]
    print(script, dict(observed))
    if script == "reuse":
        return

    # Show that just rechecking the visible state would have missed these.
    shutil.copyfile(check.DB, check.BASE)
    for field, slot in (("origin", 208), ("suffix", 280), ("bit", 281)):
        shutil.copyfile(check.BASE, check.DB)
        check.call("edit", field)
        assert status() == check.wanted("C", 0, 68, True, "!")
        check.body(True, True)
        assert check.call("publish", "!", "normal") == "reply " + check.ANSWER
        shutil.copyfile(check.DB, COPY)
        result = subprocess.run(["./reader", "62-0-68", "C"], capture_output=True,
                                text=True, timeout=30)
        COPY.unlink()
        assert result.returncode and f"mismatch at {slot}" in result.stderr, result
        print("hidden mismatch detected", field, slot)


def inside(mode, size, limit):
    if not __debug__ or Path.cwd() != Path("/work") or mode not in ("interrupt", "reuse"):
        raise RuntimeError("fresh isolated container with assertions required")
    cg = Path("/sys/fs/cgroup")
    assert (cg / "memory.max").read_text().strip() == limit
    assert (cg / "memory.swap.max").read_text().strip() == "0"
    assert (cg / "cpuset.cpus.effective").read_text().strip() == "0-1"
    for name, binary in (("probe", sys.stdin.buffer.read(int(size))),
                         ("reader", sys.stdin.buffer.read())):
        with open(name, "xb") as file:
            file.write(binary)
        Path(name).chmod(0o700)
    check_image(mode)
    events = dict(line.split() for line in (cg / "memory.events").read_text().splitlines())
    assert int((cg / "memory.swap.peak").read_text()) == 0
    assert events["oom"] == events["oom_kill"] == "0"
    print("limit", limit, "peak", (cg / "memory.peak").read_text().strip(),
          "max", events["max"], "oom", events["oom"], "swap 0")


def run(which="all"):
    if which not in ("all", "lint", "small"):
        raise SystemExit("audit.py [all|small|lint]")
    sys.path.insert(0, str(PREV))
    from run_study import IMAGE, LIMIT, compile_probe, docker

    with tempfile.TemporaryDirectory(dir=HERE) as root:
        study = Path(root)
        for path in (PREV / "probe.rs", PREV / "fixture.rs", PREV / "check.py",
                     PREV.parent / "recovery/backend.rs", PREV.parent / "recovery/interrupt.py",
                     Path(__file__)):
            shutil.copyfile(path, study / path.name)
        independent = study / "independent"
        independent.mkdir()
        shutil.copyfile(HERE / "reader.rs", independent / "probe.rs")
        if which == "lint":
            compile_probe(lint=True, study=independent)
            return
        probe = compile_probe(study=study)
        reader = compile_probe(study=independent)
        print("probe", hashlib.sha256(probe).hexdigest(), "reader",
              hashlib.sha256(reader).hexdigest(), flush=True)
        limit = 128_000_000 if which == "small" else LIMIT
        for mode in (("interrupt",) if which == "small" else ("reuse", "interrupt")):
            subprocess.run([*docker(study), f"--memory={limit}", f"--memory-swap={limit}",
                            "--cpuset-cpus=0,1", IMAGE, "python3", "-B", "-u",
                            "/study/audit.py", "inside", mode, str(len(probe)), str(limit)],
                           input=probe + reader, check=True, timeout=600)


if __name__ == "__main__":
    if sys.argv[1:2] == ["inside"]:
        inside(*sys.argv[2:])
    else:
        run(*sys.argv[1:])
