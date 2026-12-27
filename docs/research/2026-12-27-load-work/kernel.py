"""Third suite: the counts of literal.py against the Rust kernels themselves.

Needs the probe, built once from this folder's probe/ into the target folder
of the checkout:

    cargo build --release --locked --manifest-path probe/Cargo.toml \\
        --target-dir ../../../target
    gtimeout 100s python3 -B kernel.py
"""
import random
import re
import subprocess
from collections import Counter
from pathlib import Path

import histories as H
import literal as L
from verify import cases, no_undo

PROBE = Path(__file__).resolve().parents[3] / "target/release/probe"
TEXT = ("questions", "visits", "entries", "retreats", "advances", "fast", "walked",
        "rebuilds", "replayed", "clears", "bases_rejected")
FIRST = 1000  # the ID of event 0


def run(jobs):
    """A job is (kind, limit, rows), a row (id, kind, parents, key, targets, pos, len)."""
    out = []
    for kind, limit, rows in jobs:
        out.append(f"H {kind} {'-' if limit is None else limit}")
        for name, k, parents, key, targets, pos, size in rows:
            out.append(f"{name} {k} {','.join(map(str, parents))} {key} "
                       f"{','.join(map(str, targets))} {pos} {size}")
        out.append(".")
    done = subprocess.run([PROBE], input="\n".join(out) + "\n", capture_output=True,
                          text=True, timeout=90)
    if done.returncode:
        raise SystemExit(done.stderr[-2000:])
    lines = done.stdout.splitlines()
    docs = [line[4:].split("|") for line in lines if line.startswith("doc=")]
    return [dict((k, int(v)) for k, v in (w.split("=") for w in line.split()))
            for line in lines if not line.startswith("doc=")], docs


def rows(ev):
    ids = [e[0] + FIRST for e in ev]
    # Reverts and keyless primaries get an intent of their own.
    return [(ids[i], k, [ids[p] for p in parents], key if k in "IDU" and key >= 0 else 10**7 + i,
             [ids[t] for t in targets], 0, 1) for i, (_, k, parents, key, targets) in enumerate(ev)]


def counters():
    rng = random.Random(114)
    loads = [(o, cap) for h in cases(rng) for o in (h, h.shuffled(rng), h.shuffled(rng))
             for cap in (None, 0, 3)]
    for k in (2, 3, 9, 12):
        for w in (0, 1, k):
            loads += [(h, None) for h in (H.nested(k, 65, w), H.nested(k, 65, w, 0),
                                          H.three_chains(k, w, True))]
    loads = [(L.plain(h), cap) for h, cap in loads]
    got, _ = run([(kind, cap, rows(ev)) for ev, cap in loads for kind in ("tree", "text")])
    same = 0
    for at, (ev, cap) in enumerate(loads):
        tree = L.Tree(ev, 8 if cap is None else cap).n
        text = L.Text(ev, 64 if cap is None else cap).n
        for real, mine, names in ((got[2*at], tree, TEXT[:2]), (got[2*at+1], text, TEXT)):
            for name in names:
                assert real[name] == mine[name], (len(ev), cap, name, real[name], mine[name])
                same += 1
    print(len(got), "loads,", same, "counters equal")


def shifts():
    sizes = (16, 32, 64, 128)
    got, _ = run([("text", None, rows(L.plain(no_undo(k)))) for k in sizes])
    for k, s in zip(sizes, got):
        print(f"no undo, k={k}: events {4*k+2}, shifts {s['retreats']+s['advances']}")


def deletes():
    """m one-character inserts at the front of a line, then m sibling deletes of all."""
    for outside in (1, 0):
        jobs = []
        for m in (250, 500, 1000, 2000):
            ev = [(5, "I", (), 3, (), 0, 1)] * outside
            ev += [(FIRST+i, "I", (FIRST+i-1,) if i else (), 1, (), 0, 1) for i in range(m)]
            ev += [(FIRST+m+i, "D", (FIRST+m-1,), 2, (), 0, m) for i in range(m)]
            jobs.append(("text", None, ev))
        for (_, _, ev), s in zip(jobs, run(jobs)[0]):
            print(f"{len(ev)} events, unrelated root {bool(outside)}: heap {s['heap']} bytes")


def vectors():
    """The reduction of verify.ov_text through the kernel, 400 instances."""
    rng, jobs, wants = random.Random(5), [], []
    while len(jobs) < 400:
        d, n = 4, rng.randrange(2, 7)
        A, B = ([[int(rng.random() < .55) for _ in range(d)] for _ in range(n)] for _ in "ab")
        ev = []

        def add(parents, pos, size=1):
            name = FIRST + len(ev)
            ev.append((name, "I", sorted(parents), name, (), pos, size))
            return name

        pad = add([], 0, n+1)
        b = [add([pad], 0) for _ in B]
        coord = []
        for i in range(d):
            ones = [b[j] for j, v in enumerate(B) if v[i]]
            coord.append(add(ones or [pad], len(ones)+n+1))
        want = {}
        for v in A:
            met = sum(any(p and q for p, q in zip(v, w)) for w in B)
            name = add([coord[i] for i in range(d) if v[i]] or [pad], n)
            want[name] = (pad, n-met-1) if met < n else None
        jobs.append(("textref", None, ev))
        wants.append((want, b))
    read = Counter()
    for (want, b), doc in zip(wants, run(jobs)[1]):
        left = None
        for char in doc:
            op, offset = re.search(r"op:([0-9a-f]+), offset: (\d+)", char).groups()
            here = int(op, 16), int(offset)
            if here[0] in want:
                expected = want[here[0]]
                assert left == expected if expected else left[0] in b
                read["counts"] += 1
            else:
                left = here
    print(read["counts"], "reachability counts read off", len(jobs), "final texts")


if __name__ == "__main__":
    counters()
    shifts()
    deletes()
    vectors()
    print("OK")
