"""Check safe prefixes, atomic retention and a review witness. Python stdlib only.
Inputs to the fast scan are simple topologically indexed DAGs of admitted text
events. Parent indices start at 0. A prefix of length k includes indices < k.
"""
from collections import Counter, defaultdict, deque
from itertools import product


def starts(parents, ops, cap):
    """Sparse scan. Does not construct reachability or transitive control sets."""
    n = len(parents)
    assert len(ops) == n and 0 <= cap <= n
    head, root, bridge, banned = ([0] * (n + 2) for _ in range(4))

    def add(row, lo, hi):
        if lo < hi:
            row[lo] += 1
            row[hi] -= 1

    first_child = [n + 1] * n
    for j, ps in enumerate(parents):
        for i in ps:
            first_child[i] = min(first_child[i], j + 1)
    earliest = {}
    for j, ps in enumerate(parents):
        last = max(ps, default=-1) + 1
        add(head, j+1, first_child[j])
        add(root, last, j+1)
        for i in ps:
            add(bridge, last, first_child[i])
        kind, target = ops[j]
        if kind == "p":
            earliest.setdefault(target, j+1)
        elif kind == "u":
            add(banned, earliest[target], j+1)
        else:
            assert kind == "r" and target
            for i in target:
                add(banned, i+1, j+1)
    h = r = e = stop = 0
    good = []
    for k in range(cap+1):
        h += head[k]
        r += root[k]
        e += bridge[k]
        stop += banned[k]
        if e == h * r and not stop:
            good.append(k)
    return good


def retained(allowed, widths, ceilings, groups, floors=None):
    """Return greatest lengths and a reason chain for every excluded position.
    A position (d,i) means that the first i events have gone, with i >= 1.
    The caller has verified that all groups and local lists are complete.
    """
    assert len(allowed) == len(widths) == len(ceilings)
    assert all(0 in a for a in allowed)
    reverse, why = defaultdict(list), {}
    for d, n in enumerate(widths):
        for i in range(1, n+1):
            if i > 1:
                reverse[d, i-1].append((d, i))
            if i > ceilings[d] or (i == n and i not in allowed[d]):
                why[d, i] = None
            elif i not in allowed[d]:
                reverse[d, i+1].append((d, i))
    for group in groups:
        for x in group[1:]:
            reverse[x].append(group[0])
            reverse[group[0]].append(x)
    queue = deque(why)
    while queue:
        p = queue.popleft()
        for q in reverse[p]:
            if q not in why:
                why[q] = p
                queue.append(q)
    top = tuple(sum((d, i) not in why for i in range(1, n+1)) for d, n in enumerate(widths))
    if floors is not None and any(a > b for a, b in zip(floors, top, strict=True)):
        return None, why
    return top, why


def subsets(xs):
    xs = tuple(xs)
    for mask in range(1 << len(xs)):
        yield tuple(x for i, x in enumerate(xs) if mask & (1 << i))


def pasts(parents):
    reach = []
    for j, ps in enumerate(parents):
        reach.append({j}.union(*(reach[p] for p in ps)))
    return reach


def histories(past, given=()):
    """Enumerate valid abstract operations with two possible keys."""
    j = len(given)
    if j == len(past):
        yield given
        return
    before = past[j] - {j}
    for key in (0, 1):
        yield from histories(past, given + (("p", key),))
        if any(given[i] == ("p", key) for i in before):
            yield from histories(past, given + (("u", key),))
    for ts in subsets(i for i in sorted(before) if given[i][0] != "p"):
        if ts:
            yield from histories(past, given + (("r", ts),))


def by_definition(past, ops):
    reach = []
    for j, (kind, t) in enumerate(ops):
        if kind == "p":
            reach.append(set())
        elif kind == "u":
            reach.append({i for i in past[j] if ops[i] == ("p", t)})
        else:
            reach.append(set().union(*(reach[i] for i in t)))
    return [k for k in range(len(ops)+1)
            if all(set(range(k)) <= past[j] and set(range(k)).isdisjoint(reach[j])
                   for j in range(k, len(ops)))]


