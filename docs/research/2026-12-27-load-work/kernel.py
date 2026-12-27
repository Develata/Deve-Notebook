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
from pathlib import Path

import histories as H
import literal as L
from moves import deletes
from verify import cases, met, no_undo, ov_events, ov_read, prepared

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


def memory():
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


def crossings():
    """m sibling deletes of m inserts, their join, then m turns to a lone root.

    A crossing shifts every delete, and `count_targets` of walker.rs visits each
    of its m ranges. The shifts are measured, the visits are m for each.
    """
    sizes, jobs, mine = [(8, 0), (16, 0), (32, 0), (64, 0), (8, 8), (16, 16), (32, 32)], [], []
    for m, rounds in sizes:
        ev, _ = deletes(m, m, rounds=rounds)
        jobs.append(("text", None, [(*row[:6], m if row[1] == "D" else 1) for row in rows(ev)]))
        mine.append(L.Text(ev).n)
    for (m, rounds), s, n in zip(sizes, run(jobs)[0], mine):
        for name in ("retreats", "advances", "rebuilds", "replayed", "clears"):
            assert s[name] == n[name], (m, name)
        print(f"deletes crossed, m={m}, {rounds} rounds: {s['retreats']+s['advances']} shifts, "
              f"{n['deletes_moved']} of deletes, heap {s['heap']} bytes")


def vectors():
    """The reduction of verify.ov_text through the kernel, 400 instances."""
    rng, jobs, wants = random.Random(5), [], []
    while len(jobs) < 400:
        d, n = 4, rng.randrange(2, 9)
        ready = prepared(*([tuple(int(rng.random() < .55) for _ in range(d)) for _ in range(n)]
                           for _ in "ab"))
        if ready is None:
            continue
        ev, *where = ov_events(*ready)
        ids = lambda names: [FIRST + p for p in names]
        jobs.append(("textref", None, [(FIRST+v, kind, ids(parents), FIRST+v, (), pos, size)
                                       for v, (kind, parents, pos, size) in enumerate(ev)]))
        wants.append((where, [met(v, ready[1]) for v in ready[0]]))
    read = 0
    for (where, want), doc in zip(wants, run(jobs)[1]):
        chars = (re.search(r"op:([0-9a-f]+), offset: (\d+)", char).groups() for char in doc)
        assert ov_read([(int(op, 16) - FIRST, int(at)) for op, at in chars], *where) == want
        read += len(want)
    print(read, "reachability counts read off", len(jobs), "final texts, fan-in two")


if __name__ == "__main__":
    counters()
    shifts()
    memory()
    crossings()
    vectors()
    print("OK")
