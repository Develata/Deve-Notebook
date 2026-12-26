"""Count messages' contents for one missing tail, without timings or a network."""

import random
import sys
from pathlib import Path

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from delta import Delta
from exchange import Exchange, Limit
from replica import Copy, Op, Replica


def cost(session):
    pages = ids = bodies = 0
    while not session.done:
        request = session.request()
        pages += 1
        if not request.direct:
            ids += len(session.sender.cut.pages[request.number])
        bodies += len(request.ids)
        session.deliver(session.sender.serve(request))
    return pages, ids, bodies


def probe(n):
    limit = Limit(173, 127 * 1024)
    rng = random.Random(1)
    source, old, new = Replica(), Replica(), Replica()
    false = set()
    for i in range(n):
        frame = Copy(Op(i, (i - 1,) if i else (), weight=200))
        source.put(frame)
        if i < n - 1:
            old.put(frame)
            new.put(frame)
        if rng.random() < 0.01:
            false.add(i)

    before = cost(Exchange(source, old, limit, lambda k: k in old.kept or k in false))
    delta = Delta(source, new, limit)
    after = cost(delta)
    assert old.heights == new.heights == source.heights
    return (n, *before, *after, len(delta.candidates),
            sum(map(len, delta.search.heads.values())),
            sum(map(len, delta.search.probes)), len(delta.search.probes),
            len(delta.summary.bits))


if __name__ == "__main__":
    print("N old_pages old_IDs old_bodies pages IDs bodies slots heads probes rounds Bloom_B")
    for size in (1000, 4000, 16000):
        print(*probe(size))
