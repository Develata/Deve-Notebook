"""Regenerate from the checkout root (bounded by the outer test timeout).

python3 -B experiments/sync-model/rust_fixture.py --schedule
SYNC_EXPORT=1 cargo test -q -p deve-core --lib rust_fixture -- --nocapture |
    python3 -B experiments/sync-model/rust_fixture.py

The first command prints writers.txt, the second prints expected.json.
Use --digest instead of --schedule for the two-target group vector.
Typing uses real body hashes in place of chronological IDs. Sorting work
and each parent's list by those bytes changes which arm reaches the FIFO
budget first, hence K, residual size and sometimes the probe count.
"""
import json
import sys

from delta import Delta, ordered
from exchange import Limit
from replica import Copy, Op, Replica
from test_search import typing


def number(key):
    return int(key, 16)


def raw(key):
    return f"{key:064x}"


def small(rows):
    source, sink = Replica((1, 2)), Replica()
    hits = set()
    for row in rows:
        key = number(row["id"])
        op = Op(key, tuple(map(number, row["parents"])),
                tuple(map(number, row["auth"])), row["rules"],
                target=row["target"], branch=row["branch"], weight=row["bytes"])
        source.put(Copy(op))
        assert source.heights[key] == row["height"]
        if row["record"]:
            sink.put(Copy(op))
        if row["hit"]:
            hits.add(key)
    delta = Delta(source, sink, Limit(2, 2 << 20), answers=hits)
    search = delta.search
    return dict(covers={k: sorted(map(raw, ids)) for k, ids in search.heads.items()},
                common=sorted(map(raw, search.common)),
                residual=list(map(raw, ordered(source, search))),
                pages=[[page[0] not in delta.offered, list(map(raw, page))]
                       for page in delta.sender.cut.pages])


def counts(writers, rows):
    from discovery import discover
    source, sink = Replica(), Replica()
    symbolic, prefix = Replica(), Replica()
    history = list(typing(writers, writers))
    ids = []
    for i, (line, original) in enumerate(zip(rows, history, strict=True)):
        key, height, *deps = line.split()
        key = number(key)
        parents = tuple(map(number, deps))
        assert parents == tuple(sorted(ids[d] for d in original.parents))
        ids.append(key)
        frame = Copy(Op(key, parents))
        source.put(frame)
        symbolic.put(Copy(original))
        assert source.heights[key] == int(height)
        if i < 10_000:
            sink.put(frame)
            prefix.put(Copy(original))
    def cost(a, b):
        result = discover(a, b, Limit(256, 2 << 20))
        return [len(result.probes), sum(map(len, result.probes)),
                sum(1 for _ in ordered(a, result))]
    expected = {2: [13, 28, 16131], 5: [10, 86, 13091]}
    assert cost(symbolic, prefix) == expected[writers]
    return cost(source, sink)


def group_vector():
    """§7 production domain and S1 keys, independent of symbolic model IDs."""
    from hashlib import sha256

    digest = sha256(b"deve.sync.heads\0\xa5")
    for suffix, ids in [(1, (3, 9)), (2, (7,))]:
        digest.update(bytes([2, 0xa5]) + bytes([suffix]) * 31)
        digest.update(len(ids).to_bytes(8, "big"))
        for head in ids:
            digest.update(bytes([head]) * 32)
    return digest.hexdigest()


if __name__ == "__main__":
    if "--digest" in sys.argv:
        print(group_vector())
    elif "--schedule" in sys.argv:
        for writers in (2, 5):
            print("".join(o.author for o in typing(writers, writers)))
    else:
        output = {}
        data = {2: [], 5: []}
        for line in sys.stdin:
            if line.startswith("SMALL "):
                output["ledger"] = small(json.loads(line[6:]))
            if line.startswith("EDIT "):
                _, writers, row = line.split(maxsplit=2)
                data[int(writers)].append(row)
        assert "ledger" in output
        for writers, rows in data.items():
            output[str(writers)] = counts(writers, rows)
        print(json.dumps(output, indent=2, sort_keys=True))
