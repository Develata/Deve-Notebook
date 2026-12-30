"""Check every node partition against every active sublist of small ordered logs."""
from itertools import product

ROOT = -1
PARTITIONS = ((0, 0, 0), (0, 0, 1), (0, 1, 0), (0, 1, 1), (0, 1, 2))


def parents(log):
    # Full replay by walking parent pointers. Keep the index as the name.
    current = {}
    decisions = {}
    for i, (x, y) in log:
        v = y
        while v in current and v != x:
            v = current[v][0]
        decisions[i] = v != x
        if v != x:
            current[x] = (y, i)
    return current, decisions


def project(log, owner):
    # Independent block replay. A parent in another block has no local row.
    result, decisions = {}, {}
    for block in set(owner):
        local = {}
        for i, (x, y) in log:
            if owner[x] != block:
                continue
            # Compute descendants by a fixed point, not a parent walk.
            subtree = {x}
            for _ in range(len(local)):
                subtree.update(z for z, (p, _) in local.items() if p in subtree)
            decisions[i] = y not in subtree
            if y not in subtree:
                local[x] = (y, i)
        result.update(local)
    return result, decisions


def components(log):
    reach = [1, 2, 4]
    for x, y in log:
        if y != ROOT:
            reach[x] |= 1 << y
    for k, row in enumerate(reach):
        for i in range(3):
            if reach[i] >> k & 1:
                reach[i] |= row
    return tuple(min(j for j in range(3) if reach[i] >> j & 1 and reach[j] >> i & 1)
                 for i in range(3))


def examples():
    # The second move is currently skipped, but removing the first revives it.
    pair = ((0, 1), (1, 0))
    both = tuple(enumerate(pair))
    assert parents(both)[1] == {0: True, 1: False}
    assert parents(both[1:])[0] == {1: (0, 1)}
    assert project(both, components(pair[:1])) != parents(both)
    assert project(both, components(pair)) == parents(both)
    # Two fork arms needed no communication on their own.
    assert components(pair[:1]) == components(pair[1:]) == (0, 1, 2)
    assert components(pair) == (0, 0, 2)
    # Grouped restrictions can make the full SCC strictly too coarse when
    # only the entire log or the empty log can be active.
    log = tuple(enumerate(((0, 1), (0, ROOT), (1, 0))))
    assert project(log, (0, 1, 2)) == parents(log)
    assert project(log[::2], (0, 1, 2)) != parents(log[::2])


def check():
    moves = list(product(range(3), (ROOT, 0, 1, 2)))
    trials = valid = exact = queries = 0
    for seq in product(moves, repeat=4):
        groups = components(seq)
        expected = {p for p in PARTITIONS
                    if all(p[i] == p[groups[i]] for i in range(3))}
        possible = set(PARTITIONS)
        for mask in range(16):
            active = tuple((j, step) for j, step in enumerate(seq) if mask >> j & 1)
            truth = parents(active)
            for p in PARTITIONS:
                if project(active, p) != truth:
                    possible.discard(p)
                queries += 1
        assert possible == expected, (seq, expected, possible)
        trials += 1
        valid += len(possible)
        exact += len(set(groups)) == 3
    print("tree", dict(logs=trials, comparisons=queries, good_partitions=valid,
                       no_merges=exact))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    examples()
    check()
