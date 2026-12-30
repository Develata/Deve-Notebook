"""Finite controls for the boundary between dependency height two and three."""
from collections import Counter
from functools import cache
from itertools import combinations, product


def bits(mask):
    while mask:
        yield (mask & -mask).bit_length() - 1
        mask &= mask - 1


def column(i, n):
    # Truth table for the i-th bit of every assignment, starting at zero.
    if n < 3:
        return sum(1 << k for k in range(1 << n) if k >> i & 1)
    if i < 3:
        block = bytes([(170, 204, 240)[i]])
    else:
        size = 1 << (i - 3)
        block = bytes(size) + bytes([255]) * size
    return int.from_bytes(block * ((1 << (n - 3)) // len(block)), "little")


@cache
def forms(xs):
    if len(xs) == 1:
        return {xs[0]}
    found = set()
    for mask in range(1, (1 << len(xs)) - 1, 2):
        left = tuple(x for i, x in enumerate(xs) if mask >> i & 1)
        right = tuple(x for i, x in enumerate(xs) if not mask >> i & 1)
        for x in forms(left):
            for y in forms(right):
                found.update((x & y, x | y))
    return found


def reduced(table, neg, above):
    full = (1 << len(above)) - 1

    def success(drop):
        return table >> (full ^ drop) & 1

    maxima = sum(1 << i for i, top in enumerate(above) if not top)
    for i in bits(maxima):
        if success(1 << i):
            return 1 << i
    pool = maxima
    while pool:
        gains = sum(1 << j for j in bits(neg) if not above[j] & ~pool)
        next_pool = sum(1 << i for i in bits(pool) if success((1 << i) | gains))
        if next_pool == pool:
            return pool | gains
        pool = next_pool
    return 0


def examples():
    # Loss of BOTH maxima permits losing their negative prerequisite.
    # The fourth variable stays necessary.
    w, x, y, z = [column(i, 4) for i in range(4)]
    formula = z & ((x & y) | ~w)
    assert reduced(formula, 1, [6, 0, 0, 0]) == 7
    # Losing just x cannot unlock w if y must remain.
    assert reduced(z & y & (x | ~w), 1, [6, 0, 0, 0]) == 0
    # Losing a lower positive would remove the only remaining justification.
    assert reduced(z & y & (x | w), 0, [2, 0, 0, 0]) == 2


def two():
    examples()
    n = 4
    full = (1 << n) - 1
    legal = {}
    # i -> j means retaining j requires i. Forbid a middle vertex.
    for above in product(range(1 << n), repeat=n):
        if any(above[j] for row in above for j in bits(row)):
            continue
        valid = [mask for mask in range(1, full + 1)
                 if all(above[j] & mask == above[j] for j in bits(mask))]
        legal[above] = valid
    totals = Counter()
    all_bits = (1 << (1 << n)) - 1
    for signs in product((0, -1, 1), repeat=n):
        if not any(signs):
            continue
        neg = sum(1 << i for i, s in enumerate(signs) if s == -1)
        leaves = tuple(column(i, n) ^ (all_bits if s == -1 else 0)
                       for i, s in enumerate(signs) if s)
        for table in forms(leaves):
            if table & 1 or not table >> full & 1:
                continue
            for above, valid in legal.items():
                successes = {drop for drop in valid if table >> (full ^ drop) & 1}
                witness = reduced(table, neg, above)
                assert (witness in successes) if successes else witness == 0
                totals["tables"] += 1
                totals["minimal"] += not successes
                totals["joint_only"] += bool(successes) and all(d.bit_count() > 1 for d in successes)
    assert totals["joint_only"] and totals["minimal"]
    print("height two", len(legal), dict(totals))


def replay(clauses, width, at, shared):
    """Propagate activation DOWN a graph of actual target edges using bit columns."""
    old = [()]
    goals = {}

    def add(*targets):
        assert len(targets) <= (2 if shared else 1)
        old.append(targets)
        return len(old) - 1

    def combine(rows):
        if len(rows) == 1:
            return rows[0]
        assert shared
        mid = len(rows) // 2
        both = add(combine(rows[:mid]), combine(rows[mid:]))
        return add(both)

    for c in clauses:
        deny = add(0)
        for v in c:
            target = add(add(deny)) if v > 0 else add(deny)
            goals.setdefault(abs(v), []).append(target)
    offers = [(k, combine(rows)) for k, rows in goals.items()]
    live = [(1 << (1 << width)) - 1] * len(old)
    for name, slot in offers:
        live[slot] &= ~at(name)
    for j in reversed(range(1, len(old))):
        for parent in old[j]:
            live[parent] &= ~live[j]
        live[j] = 0
    return live[0]


def triples(psi):
    # Each occurrence gets a chain a < b < c, with literals -a, +/-b, c.
    names = []
    rows = []
    for clause in psi:
        row = []
        for literal in clause:
            names.append(abs(literal))
            b = len(names) * 3 - 1
            row.append(b if literal > 0 else -b)
        rows.append(row)
    for v in sorted(set(names)):
        firsts = [3 * i + 1 for i, label in enumerate(names) if label == v]
        for here, there in zip(firsts, firsts[1:] + firsts[:1]):
            rows.append([-here, there + 2])
    assert sorted(abs(x) for row in rows for x in row) == list(range(1, 3 * len(names) + 1))
    return rows, names


def picked(label, width):
    i, part = divmod(label - 1, 3)
    lo, hi = column(2 * i, width), column(2 * i + 1, width)
    # Prefix length in {0,1,2,3}, given by the two bits hi:lo.
    return (lo | hi, hi, lo & hi)[part]


def compare(n, phi, chained):
    y, z = n + 1, n + 2
    psi = [(z,), *((-y, j) for j in range(1, y)), *((y, *clause) for clause in phi)]
    # Independent reference. The all-ones assignment and one proper set per model of phi.
    valid = [(1 << z) - 1]
    for choice in range(1 << n):
        if all(any(bool(choice >> (abs(v) - 1) & 1) == (v > 0) for v in c) for c in phi):
            valid.append(choice | (1 << (z - 1)))
    if not chained:
        actual = replay(psi, z, lambda k: column(k - 1, z), True)
        assert actual == sum(1 << x for x in valid)
        return 1 << z
    rows, names = triples(psi)
    width = len(names) * 2

    actual = replay(rows, width, lambda k: picked(k, width), False)
    answer = 0
    for choice in valid:
        expected = sum(3 << (2 * i) for i, owner in enumerate(names)
                       if choice & (1 << (owner - 1)))
        answer |= 1 << expected
    assert actual == answer
    return 1 << width


def three():
    for i in range(3):
        for k in range(1 << 6):
            prefix = (k >> (2 * i)) & 3
            for pos in range(3):
                actual = picked(3 * i + pos + 1, 6) >> k & 1
                assert actual == (pos < prefix)
    counts = Counter()
    for n in (1, 2, 3):
        clauses = list(product(*[(i, -i) for i in range(1, n + 1)]))
        examples = [s for k in range(3) for s in combinations(clauses, k)]
        examples.append(((1,), (-1,)))
        for phi in examples:
            counts["shared"] += compare(n, phi, False)
            counts["shared_forms"] += 1
            if 1 + 2 * n + sum(len(c) + 1 for c in phi) <= 11:
                counts["chains"] += compare(n, phi, True)
                counts["chain_forms"] += 1
    print("height three and shared controls", dict(counts))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    two()
    three()
