"""Proof menus for grounded, scoped, positive facts. No implicit facts from missing rows."""
from itertools import combinations, product


def minimal(pool):
    keep = set(pool)
    return frozenset(x for x in keep if not any(y != x and y & x == y for y in keep))


def join(left, right):
    return minimal(x | y for x in left for y in right)


def missing(menu, have):
    return minimal(x & ~have for x in menu)


def fits(menu, have):
    return any(x & ~have == 0 for x in menu)


def prove(inputs, rules):
    # inputs[f] lists alternative resource masks for this already-scoped fact.
    menus = (frozenset(),) * len(inputs)
    for step in range(len(inputs) + 1):
        updated = [set(v) for v in inputs]
        for name, body in rules:
            alt = {0}
            for dep in body:
                alt = join(alt, menus[dep])
            updated[name].update(alt)
        fresh = tuple(map(minimal, updated))
        if fresh == menus:
            return menus, step
        menus = fresh
    raise AssertionError("too many rounds")


def oracle(inputs, rules, have):
    # Independent semantics: intersect ALL closed models, no forward propagation.
    facts = set(range(len(inputs)))
    mandatory = {f for f, resources in enumerate(inputs)
                 if any((have | x) == have for x in resources)}
    forced = facts.copy()
    for mask in range(1 << len(inputs)):
        model = {i for i in facts if mask & (1 << i)}
        if mandatory <= model and all(x in model or not body <= model for x, body in rules):
            forced &= model
    return forced


def examples():
    # Three components, exact pin, visible edition. The common baseline is a given.
    # The middle component is available from both parties. A pending pin supplies bytes.
    rule = [(4, {0, 1, 2, 3})]
    both, _ = prove([{1}, {1, 2}, {2}, {1}, set()], rule)
    assert both[4] == {3}
    assert missing(both[4], 1) == {2}
    assert missing(both[4], 3) == {0}
    assert not fits(both[4], 1)
    assert not fits(both[4], 2)

    # An admission-only path cannot send that parked original. A third route
    # from the issuer carries just the pin in this staged comparison.
    via_plan, _ = prove([{1}, {1, 2}, {2}, {4}, set()], rule)
    assert via_plan[4] == {7} and missing(via_plan[4], 3) == {4}
    # The decoy is scoped separately. Cross-wiring two starts would succeed incorrectly.
    inventory = [{1}, {2}, set(), {4}, set()]
    plans = [(4, {0, 2}), (4, {1, 3})]
    routes, _ = prove(inventory, plans)
    assert routes[4] == {6} and not fits(routes[4], 5)
    assert fits(routes[0], 5) and fits(routes[3], 5)
    cycle = [(0, {1}), (1, {0})]
    assert prove([set(), set()], cycle)[0] == (set(), set())
    assert prove([{1}, set()], cycle)[0] == ({1}, {1})
    assert prove([set()], [(0, set())])[0] == ({0},)
    # The two plans agree after resource 1 has arrived, until it can no longer be used.
    assert missing({3}, 1) == missing({2}, 1) == {2}
    assert not fits({3}, 2) and fits({2}, 2)
    assert minimal([1, 3, 6]) == {1, 6}
    # Replacing one long proof by any one shortest proof loses an alternative.
    book = [(2, {0}), (3, {2}), (3, {1})]
    assert prove([{1}, {2}, set(), set()], book)[0][3] == {1, 2}


def changes(menu, n):
    # A stable inventory I can be extended by any set, including after losing
    # formerly available, nonstable resources. Test every pair of additions.
    answers = {}
    for i in range(1 << n):
        tail = missing(menu, i)
        table = tuple(fits(menu, i | w) for w in range(1 << n))
        assert answers.setdefault(table, tail) == tail
        relevant = 0
        for row in tail:
            relevant |= row
        for x in range(n):
            bit = 1 << x
            differs = any(table[w] != table[w ^ bit] for w in range(1 << n))
            assert differs == bool(relevant & bit)
        for w, value in enumerate(table):
            assert fits(tail, w) == value
            assert missing(tail, w) == missing(menu, i | w)


def check():
    examples()
    n = 3
    rules = [(i, frozenset(j for j in range(n) if mask >> j & 1))
             for i in range(n) for mask in range(1 << n)]
    tests = rounds = 0
    for inputs in (({1}, {2}, {4}), ({1, 2}, {2, 4}, set())):
        for k in range(4):
            for book in combinations(rules, k):
                rows, steps = prove(inputs, book)
                rounds = max(rounds, steps)
                for have in range(1 << n):
                    expected = oracle(inputs, book, have)
                    actual = {i for i, row in enumerate(rows) if fits(row, have)}
                    assert expected == actual, (book, have)
                tests += 1
    # Every family on four availability bits, independently of its generation.
    seen = {}
    for pattern in product((False, True), repeat=16):
        menu = minimal(i for i, bit in enumerate(pattern) if bit)
        if menu not in seen:
            changes(menu, 4)
            seen[menu] = tuple(fits(menu, i) for i in range(16))
    assert len(set(seen.values())) == len(seen) == 168
    print("positive proofs", dict(books=tests, inventories=tests * 8, longest=rounds, menus=len(seen)))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    check()
