"""Recompute M2 from immutable receipts. No dropping outliers or unpaired events."""
from bisect import bisect_left
from hashlib import sha256
import json
from pathlib import Path
import sys

from load import gate
from run import CORPUS, LATENCY

DOC_HASH = "50e63b389af726c83eb67506d52212d60bd6a1709e6c8af07d236b6099f2b4c7"
FIELDS = ("queue", "wait", "draw", "seen_to_present", "total")


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def pair(recording, driver, case, count):
    lines = recording.splitlines()
    check(lines[:2] == ["stickymd-input-latency 5", "dropped 0 0"], "version or dropped")
    presenter = lines[2].split()
    check(len(presenter) == 5 and presenter[0] == "presenter" and int(presenter[-1]) == 0,
          "presenter missing or failed")
    rows = [line.split() for line in driver.splitlines()]
    (bounds,) = [row[1:] for row in rows if row[0] == "window"]
    (times,) = [row[1:] for row in rows if row[0] == "injected"]
    start, stop = map(int, bounds)
    injected = list(map(int, times))
    frames, events = [], []
    for line in lines[3:]:
        kind, first, second = line.split()
        x, y = int(first), int(second)
        check(x >= 0 and y >= 0 and kind in {"key", "wheel", "frame"}, "bad row")
        if kind == "frame":
            frames.append((x-y, x))
        elif start <= x <= stop:
            check(kind == ("wheel" if case == "wheel" else "key"), "unexpected event")
            events.append((x, y))
    check(len(events) == len(injected) == count, "count mismatch")
    check(frames == sorted(frames) and events == sorted(events), "clock order")
    check(start <= injected[0] <= injected[-1] <= stop, "injection outside window")
    gaps = [b-a for a, b in zip(injected, injected[1:])]
    check(all(gap > 0 for gap in gaps), "injection order")
    if case == "idle":
        check(min([injected[0]-start] + gaps) >= 3_000_000_000, "idle <3s")
    offset = sorted(e-t for (e, _), t in zip(events, injected))[count//2]
    check(abs(offset) <= 100_000_000, "clock offset")
    stages = []
    indices = []
    for event, seen in events:
        j = bisect_left(frames, (seen,))
        check(seen >= event and j < len(frames), "disordered or unpaired")
        begin, end = frames[j]
        indices.append(j)
        stages.append((seen-event, begin-seen, end-begin, end-seen, end-event))
    return stages, dict(clock_offset_ns=offset, gaps_ns=gaps, unique_frames=len(set(indices)),
                        late=None if case == "idle" else sum(
                            t-start-i*40000000 > 20000000 for i, t in enumerate(injected)))


def stats(samples):
    return {name: [sorted(column)[(len(column)*q+99)//100-1]/1e6 for q in (50, 95, 99, 100)]
            for name, column in zip(FIELDS, zip(*samples))}


def verify_saved(doc, saved, driver, case, n):
    k = len(doc.decode()[:50000].encode())
    if case == "wheel":
        (prefix,) = [int(line.split()[1]) for line in driver.splitlines()
                     if line.startswith("prefix_bytes ")]
        check(prefix > k and prefix <= len(doc), "viewport did not advance")
        check(saved == doc, "scroll mutated document")
    else:
        check(saved == doc[:k] + b"x"*n + doc[k:], "wrong insertion or saved text")


def analyze(paths):
    corpus = CORPUS.read_bytes()
    check(sha256(corpus).hexdigest() == DOC_HASH, "unexpected corpus")
    check(len(paths) == len(set(paths)) == 9, "expected 9 distinct rounds")
    inputs = set()
    rounds, pooled = {}, {}
    for path in paths:
        mode, stack, case, _ = path.name.split("-")
        check(mode == "record" and stack == "S" and case in LATENCY, "not a recorded case")
        check((path/"completed").exists(), "incomplete")
        def read(name):
            return (path/name).read_text()
        check(gate(float(read("start")), read("gate.tsv").splitlines()), "host load")
        check(read("inputs.sha256") == read("expected.sha256"), "transferred inputs")
        inputs.add(read("inputs.sha256"))
        check((path/"initial.md").read_bytes() == corpus, "fixture")
        driver = read("driver.log")
        n = 10 if case == "idle" else 120
        verify_saved(corpus, (path/"note.md").read_bytes(), driver, case, n)
        samples, meta = pair(read("latency.txt"), driver, case, n)
        rounds[path.name] = dict(stats_ms=stats(samples), **meta)
        pooled.setdefault(case, []).extend(samples)
    check(len(inputs) == 1, "mixed binaries or fixtures")
    for case, n in zip(LATENCY, (360, 360, 30)):
        check(len(pooled.get(case, [])) == n, "missing or extra rounds")
    return dict(rounds=rounds, pooled_ms={k: stats(v) for k, v in pooled.items()})


if __name__ == "__main__":
    print(json.dumps(analyze([Path(p).resolve() for p in sys.argv[1:]]), indent=2))
