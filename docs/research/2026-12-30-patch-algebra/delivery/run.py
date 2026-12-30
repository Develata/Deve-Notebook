"""Build the standalone probe and interrupt only the children it starts in a fresh sandbox."""
import argparse
from collections import Counter
from contextlib import contextmanager
from itertools import permutations
from pathlib import Path
import select
import shutil
import signal
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "refactor"))
from check import build, seed


class Lab:
    def __init__(self, work, release):
        self.exe = work / "probe"
        self.env = build(work, release, HERE / "probe.rs", test=False)
        self.dir = work / "cases"
        self.dir.mkdir()
        seed(self.dir)
        self.run("seed")

    def run(self, *args):
        return subprocess.check_output([self.exe, *args], cwd=self.dir, env=self.env,
                                       text=True, timeout=60).strip()

    @contextmanager
    def fresh(self, old=0):
        # Copy only a closed, immutable baseline. All subsequent reopens use the same files.
        with TemporaryDirectory(dir=self.dir) as dest:
            path = self.dir / "work"
            shutil.copytree(self.dir / "base", path)
            if old:
                self.run("subset", str(old))
            yield
            path.rename(Path(dest) / "used")

    def interrupt(self, mode, point):
        with subprocess.Popen([self.exe, mode, point], cwd=self.dir, env=self.env,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as child:
            try:
                ready, _, _ = select.select([child.stdout], [], [], 60)
                assert ready, (mode, point, "timed out")
                marker = child.stdout.readline().strip()
                assert marker == f"blocked {point}", (mode, point, marker)
            finally:
                if child.poll() is None:
                    child.kill()
                child.wait(timeout=60)
            assert child.returncode == -signal.SIGKILL

    def crashes(self, mode):
        past = 11 if mode == "tail" else 0
        with self.fresh(past):
            points = self.run(mode, "trace").splitlines()
        assert len(set(points)) == len(points)
        before, after = points.index("CommitBefore-1"), points.index("CommitAfter-1")
        assert before < points.index("SyncDataAfter-1") < after
        if mode == "command":
            assert points.index("SignEnd-3") < points.index("RecordAfter-1") < before
        results = Counter()
        for i, point in enumerate(points):
            with self.fresh(past):
                self.interrupt(mode, point)
                answer = self.run("resume") if mode == "command" else self.run("recover", str(past))
                assert answer in ("old", "new")
                if i <= before:
                    assert answer == "old", (mode, point, answer)
                if i >= after:
                    assert answer == "new", (mode, point, answer)
                results[answer] += 1
                if before < i < after and not point.startswith("Write"):
                    print(mode, point, answer)
                if i and i % 40 == 0:
                    print(mode, "finished", i + 1, "of", len(points), flush=True)
        print(mode, "SIGKILL", len(points), dict(results), flush=True)

    def routes(self):
        for order in permutations("0123"):
            with self.fresh():
                self.run("order", "".join(order))
        for mask in range(16):
            with self.fresh(mask):
                assert self.run("recover", str(mask)) == ("new" if mask == 15 else "old")
                self.run("complete")
        for mode, mask in (("mixed", 13), ("decoy", 6)):
            with self.fresh():
                self.run(mode)
                assert self.run("recover", str(mask)) == "old"
                self.run("complete")
        print("24 routes, 16 reopened subsets, 2 adverse inputs", flush=True)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    with TemporaryDirectory(dir=HERE) as tmp:
        lab = Lab(Path(tmp), args.release)
        lab.routes()
        for case in ("command", "batch", "tail"):
            lab.crashes(case)
