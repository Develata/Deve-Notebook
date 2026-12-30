"""Independent enumeration with ordinary sets. No serialization or production imports."""
from functools import cache
from itertools import combinations


def subsets(items):
    return [frozenset(p) for n in range(len(items) + 1) for p in combinations(items, n)]


def orders(n):
    for strict in subsets(list(combinations(range(n), 2))):
        if all((x, z) in strict for x, y in strict for w, z in strict if y == w):
            yield frozenset(strict | {(x, x) for x in range(n)})


@cache
def down(r, heads):
    return frozenset(x for x, y in r if y in heads)


def maximal(r, ideal):
    return ideal - {x for x, y in r if y in ideal and y != x}


@cache
def check_one(r, ideal, given):
    # Compare against *all* explicit root sets, including redundant ones.
    universe = {x for x, _ in r}
    options = [t for t in subsets(universe) if down(r, given | t) == ideal]
    required = frozenset.intersection(*options)
    assert required in options
    assert required == maximal(r, ideal) - given
    return required


def order_tests(r, n):
    versions = [down(r, frozenset([x])) for x in range(n)]
    slots = [(x, i) for x in range(n) for i in range(2)]
    for x, _ in slots:
        for y, _ in slots:
            assert all(y not in v or x in v for v in versions) == ((x, y) in r)
            assert all((x in v) == (y in v) for v in versions) == (x == y)


def menus(n):
    # Antichain, fixed context and target. The listener observes both sets exactly.
    choices = subsets(range(n))
    for forced in choices:
        labels = set()
        for data in choices:
            for log in choices:
                if not forced <= data <= log:
                    continue
                label = tuple(2 if i in data else int(i in log)
                              for i in range(n) if i not in forced)
                assert label not in labels
                labels.add(label)
        assert len(labels) == 3 ** (n - len(forced))


def run():
    n = 4
    for width in range(6):
        menus(width)
    relations = list(orders(n))
    universe = subsets(range(n))
    ideals = {r: [v for v in universe if down(r, v) == v] for r in relations}
    pairs = examples = 0
    for data in relations:
        order_tests(data, n)
        for log in relations:
            if not data <= log:
                continue
            pairs += 1
            for visible in ideals[data]:
                for known in ideals[log]:
                    if not visible <= known:
                        continue
                    for forced in subsets(visible):
                        first = check_one(data, visible, forced)
                        second = check_one(log, known, visible)
                        assert down(log, forced | first | second) == known
                        examples += 1
    assert (len(relations), pairs, examples) == (40, 356, 42010)
    print("orders", len(relations), "nested pairs", pairs, "two-stage checks", examples)


if __name__ == "__main__":
    run()
