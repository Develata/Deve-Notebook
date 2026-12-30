"""Offline source handover. Reuse the previous compiler and process observer."""
from pathlib import Path
import hashlib
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "publication"))
from run import IMAGE, LIMIT, compile_probe, docker  # noqa: E402

START = r"""
test "$(cat /sys/fs/cgroup/memory.max)" = "$2"
test "$(cat /sys/fs/cgroup/memory.swap.max)" = 0
test "$(cat /sys/fs/cgroup/cpuset.cpus.effective)" = 0-1
cat >probe
chmod +x probe
python3 -B -u /study/check.py "$1"
printf 'peak=%s swap=%s ' "$(cat /sys/fs/cgroup/memory.peak)" "$(cat /sys/fs/cgroup/memory.swap.peak)"
awk '{printf "%s=%s ",$1,$2} END {printf "\n"}' /sys/fs/cgroup/memory.events
test "$(cat /sys/fs/cgroup/memory.swap.peak)" = 0
awk '$1 ~ /^oom/ && $2 != 0 {exit 1}' /sys/fs/cgroup/memory.events
"""


def run(mode):
    modes = ("reuse", "faults", "interrupt")
    if mode not in (*modes, "all", "lint", "interrupt128"):
        raise SystemExit("run_study.py [all|lint|reuse|faults|interrupt|interrupt128]")
    with tempfile.TemporaryDirectory(dir=HERE) as tmp:
        study = Path(tmp)
        for name in ("backend.rs", "interrupt.py"):
            shutil.copyfile(HERE.parent / "recovery" / name, study / name)
        for name in ("probe.rs", "fixture.rs", "check.py"):
            shutil.copyfile(HERE / name, study / name)
        if mode == "lint":
            compile_probe(lint=True, study=study)
            return
        binary = compile_probe(study=study)
        print("binary", hashlib.sha256(binary).hexdigest(), flush=True)
        for case in modes if mode == "all" else (mode,):
            limit = 128_000_000 if case == "interrupt128" else LIMIT
            if case == "interrupt128":
                case = "interrupt"
            subprocess.run([*docker(study), f"--memory={limit}", f"--memory-swap={limit}",
                            "--cpuset-cpus=0,1", IMAGE, "sh", "-ec", START, "--", case, str(limit)],
                           input=binary, check=True, timeout=600)


if __name__ == "__main__":
    run(*sys.argv[1:] or ["all"])
