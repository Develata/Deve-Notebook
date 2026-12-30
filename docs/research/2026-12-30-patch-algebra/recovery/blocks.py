"""Loss of selected, not yet synced blocks during return to an older base."""
from collections import Counter
from pathlib import Path
from random import Random
import shutil
import subprocess

from interrupt import (DB, call, cmd, complete, facts, inspect, kill_at,
                       start_return, transfer)

BEFORE = Path("before.redb")
LATER = Path("unflushed.redb")
BLOCK = 4096


def differences():
    assert BEFORE.stat().st_size == LATER.stat().st_size
    with BEFORE.open("rb") as a, LATER.open("rb") as b:
        offset = 0
        while old := a.read(BLOCK):
            new = b.read(BLOCK)
            if new != old:
                yield offset, new
            offset += BLOCK


def subsets(n):
    if n <= 6:
        return list(range(1 << n))
    all_bits = (1 << n) - 1
    cases = {0, all_bits}
    for i in (0, 1, n//2, n-2, n-1):
        cases.update([1 << i, all_bits ^ (1 << i)])
    rng = Random(176)
    # Include copies lacking only one block, and mixed, non-prefix subsets.
    while len(cases) < 48:
        cases.add(rng.getrandbits(n))
    return sorted(cases)


def exercise(action, old, new):
    # The live process is frozen at both snapshots. Only operations before
    # the first data barrier of this transaction are varied.
    trace, _ = kill_at(action, snapshots={"committing": BEFORE, "before-sync": LATER})
    assert trace.count("before-sync") == 1 and trace.index("committing") < trace.index("before-write")
    assert inspect() == new
    changed = list(differences())
    assert len(changed) >= 2
    stats = Counter()
    for mask in subsets(len(changed)):
        shutil.copyfile(BEFORE, DB)
        with DB.open("r+b") as f:
            for i, (offset, data) in enumerate(changed):
                if (mask >> i) & 1:
                    f.seek(offset)
                    assert f.write(data) == len(data)
        try:
            got = inspect()
            assert got in (old, new), (mask, got)
            if action[0] == "stage":
                transfer(3)
                assert inspect() == new
            complete(3)
            assert inspect() == (facts(3), (0, 65, 65))
        except (AssertionError, subprocess.CalledProcessError):
            print("failed", action[0], len(changed), hex(mask), flush=True)
            raise
        stats["before" if got == old else "after"] += 1
    print("blocks", action[0], len(changed), "cases", sum(stats.values()), dict(stats))


def main():
    if not __debug__ or Path.cwd() != Path("/work") or DB.exists() or Path("source.redb").exists():
        raise RuntimeError("isolated run with assertions required")
    call("seed")
    start_return()
    assert call("stage", 3, "hole").startswith("transferred 64 ")
    missing = (facts(2, pending=True), (0, 65, 64))
    staged = (facts(2, pending=True), (0, 65, 65))
    assert inspect() == missing
    exercise(("stage", 3, "trace"), missing, staged)
    shutil.copyfile(BEFORE, DB)
    transfer(3)
    assert inspect() == staged
    exercise(("publish", 3, 0, "ok"), staged, (facts(3), (0, 65, 65)))


if __name__ == "__main__":
    main()
