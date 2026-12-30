"""Finite cross-checks of the cache rules, independent of the Rust study."""
from collections import Counter
from itertools import product
from pathlib import Path
import re
import subprocess


def proofs():
    src = Path("Merge.lean").read_text()
    assert max(map(len, src.splitlines())) <= 100
    declared = sorted(re.findall(r"^theorem (\w+)", src, re.M))
    assert len(declared) == 13
    assert declared == sorted(re.findall(r"^#print axioms (\w+)", src, re.M))
    assert not re.search(r"\b(sorry|admit|axiom|native_decide|unsafe)\b", src)
    proc = subprocess.run(["lean", "-DwarningAsError=true", "Merge.lean"],
                          text=True, capture_output=True)
    print(proc.stdout, proc.stderr, end="")
    proc.check_returncode()
    assert proc.stdout.count("axioms") == len(declared) and "sorryAx" not in proc.stdout
    for used in re.findall(r"axioms: \[([^]]+)\]", proc.stdout):
        assert set(used.split(", ")) <= {"propext", "Classical.choice", "Quot.sound"}


def orders(n, predecessors=(), cuts=(0,)):
    # An additional final event can name any down-set of its predecessors.
    if len(predecessors) == n:
        yield predecessors, cuts
        return
    new = 1 << len(predecessors)
    for past in cuts:
        extra = tuple(v | new for v in cuts if past & ~v == 0)
        yield from orders(n, predecessors + (past,), cuts + extra)


def tags(n):
    # keep / refuse / neither, independently releasing or not.
    for signs in product(range(3), repeat=n):
        yes = sum(1 << i for i, value in enumerate(signs) if value == 1)
        no = sum(1 << i for i, value in enumerate(signs) if value == 2)
        for releases in range(1 << n):
            yield yes, no, releases


def direct(events, v, yes, no, releases):
    # Literal quantification over all *later* events, also nonmaximal refusals.
    fronts = eligible = 0
    for bit, future in events:
        if not bit & v:
            continue
        if bit & (yes | no) and not future & v & (yes | no):
            fronts |= bit
        if bit & releases & yes and not future & v & no:
            eligible |= bit
    return fronts, releases & v, eligible


def retain(a, b, left, right):
    return (left & right) | (left & ~b) | (right & ~a)


def append(row, old, bit, yes, no, causes):
    f, r, c = row
    if bit & (yes | no):
        f = (f & ~old) | bit
    r |= bit & causes
    if bit & no:
        c &= ~old
    c |= bit & causes & yes
    return f, r, c


def exhaustive():
    count = Counter()
    n = 4
    for past, cuts in orders(n):
        count["orders"] += 1
        events = [(bit, sum(1 << j for j in range(n) if bit & past[j]))
                  for bit in (1 << i for i in range(n))]
        steps = [(v, prior, 1 << j) for v in cuts for j, prior in enumerate(past)
                 if prior & ~v == 0 and not v & (1 << j)]
        for yes, no, causes in tags(n):
            count["labelings"] += 1
            rows = {v: direct(events, v, yes, no, causes) for v in cuts}
            count["steps"] += len(steps)
            for v, prior, bit in steps:
                assert append(rows[v], prior, bit, yes, no, causes) == rows[v | bit]
            count["pairs"] += len(rows) ** 2
            for a, (f, r, c) in rows.items():
                for b, (g, s, d) in rows.items():
                    front, release, clean = rows[a | b]
                    assert retain(a, b, f, g) == front
                    assert r | s == release
                    assert retain(a, b, c, d) == clean
                    assert release & ~clean == (r & ~c) | (s & ~d)
    assert count == {"orders": 40, "labelings": 51840, "pairs": 4376592, "steps": 650592}
    print(dict(count))


def failures():
    # Closed chain. K keeps, R refuses, Z restores. A known obsolete K must not return.
    events = [(1, 6), (2, 4), (4, 0)]
    k, r, z = (direct(events, v, 5, 2, 5) for v in (1, 3, 7))
    assert (k, r, z) == ((1, 1, 1), (2, 1, 0), (4, 5, 4))
    assert k[0] | z[0] != retain(1, 7, k[0], z[0]) == z[0]
    assert k[2] | z[2] != retain(1, 7, k[2], z[2]) == z[2]
    assert not z[0] & 2 and z[2] != z[1]  # testing only final refusals fails
    # A refusal offered outside its past cannot suppress K via the closed-set join.
    assert retain(1, 2, k[2], 0) == 1 != r[2]
    # Neutral successor. Taking all heads and then filtering loses the only voter.
    assert direct(events, 7, 1, 0, 1)[0] == 1 != (4 & 1)
    # Fallback contains a release that did not individually keep the piece.
    assert direct(events, 7, 4, 2, 1) == (4, 1, 0)
    # Live now is NOT retained: a later cancellation reactivates a masked piece.
    assert retain(3, 7, 0, 1) == 0 != 1
    # Both forks hide x and y and each cancels only one local blocker.
    left, right = 1, 2
    joined = 3 & ~(2 | 1)
    assert (left | right) == 3 != joined == 0

    # Intersecting local images also fails. Each cancels a different refusal of x.
    def active(removed):
        return int(not (3 & ~removed))

    assert (active(1) & active(2)) == 0 != active(1 | 2) == 1
    # Two concurrent releases of the same insert. Delivery order cannot choose the author.
    concurrent = [(1, 0), (2, 0)]
    assert direct(concurrent, 3, 3, 0, 3) == (3, 3, 3)
    assert all(first != 3 for first in (1, 2))
    # A late concurrent refusal can't replace an earlier local keep.
    good = append((1, 1, 1), 0, 2, 1, 2, 3)
    wrong = append((1, 1, 1), 1, 2, 1, 2, 3)
    assert good == (3, 3, 1) and wrong == (2, 3, 0)
    assert append(good, 3, 4, 5, 2, 7)[2] == 5
    assert append(wrong, 3, 4, 5, 2, 7)[2] == 4
    print("counterexamples checked")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    proofs()
    failures()
    exhaustive()
