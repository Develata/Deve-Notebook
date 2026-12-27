"""Finite checks of D114 work. Run with gtimeout 55s python3 -B check.py."""

import random
from collections import Counter
from itertools import combinations
from math import log

from histories import (History, dense_lists, false_candidates, line, many_keys, nested,
                       random_history, separated, three_chains)
from model import Covers, Graph, Text, alternatives, cascade, prefix


def check(h, audit=False, limit=None):
    g = Graph(h)
    tree = Covers(g, False, limit).cost
    text = Text(Covers(g, True, limit), audit=audit).cost
    other = alternatives(g)
    u = len(g.cover)
    ceiling = g.targets + sum(1 + len(g.keys[h[i].key]) for i in g.cover)
    cascades = sum(i*i + 2*i + 2 for i in range(g.n))
    assert tree["q"] <= ceiling and text["q"] <= ceiling
    assert tree["visits"] <= g.edges*u
    assert text["propagations"] <= cascades
    assert text["entries"] <= (g.c + g.targets)*cascades
    assert text["visits"] <= g.edges * text["reads"]
    for cost in (tree, text):
        assert cost["shared_q"] <= cost["q"]
        assert cost["cover_bytes"] <= 256*u
    return g, tree, text, other


def diamond():
    h = History()
    h.put(key=0)
    h.put(parents=[0], key=0)
    h.put(parents=[0], key=0)
    h.put("U", [1, 2], 0)
    g, _, _, alt = check(h, audit=True)
    assert g.c == 3 and alt["fallback"] == 1 and not alt["certified"]


def deliveries():
    rng = random.Random(114)
    special = [nested(3), three_chains(9), dense_lists(6), false_candidates(10),
               separated(4), line(65, 3, True)]
    cases = special + [random_history(rng, rng.randrange(8, 27)) for _ in range(96)]
    totals = Counter()
    for h in cases:
        stable = None
        for order in (h, h.shuffled(rng), h.shuffled(rng)):
            for cap in (None, 0, 3):
                g = check(order, audit=True, limit=cap)[0]
                if stable is None:
                    stable = g.stable()
                assert stable == g.stable()
                totals.update(loads=1, covers=len(g.cover), pairs=g.c)
    print("Deliveries x limits, both kernels and all alternatives", dict(totals))


def exact(k, b, w, rounds):
    g, tree, text, _ = check(nested(k, b, w, rounds))
    d = w*w + 2*w - 1 if w else 0
    s = k + k*(k+1)//2
    crosses = rounds * (k + (k % 2) + rounds + 1)
    reads = (k+2+crosses)*s + 2*k*rounds
    assert (g.n, g.edges, g.targets, g.c) == (
        b+4*k+2*rounds+1+2*w, b+5*k+3*rounds-2+d, 2*k-1, b*k)
    assert tree["q"] == text["q"] == k*(b+4)-2
    assert tree["groups"] == text["groups"] == 1
    assert tree["visits"] == (b+k+d)*(k//2)
    assert text["reads"] == reads
    assert text["visits"] == (b+k+d)*reads
    assert text["entries"] == b*(reads+2*k) + k*k*(k+2+crosses)
    return tree, text


def families(k):
    for fork in (False, True):
        _, a, b, _ = check(line(k, k, fork))
        assert a["q"] == (k*k+k-1 if fork else k)
        assert b["q"] == (k-1 if fork else 0)
        assert b["entries"] == (3*k-1 if fork else 2*k)*k
        assert b["prep_flips"] == (2*k-1 if fork else 1)*k
        assert b["effect_flips"] == k
        assert a["visits"] == b["visits"] == 0
        yield ("siblings" if fork else "line") + " L", 2, b["entries"]
    g, a, b, _ = check(false_candidates(k))
    assert g.c == k and a["q"] == b["q"] == k*k+k-1
    yield "misses Q", 2, a["q"]
    g, a, _, alt = check(many_keys(k))
    assert alt["word_ops"] == alt["column_ops"] == k*(4*k-1)
    yield "many keys words", 2, alt["word_ops"]
    g, a, b, _ = check(dense_lists(k))
    assert a["reverse_shifts"] == k*k*(k-1)//2
    before = prefix(g.n-1)
    heap = [cascade(g, before, g.n-1, once) for once in (False, True)]
    assert [x[1] for x in heap] == [k*k+k, 2*k]
    assert [x[2] for x in heap] == [k*k, 2*k-1]
    yield "reverse shifts", 3, a["reverse_shifts"]
    yield "heap pushes", 2, heap[0][1]
    yield "unique pushes", 1, heap[1][1]
    g, a, b, alt = check(three_chains(k, extend=True))
    assert a["q"] == b["q"] == 12*k*k + 3*k - 2
    assert a["shared_q"] == a["q"] and b["groups"] == k
    assert g.c == 8*k*k and alt["chains"] == 3
    yield "three chains V", 5, b["visits"]
    yield "three chains ranks", 1, alt["column_ops"]
    a, b = exact(k, 65, 0, 0)
    yield "no rebuild V", 4, b["visits"]
    a, b = exact(k, 65, 0, k)
    yield "rebuild reads", 4, b["reads"]
    yield "sparse V", 5, b["visits"]
    yield "tree sparse V", 2, a["visits"]
    a, b = exact(k, 65, k, k)
    yield "dense V", 6, b["visits"]
    yield "tree dense V", 3, a["visits"]
    _, b = exact(k, 8*k, 0, k)
    yield "large cover L", 5, b["entries"]


def blocks(m):
    g, a, b, alt = check(separated(m))
    assert g.c == (m-1)**2*m*m and a["groups"] == b["groups"] == (m-1)**2
    assert min((x ^ y).bit_count() for x, y in combinations(g.cover.values(), 2)) == m*m//2
    assert alt["additions"] >= g.c//2
    assert alt["certified"] == (m-1)**2 and alt["nodes"] <= 2*g.n + g.edges
    yield "parity union nodes", 2, alt["nodes"]
    yield "parity patches", 4, alt["additions"]
    yield "parity rank work", 3, alt["column_ops"]


def fit(sample, sizes):
    # OLS slope, with intercept, on log(size) and log(count).
    x = list(map(log, sizes))
    dx = [t-sum(x)/len(x) for t in x]
    print("sizes", *sizes)
    for row in zip(*(sample(k) for k in sizes), strict=True):
        name, degree, _ = row[0]
        assert all(r[:2] == (name, degree) for r in row)
        values = [r[2] for r in row]
        slope = sum(d*log(v) for d, v in zip(dx, values))/sum(d*d for d in dx)
        print(f"{name:20} {degree} {slope:.3f}", *values)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("This suite needs assertions")
    diamond()
    deliveries()
    for k in (2, 3, 9):
        for w in (0, 1, k):
            exact(k, 65, w, k)
    fit(families, [12, 24, 48])
    fit(blocks, [4, 8, 16])
    print("OK")
