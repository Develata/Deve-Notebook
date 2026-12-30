"""Offline experiment in disposable stores. Stop only processes started here."""
import argparse
from collections import Counter
from pathlib import Path
import select
import signal
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "refactor"))
from check import build, seed


def run(work, release):
    env = build(work, release, HERE / "probe.rs", test=False, extra=("redb",))
    env.pop("STUDY_STOP", None)
    exe = work / "probe"
    sandbox = work / "sandbox"
    sandbox.mkdir()
    seed(sandbox)
    subprocess.run([exe, "exercise"], cwd=sandbox, env=env, check=True, timeout=120)
    totals = Counter()
    for index in (2, 3, 5, 6):
        for kind in ("local", "peer"):
            args = [str(index), kind]
            cuts = ["verified", "log", "before", "committed"]
            if kind == "local":
                cuts.append("answer")
            for point in cuts:
                with TemporaryDirectory(dir=sandbox) as folder:
                    subprocess.run([exe, "prepare", *args], cwd=sandbox, env=env, check=True,
                                   timeout=60)
                    with subprocess.Popen([exe, "write", *args], cwd=sandbox, text=True,
                                          env=dict(env, STUDY_STOP=point), stdin=subprocess.PIPE,
                                          stdout=subprocess.PIPE) as child:
                        try:
                            ready, _, _ = select.select([child.stdout], [], [], 60)
                            assert ready, (args, point)
                            assert child.stdout.readline().strip() == f"stopped {point}"
                        finally:
                            if child.poll() is None:
                                child.kill()
                            child.wait(timeout=60)
                        assert child.returncode == -signal.SIGKILL
                    result = subprocess.check_output([exe, "recover", *args], cwd=sandbox,
                                                     env=env, timeout=60, text=True).strip()
                    assert result == ("new" if point == "committed" else "old")
                    totals[kind, result] += 1
                    (sandbox / "work").rename(Path(folder) / "used")
    print("process stops", dict(totals))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    with TemporaryDirectory(dir=HERE) as tmp:
        run(Path(tmp), args.release)
