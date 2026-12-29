"""Exhaustive small text histories. Bit i denotes event i, in topological order."""
from collections import Counter
from itertools import combinations_with_replacement, product


def subsets(x):
    y = x
    while True:
        yield y
        if not y:
            return
        y = (y - 1) & x


def sub(x, y):
    return not x & ~y


def before(parents):
    result = []
    for i, row in enumerate(parents):
        past = row
        for j in range(i):
            if row >> j & 1:
                past |= result[j]
        result.append(past)
    return result


def instances(past, reach, stats):
    n = len(past)
    all_events = (1 << n) - 1
    closed = [s for s in subsets(all_events)
              if all(sub(p, s) for i, p in enumerate(past) if s >> i & 1)]
    # Oracle: evaluate the definition at every closed set, whether or not
    # a donor actually offered that particular start.
    safe = {v: [s for s in closed if sub(s, v)
                and all(sub(s, p) and not s & reach[i]
                        for i, p in enumerate(past) if (v & ~s) >> i & 1)]
            for v in closed}
    devices = [(v, s) for v in closed for s in safe[v]]
    for group in combinations_with_replacement(devices, 3):
        (a, x), (b, y), (c, z) = group
        h = a | b | c
        originals = (a & ~x) | (b & ~y) | (c & ~z)
        missing = h & ~originals
        sols = [s for s in safe[h] if all(sub(s, cut) for _, cut in group)
                and sub(h & ~s, originals)]
        common = x & y & z
        assert sub(common, missing)
        assert sols == ([missing] if sub(missing, common) else [])
        for _, cut in group:
            if not any(d != cut and sub(d, cut) for _, d in group):
                assert sub(cut, missing)
        if sols:
            assert missing in (x, y, z)
        hub = any(all(sub(vv, v) and sub(s, history) for history, vv in group)
                  for v, s in group)
        assert not hub or sols
        stats["triples"] += 1
        stats["works"] += bool(sols)
        stats["no_hub_but_works"] += bool(sols) and not hub
        stats["intersection_unsafe"] += common not in safe[h]
    # A partial transfer may give arbitrary subsets of valid starts and
    # verified originals. Missing originals need not form a downset.
    starts = safe[all_events]
    for mask in range(1 << len(starts)):
        eligible = [s for i, s in enumerate(starts) if mask >> i & 1]
        for have in subsets(all_events):
            solutions = [s for s in eligible if sub(all_events & ~s, have)]
            missing = all_events & ~have
            if eligible:
                top = max(eligible, key=int.bit_count)
                assert all(sub(s, top) for s in eligible)
                assert bool(solutions) == sub(missing, top)
                stats["count_wrong"] += not solutions and missing.bit_count() <= top.bit_count()
            else:
                assert not solutions
            stats["partial"] += 1


def review():
    checks = 0
    # Values outside known are unconstrained. All completions are tested.
    for n in range(6):
        universe = (1 << n) - 1
        for past, known in product(range(1 << n), repeat=2):
            for yes in subsets(known):
                possible = {bool((yes | extra) & past) for extra in subsets(universe & ~known)}
                assert (possible == {True}) == bool(yes & past)
                assert (possible == {False}) == (sub(past, known) and not yes & past)
                checks += 1
    return checks


def main():
    stats = Counter()
    for n in range(5):
        for edges in product(*(list(range(1 << i)) for i in range(n))):
            past = before(edges)
            stats["dags"] += 1
            # Abstract ancestor subsets include more than valid text controls.
            for reach in product(*(subsets(x) for x in past)):
                stats["graphs_with_reach"] += 1
                instances(past, reach, stats)
    print(dict(stats))
    print("independent review questions", review())


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    main()
