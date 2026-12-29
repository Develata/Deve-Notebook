"""Independent witnesses for the small-group claims. Tiny truth tables only."""
from collections import Counter
from functools import cache
from itertools import combinations, product

from refine import bits


def columns(n):
    all_bits = (1 << (1 << n)) - 1
    return tuple((all_bits // ((1 << (1 << i)) + 1)) << (1 << i) for i in range(n))


@cache
def forms(leaves):
    """All AND/OR trees, with positive and negative occurrences independent."""
    if len(leaves) == 1:
        return frozenset(leaves)
    result = set()
    # First leaf on the left removes only symmetric partitions.
    for mask in range(1, (1 << len(leaves)) - 1, 2):
        left = tuple(x for i, x in enumerate(leaves) if mask >> i & 1)
        right = tuple(x for i, x in enumerate(leaves) if not mask >> i & 1)
        for a in forms(left):
            for b in forms(right):
                result.add(a & b)
                result.add(a | b)
    return frozenset(result)


def smaller(truth, mixed, n):
    # Low n bits are the values of positive leaves, high n of negative leaves.
    full = (1 << n) - 1
    for i in range(n):
        lost = 1 << i
        if truth >> ((full ^ lost) | (lost << n)) & 1:
            return lost
    pool = mixed
    while pool:
        remain = sum(1 << i for i in bits(pool)
                     if truth >> ((full ^ (1 << i)) | (pool << n)) & 1)
        if remain == pool:
            return pool
        pool = remain
    return 0


def twice():
    n = 3
    full = (1 << n) - 1
    variables = columns(2 * n)
    counts = Counter()
    # (positive multiplicity, negative multiplicity). The variables are named.
    choices = ((0, 0), (1, 0), (0, 1), (2, 0), (1, 1), (0, 2))
    for usage in product(choices, repeat=n):
        leaves = tuple(variables[i + sign * n]
                       for i, pair in enumerate(usage)
                       for sign, k in enumerate(pair) for _ in range(k))
        if not leaves:
            continue
        mixed = sum(1 << i for i, pair in enumerate(usage) if pair == (1, 1))
        for truth in forms(leaves):
            if not truth >> full & 1 or truth >> (full << n) & 1:
                continue
            actual = {drop for drop in range(1, full + 1)
                      if truth >> ((full ^ drop) | (drop << n)) & 1}
            witness = smaller(truth, mixed, n)
            assert (witness in actual) if actual else witness == 0
            counts["functions"] += 1
            counts["minimal"] += not actual
            counts["joint_only"] += bool(actual) and min(x.bit_count() for x in actual) > 1
    assert counts["joint_only"]
    print("two items", dict(counts))


def expand(n, formula):
    # One new variable for each occurrence, cyclic implications for equality.
    y, z = n + 1, n + 2
    clauses = [(z,), *((-y, i) for i in range(1, n + 1)), *((y, *c) for c in formula)]
    split = []
    owners = []
    for clause in clauses:
        renamed = []
        for literal in clause:
            owners.append(abs(literal))
            renamed.append(len(owners) * (1 if literal > 0 else -1))
        split.append(tuple(renamed))
    for source in set(owners):
        group = [i + 1 for i, x in enumerate(owners) if x == source]
        if len(group) > 1:
            split.extend((-a, b) for a, b in zip(group, group[1:] + group[:1]))
    return split, owners


def replay(clauses, size):
    # A fixed refusal for each clause. Each listed cancellation has ONE target.
    # A name can select several distinct final cancellations simultaneously.
    target = [None]
    offers = []
    for clause in clauses:
        refusal = len(target)
        target.append(0)
        for literal in clause:
            if literal > 0:
                target.append(refusal)
                target.append(len(target) - 1)
            else:
                target.append(refusal)
            offers.append((abs(literal) - 1, len(target) - 1))
    assert max(Counter(i for i, _ in offers).values()) <= 3
    full = (1 << (1 << size)) - 1
    variables = columns(size)
    live = [full] * len(target)
    for i, t in offers:
        live[t] &= ~variables[i]
    for j in reversed(range(1, len(target))):
        live[target[j]] &= ~live[j]
    return live[0]


def check_formula(n, formula):
    split, owners = expand(n, formula)
    h = len(owners)
    answer = replay(split, h)
    # The reference builds ONLY satisfying complete assignments for the
    # unsplit formula, then maps those assignments to cloned input names.
    reference = 1 << ((1 << h) - 1)
    for a in range(1 << n):
        if all(any(bool(a >> (abs(v) - 1) & 1) == (v > 0) for v in c) for c in formula):
            labels = a | (1 << (n + 1))  # y=0 and z=1
            mask = sum(((labels >> (old - 1)) & 1) << i for i, old in enumerate(owners))
            reference |= 1 << mask
    assert answer == reference, (n, formula)
    return 1 << h, reference.bit_count() == 1


def three():
    trials = checked = minimal = 0
    for n in (1, 2, 3):
        # Signed clauses use one selected sign of each of n variables.
        literals = [(i, -i) for i in range(1, n + 1)]
        clauses = tuple(product(*literals))
        for width in range(3):
            for f in combinations(clauses, width):
                assignments, only = check_formula(n, f)
                trials += 1
                checked += assignments
                minimal += only
    # Eight further cases where all three variables occur. A forced
    # contradiction should leave only the all-present support.
    for z in product(*[(i, -i) for i in range(1, 4)]):
        assignments, only = check_formula(3, ((1,), (-1,), z))
        assert only
        trials += 1
        checked += assignments
        minimal += only
    assert minimal and minimal < trials
    print("three items", dict(formulas=trials, subsets=checked, minimal=minimal))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    twice()
    three()
