"""Independent truth tables, all small orders, every attainable summary."""
from collections import Counter, deque
from itertools import product

from ranges import EMPTY, answer, down, evidence, head_answer, merge, recover


def expected(worlds, query):
    possible = {bool(world & query) for world in worlds}
    if not possible:
        return "conflict"
    if len(possible) == 2:
        return "unknown"
    return "yes" if True in possible else "no"


def possibilities(n, allowed):
    """Close under observations by filtering possible complete assignments."""
    initial = frozenset(range(1 << n))
    todo = deque([initial])
    states = {initial: EMPTY}
    while todo:
        worlds = todo.popleft()
        for region, yes in product(allowed, (False, True)):
            smaller = frozenset(x for x in worlds if bool(x & region) == yes)
            value = merge(states[worlds], evidence(region, yes))
            if smaller not in states:
                states[smaller] = value
                todo.append(smaller)
            assert value == states[smaller]
    assert len(set(states.values())) == len(states)
    return states


def general(n, counts):
    regions = range(1 << n)
    states = possibilities(n, regions)
    for worlds, state in states.items():
        for query in regions:
            assert answer(state, query) == expected(worlds, query)
            counts["queries"] += 1
        for other, rhs in states.items():
            assert merge(state, rhs) == states[worlds & other]
            counts["pairs"] += 1
    return len(states)


def orders(n):
    seen = set()
    for edges in product(*(range(1 << i) for i in range(n))):
        past = []
        for i, row in enumerate(edges):
            # Forward-topological numbering, with self included.
            parents = [p for j, p in enumerate(past) if row & (1 << j)]
            value = 1 << i
            for p in parents:
                value |= p
            past.append(value)
        seen.add(tuple(past))
    return sorted(seen)


def principal(order, ideals, counts):
    n = len(order)
    mask = range(1 << n)
    tables = set()
    for neg, pos in product(mask, repeat=2):
        # Directly test every bit assignment on the original ranges.
        worlds = [x for x in mask if all(
            (not (neg & (1 << i)) or not (x & p)) and (not (pos & (1 << i)) or (x & p))
            for i, p in enumerate(order))]
        for p in ideals:
            assert head_answer(order, neg, pos, p) == expected(worlds, p)
            counts["principal_queries"] += 1
        if worlds:
            tables.add(tuple(expected(worlds, p) for p in order))
        counts["head_pairs"] += 1
    rank = {"no": 0, "unknown": 1, "yes": 2}
    monotone = {v for v in product(rank, repeat=n)
                if all(rank[v[i]] <= rank[v[j]] for j, p in enumerate(order)
                       for i in range(n) if p & (1 << i))}
    assert monotone == tables
    counts["isotone"] += len(tables)
    return len(tables)


def all_orders(n, counts):
    for order in orders(n):
        ideals = [s for s in range(1 << n) if down(order, s) == s]
        states = possibilities(n, ideals)
        for worlds, state in states.items():
            oracle = {p: expected(worlds, p) for p in ideals}
            assert recover(order, ideals, oracle) == state
            counts["ideal_states"] += 1
        total = principal(order, ideals, counts)
        if all(p == 1 << i for i, p in enumerate(order)):
            assert total == 3**n
        if all(p == (2 << i) - 1 for i, p in enumerate(order)):
            assert total == (n + 1) * (n + 2) // 2
        counts["orders"] += 1


def examples():
    a, b, both = 1, 2, 3
    order = (a, both)
    ideals = (0, a, both)

    def static(s):
        return tuple(answer(s, q) for q in ideals)

    # A positive over two alternatives and a negative on one can force the other.
    union, not_b = evidence(both, True), evidence(b, False)
    assert answer(union, a) == answer(not_b, a) == "unknown"
    assert answer(merge(union, not_b), a) == "yes"
    assert answer(merge(union, evidence(b, True)), a) == "unknown"
    assert merge(union, evidence(both, False)) is None
    assert answer(union, b) == "unknown"  # {b} is not a downset here

    # Static downset queries cannot distinguish these two before the update.
    assert static(EMPTY) == static(not_b)
    not_a = evidence(a, False)
    assert static(not_a) != static(merge(not_b, not_a))

    # Negative-only point updates and downset queries cannot always tell apart
    # two distinct world sets, even if contradictions can be observed.
    x = evidence(a, True)
    y = merge(x, not_b)
    for q in range(4):
        assert static(merge(x, evidence(q, False))) == static(merge(y, evidence(q, False)))
    assert merge(x, evidence(b, True)) is not None
    assert merge(y, evidence(b, True)) is None

    # Identical boundary truth tables on the two principal ideals of an
    # antichain need not determine the answer on its union.
    assert [answer(EMPTY, p) for p in (a, b)] == [answer(union, p) for p in (a, b)]
    assert answer(EMPTY, both) != answer(union, both)


def packets():
    # One affirmative on a join, two exact exclusions, and alternative
    # packages. Artificial costs are per package, including all its claims.
    # Bit 0 is the target, bit 1 the other branch, bit 2 the joining window.
    offers = [(2, [(7, True)]), (1, [(2, False)]), (1, [(4, False)]),
              (7, [(1, True)]), (4, [(6, False)]), (5, [(7, True), (6, False)])]
    records = []
    for selected in range(1 << len(offers)):
        cost, neg, pos, obs = 0, 0, [], []
        for i, (weight, facts) in enumerate(offers):
            if selected & (1 << i):
                cost += weight
                obs.extend(facts)
        for region, yes in obs:
            if yes:
                pos.append(region)
            else:
                neg |= region
        worlds = [x for x in range(8) if all(bool(x & r) == y for r, y in obs)]
        assert worlds  # The six packages are consistent in this fixture.
        for q in range(8):
            no = (q & ~neg) == 0
            yes = any((a & ~q & ~neg) == 0 for a in pos)
            assert (yes, no) == (expected(worlds, q) == "yes", expected(worlds, q) == "no")
        if expected(worlds, 1) == "yes":
            records.append((cost, selected))
    assert min(records) == (4, 0b000111)
    minimal = sorted((cost, mask) for cost, mask in records
                     if not any(m != mask and (m & ~mask) == 0 for _, m in records))
    assert minimal == [(4, 7), (5, 32), (6, 17), (7, 8)]
    print("minimal yes certificates (cost, packet mask)", minimal)


def correlated():
    # Order and data are irrelevant here. A world is an arbitrary truth
    # vector on three questions. Permit every possible correlation law.
    checks = 0
    for legal in range(1, 256):
        by_answers = {}
        for claims in product((None, False, True), repeat=3):
            models = frozenset(x for x in range(8) if legal & (1 << x)
                               and all(v is None or bool(x & (1 << i)) == v
                                       for i, v in enumerate(claims)))
            key = tuple(expected(models, 1 << i) for i in range(3))
            assert by_answers.setdefault(key, models) == models
            checks += 1
    print("correlated truth tables", checks)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    examples()
    packets()
    correlated()
    stats = Counter()
    for size in range(5):
        total = general(size, stats)
        all_orders(size, stats)
        print("events", size, "normalized states including conflict", total)
    print(dict(stats))
