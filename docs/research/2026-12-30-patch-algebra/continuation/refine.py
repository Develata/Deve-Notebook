"""All compatible histories vs point probes after a label split. No oracle sharing."""
from collections import Counter, defaultdict
from itertools import combinations, product


def bits(word):
    while word:
        low = word & -word
        yield low.bit_length() - 1
        word ^= low


def scanned(g, outputs, row):
    return outputs | sum(1 << v for v, parents in enumerate(g) if parents & row)


def bounds(g, outputs, count, reports, live):
    # reports fixes entire cones, not point masks on every vertex.
    lower = upper = 0
    for x in range(len(g)):
        free = (1 << count) - 1
        requirements = []
        for names, row in reports:
            if row >> x & 1:
                free &= ~names
            elif scanned(g, outputs, row) >> x & 1:
                requirements.append(names)
        if any(not q & free for q in requirements):
            raise ValueError("inconsistent rows")
        lower |= int(not live & free) << x
        upper |= int(all(q & free & ~live for q in requirements)) << x
    return lower, upper


def probe(g, outputs, lower, upper, read):
    decided = current = 0
    while pending := scanned(g, outputs, current) & ~decided:
        bit = pending & -pending
        decided |= bit
        if lower & bit or ((upper & bit) and read(bit)):
            current |= bit
    return current


def oracle(g, outputs, allowed):
    # Compute the cone via transitive closure, independent of scanned.
    connected = []
    for x, parents in enumerate(g):
        seen = 1 << x
        for p in bits(parents):
            seen |= connected[p]
        connected.append(seen if allowed >> x & 1 else 0)
    return sum(1 << x for x, targets in enumerate(connected) if outputs & targets)


def observe(g, outputs, allowed, test):
    live = allowed & test
    for x in reversed(range(len(g))):
        if live >> x & 1:
            live &= ~g[x]
    return live & outputs


def all_cases(g, outputs, count, menus):
    n = len(g)
    width = 1 << n
    worlds = range(1 << count)
    rows = [oracle(g, outputs, m) for m in range(width)]
    responses = [tuple(observe(g, outputs, m, t) for t in range(width))
                 for m in range(width)]
    # Directly replay each names-to-vertices assignment for every possible test.
    raw = set()
    for masks in product(range(width), repeat=count):
        allowed = [width - 1]
        for i, m in enumerate(masks):
            allowed.extend(x & ~m for x in allowed[:1 << i])
        raw.add(tuple(allowed))
    assert len(raw) == width ** count
    stats = Counter()
    for menu in menus:
        compatible = defaultdict(set)
        for history in raw:
            signature = tuple((q, rows[history[q]]) for q in menu)
            compatible[signature].add(history)
        for live in worlds:
            closure = 0
            for q in menu:
                if q & live == q:
                    closure |= q
            universal = True
            for signature, histories in compatible.items():
                possible = {h[live] for h in histories}
                low, high = bounds(g, outputs, count, signature, live)
                assert possible == {m for m in range(width) if m & low == low and m & high == m}
                unique = len({responses[m] for m in possible}) == 1
                assert unique == (rows[low] == rows[high])
                universal &= unique
                stats["queries"] += 1
                stats["resolved"] += unique
                stats["extra"] += unique and closure != live
                for m in possible:
                    seen = []

                    def read(bit):
                        assert bit not in seen
                        seen.append(bit)
                        return m & bit

                    got = probe(g, outputs, low, high, read)
                    assert got == rows[m]
                    required = (high ^ low) & scanned(g, outputs, got)
                    assert sum(seen) == required
                    # Brute force every possible yes/no certificate. Exactly
                    # the supersets of required exclude every different answer.
                    different = [m ^ z for z in possible if responses[m] != responses[z]]
                    for queries in range(width):
                        assert all(queries & d for d in different) == (required & ~queries == 0)
                    stats["certificates"] += width
                    stats["probes"] += len(seen)
            assert universal == (closure == live)
            stats["structural"] += 1
    return stats


def examples():
    # Knowing only the empty test and the joint A,B test. The same new
    # selection can be fully determined, or need one more point.
    assert bounds((0,), 1, 2, [(0, 1), (3, 1)], 1) == (1, 1)
    assert bounds((0,), 1, 2, [(0, 1), (3, 0)], 1) == (0, 1)
    # Node 1 was not inspected when the output itself was disabled.
    assert bounds((0, 1), 1, 2, [(0, 3), (1, 0)], 1) == (0, 2)
    # C cannot be inferred by taking a raw intersection of the rows.
    g = (0, 1, 1, 6)
    low, high = bounds(g, 1, 2, [(1, 11), (2, 13)], 3)
    assert oracle(g, 1, low) == oracle(g, 1, high) == 1
    try:
        bounds((0,), 1, 2, [(1, 0), (3, 1)], 1)
    except ValueError:
        pass
    else:
        raise AssertionError("inconsistent evidence accepted")


def check():
    examples()
    stats = Counter()
    # All families of 0..3 nonempty subsets of three names. The empty test
    # would always return C(V) and is omitted. A permanent name can be
    # included among the three by requiring all queries to retain it.
    menus = [s for i in range(4) for s in combinations(range(1, 8), i)]
    for n in range(1, 4):
        for g in product(*(range(1 << x) for x in range(n))):
            for out in (range(1, 1 << n) if n < 3 else [1, 5]):
                stats += all_cases(g, out, 3, menus)
    print("new selections", dict(stats))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    check()
