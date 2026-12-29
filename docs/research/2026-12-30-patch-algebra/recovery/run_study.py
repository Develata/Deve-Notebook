"""Use the same offline compiler and cgroup as the publication study."""
from pathlib import Path
import hashlib
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "publication"))
from run import IMAGE, LIMIT, compile_probe, docker  # noqa: E402

RUN = r"""
test "$(cat /sys/fs/cgroup/memory.max)" = 512000000
test "$(cat /sys/fs/cgroup/memory.swap.max)" = 0
test "$(cat /sys/fs/cgroup/cpuset.cpus.effective)" = 0-1
cat >probe
chmod +x probe
if [ "$1" = cost ]; then
    shift
    for job do
        mkdir "$job"
        (cd "$job" && ../probe cost "${job#*-}" "${job%%-*}")
    done
elif [ "$1" = blocks ]; then
    python3 -B -u /study/blocks.py
else
    python3 -B -u /study/interrupt.py "$1"
fi
printf 'peak=%s swap=%s ' "$(cat /sys/fs/cgroup/memory.peak)" "$(cat /sys/fs/cgroup/memory.swap.peak)"
awk '{printf "%s=%s ",$1,$2} END {printf "\n"}' /sys/fs/cgroup/memory.events
test "$(cat /sys/fs/cgroup/memory.swap.peak)" = 0
awk '$1 ~ /^oom/ && $2 != 0 {exit 1}' /sys/fs/cgroup/memory.events
"""


def main(mode):
    if mode == "lint":
        compile_probe(lint=True, study=HERE)
        return
    if mode not in ("all", "test", "cost", "pages", "switch", "controls", "blocks"):
        raise SystemExit("run_study.py [all|test|cost|pages|switch|controls|blocks|lint]")
    binary = compile_probe(study=HERE)
    print("binary", hashlib.sha256(binary).hexdigest(), flush=True)

    def run(*args):
        subprocess.run([*docker(HERE), f"--memory={LIMIT}", f"--memory-swap={LIMIT}",
                        "--cpuset-cpus=0,1", IMAGE, "sh", "-ec", RUN, "--", *args],
                       input=binary, check=True, timeout=600)

    for name in ("controls", "pages", "switch", "blocks"):
        if mode in ("test", "all", name):
            run(name)
    if mode in ("cost", "all"):
        for trial in range(3):
            jobs = []
            for width in (1, 16, 256, 1024, 4096):
                layouts = ["dense", "rank16", "packed"]
                jobs.extend(f"{layout}-{width}" for layout in layouts[trial:] + layouts[:trial])
            run("cost", *jobs)


if __name__ == "__main__":
    main(*sys.argv[1:] or ["all"])
