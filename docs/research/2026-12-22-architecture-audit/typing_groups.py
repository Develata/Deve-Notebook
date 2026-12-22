"""Count ops when adjacent edits are grouped, on the public automerge-paper trace.

Usage: python3 -I typing_groups.py automerge-paper.json.gz
The file is `benches/automerge-paper.json.gz` of the crate loro-internal 1.18.0.
Time is ignored: a group closes after n edits or at the first edit that does not join it.
"""
import gzip
import json
import sys

trace = json.load(gzip.open(sys.argv[1]))
edits = [(p[0], p[1], len(p[2])) for t in trace["txns"] for p in t["patches"]]


def lossless(n):
    """A group is one run of inserts or one run of deletes, so one op, and it keeps every character."""
    ops, kind, at, count = 0, None, 0, 0
    for pos, dele, ins in edits:
        # A patch that both deletes and inserts is two ops; it never joins a group.
        if dele and ins:
            ops, kind = ops + 2, None
        elif ins:
            if kind == "ins" and count < n and pos == at:
                at, count = at + ins, count + 1
            else:
                ops, kind, at, count = ops + 1, "ins", pos + ins, 1
        elif dele:
            # Backspace ends at the group's start; a forward delete starts there.
            if kind == "del" and count < n and at in (pos, pos + dele):
                at, count = pos, count + 1
            else:
                ops, kind, at, count = ops + 1, "del", pos, 1
    return ops


print("edits", len(edits), "final characters", len(trace["endContent"]))
print("typed characters", sum(e[2] for e in edits), "patches that delete and insert", sum(1 for e in edits if e[1] and e[2]))
for n in (1, 3, 5, 10, 20, 10**9):
    ops = lossless(n)
    print(f"n={n:<11} ops {ops:7} ratio {len(edits) / ops:4.1f}")