def scan_cases():
    stats = Counter()
    for n in range(7):
        for parents in product(*(tuple(subsets(range(j))) for j in range(n))):
            stats["dags"] += 1
            past = pasts(parents)
            primaries = (("p", 0),) * n
            critical = starts(parents, primaries, n)
            # No prefix restriction in the oracle. Include empty/full cuts.
            cuts = [set(c) for c in subsets(range(n))
                    if all(past[i].issubset(c) for i in c)]
            safe = [c for c in cuts if all(c <= a for i, a in enumerate(past) if i not in c)]
            assert safe == [set(range(k)) for k in critical]
            for c in safe:
                for pin in cuts:
                    assert (c <= pin) == (len(c) <= len(pin))
                    stats["pin_tests"] += 1
            if n <= 5:
                for ops in histories(past):
                    assert starts(parents, ops, n) == by_definition(past, ops), (parents, ops)
                    stats["labeled"] += 1
                    stats["prefixes"] += n+1
    print("starts", dict(stats))


def partitions(items):
    if not items:
        yield ()
        return
    x, *rest = items
    for partition in partitions(rest):
        yield ((x,),) + partition
        for i, block in enumerate(partition):
            yield partition[:i] + ((x,) + block,) + partition[i+1:]


def group_cases():
    stats = Counter()
    lengths = (2, 2, 2)
    points = tuple(product(range(3), (1, 2)))
    caps = list(product(range(3), repeat=3))
    lists = [{0, *xs} for xs in subsets((1, 2))]
    for groups in partitions(points):
        joint = [v for v in caps if all(len({v[d] >= i for d, i in g}) == 1 for g in groups)]
        for allowed in product(lists, repeat=3):
            permitted = [v for v in joint if all(x in a for x, a in zip(v, allowed))]
            for ceiling in caps:
                possible = [v for v in permitted if all(x <= y for x, y in zip(v, ceiling))]
                best = tuple(map(max, zip(*possible)))
                got, why = retained(allowed, lengths, ceiling, groups)
                assert got == best and got in possible
                assert all(((d, i) in why) == (got[d] < i) for d, i in points)
                stats["cases"] += 1
                stats["backoff"] += got != ceiling
    print("grouped", dict(stats))


def boundary_cases():
    """One character, a fixed dependency order, all possible partitions
    into exposed boundaries and interior decisions. W marks windows.
    This checks the representation, not realisability of arbitrary W.
    """
    stats = Counter()
    for n in range(6):
        selections = list(map(set, subsets(range(n))))
        for parents in product(*(tuple(subsets(range(j))) for j in range(n))):
            past = pasts(parents)
            for boundary in selections:
                stats["orders"] += 1
                patterns = set()
                for w in selections:
                    seen = {y for y in boundary if past[y] & w}
                    first = frozenset(y for y in seen if past[y] & seen == {y})
                    assert seen == {y for y in boundary if past[y] & first}
                    patterns.add(first)
                    stats["families"] += 1
                antichains = {frozenset(a) for a in selections if a <= boundary
                              and all(past[y] & a == {y} for y in a)}
                assert patterns == antichains
                stats["patterns"] += len(patterns)
    print("boundaries", dict(stats))


def examples():
    # Two concurrent B edits. Dropping only B2 would leave an illegal B cut.
    assert retained([{0, 1}, {0, 2}], (1, 2), (0, 2), [((0, 1), (1, 2))])[0] == (0, 0)
    allowed = [{0, 1}, {0, 1, 2}, {0, 1}]
    groups = [((1, 2), (2, 1)), ((0, 1), (1, 1))]
    top, why = retained(allowed, (1, 2, 1), (0, 2, 1), groups)
    assert top == (0, 0, 0)
    x, path = (2, 1), []
    while x is not None:
        path.append(x)
        x = why[x]
    assert path == [(2, 1), (1, 2), (1, 1), (0, 1)]
    assert retained(allowed, (1, 2, 1), (0, 2, 1), groups, (0, 0, 1))[0] is None
    # A fork edits only document B after A's insert but before A's delete.
    local = starts([(), (0,)], [("p", 0), ("p", 1)], 2)
    assert local == [0, 1, 2]
    assert retained([set(local)], [2], [1], [])[0] == (1,)
    # A critical prefix followed by an Undo or by a Revert reaching it.
    assert starts([(), (0,), (1,)], [("p", 0), ("u", 0), ("r", (1,))], 3) == [0, 3]
    print("block path", path)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    examples()
    scan_cases()
    group_cases()
    boundary_cases()
