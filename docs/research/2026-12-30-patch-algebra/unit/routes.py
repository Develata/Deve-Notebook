"""A separate model of the nine decisions. Repeated offers are fair, one copy suffices."""
from functools import cache
from itertools import permutations

NAMES = "ABCDFGJRN"
ALL = (1 << len(NAMES)) - 1
DATA = ("", "A", "B", "C", "B", "F", "G", "C", "G")
MORE = ("", "", "", "", "D", "", "", "", "R")
LINES = ("main", "main", "main", "main", "F", "F", "F", "main", "N")
MASK = (1, 7, 1, 1, 0, 2, 2, 4, 0)
CANCELS = {"C": "A", "D": "B", "G": "B", "J": "G", "R": "B"}


def bits(names):
    return sum(1 << NAMES.index(name) for name in names)


def selected(mask):
    return [i for i in range(len(NAMES)) if mask >> i & 1]


def names(mask):
    return "".join(NAMES[i] for i in selected(mask))


def expand(direct, mask):
    while True:
        old = mask
        for i in selected(old):
            mask |= direct[i]
        if old == mask:
            return mask


def tops(direct, mask):
    covered = 0
    for i in selected(mask):
        covered |= expand(direct, direct[i])
    return mask & ~covered


def picture(mask):
    # Independent per-slot recursion, without sorting or a mutable bitset of active slots.
    def live(i, bit):
        return MASK[i] & bit and not any(
            live(j, bit) for j in selected(mask) if CANCELS.get(NAMES[j]) == NAMES[i]
        )

    return sum(bit for bit in (1, 2, 4)
               if any(NAMES[i] in "AB" and live(i, bit) for i in selected(mask)))


D = tuple(map(bits, DATA))
L = tuple(bits(x + y) for x, y in zip(DATA, MORE))


def versions():
    expected = {"": 0, "A": 1, "B": 7, "C": 7, "D": 6, "R": 3, "DR": 2,
                "F": 7, "G": 5, "J": 7, "N": 5}
    found = {}
    members = []
    inventories = []
    for raw in range(ALL + 1):
        if expand(L, raw) == raw:
            inventories.append(raw)
        if expand(D, raw) != raw:
            continue
        frontier = tops(D, raw)
        if len({LINES[i] for i in selected(frontier)}) > 1:
            continue
        assert expand(D, frontier) == raw
        found[names(frontier)] = picture(raw)
        members.append(raw)
    assert found == expected
    # Each fork contributes a marker even when it has no text slots.
    owners = [i for i, m in enumerate(MASK) for _ in range(max(1, m.bit_count()))]
    for x in owners:
        for y in owners:
            a, b = 1 << x, 1 << y
            assert all(not v & b or v & a for v in members) == bool(expand(D, b) & a)
            assert all(bool(v & a) == bool(v & b) for v in members) == (x == y)
    # Substituting evidence for data smuggles the main-line recovery into the fork.
    assert picture(expand(L, bits("F"))) == 6 != found["F"]
    assert picture(expand(L, bits("G"))) == 4 != found["G"]
    assert picture(expand(L, bits("N"))) == 0 != found["N"]
    # Display alone can't identify either the latest decision or a fork's own marker.
    assert found["B"] == found["C"] == found["F"]
    assert expand(D, bits("F")) ^ expand(D, bits("B")) == bits("F")
    assert found["D"] != found["DR"] != found["R"]
    assert expand(L, bits("N")) != expand(D, bits("N"))
    for source in inventories:
        for known in inventories:
            if known & ~source:
                continue
            inventory = tops(L, known)
            assert expand(L, inventory) == known
            sent = source & ~expand(L, inventory)
            for head in selected(inventory):
                assert expand(L, inventory ^ (1 << head)) != known
            assert known | sent == source
    assert (len(inventories), len(owners)) == (15, 11)
    print("versions", len(found), "inventory sets", len(inventories), "markers/slots", len(owners))


@cache
def retry(current, seen):
    while True:
        accepted = current
        for i in reversed(selected(seen & ~current)):
            if L[i] & ~accepted == 0:
                accepted |= 1 << i
        if accepted == current:
            return current
        current = accepted


def routes():
    # A reference from transitive closure. This has no inbox or retry loop.
    correct = [sum(1 << i for i in selected(seen) if not expand(L, 1 << i) & ~seen)
               for seen in range(ALL + 1)]
    total = topo = 0
    for schedule in permutations(range(len(NAMES))):
        current = seen = 0
        immediate = True
        for i in schedule:
            seen |= 1 << i
            current = retry(current, seen)
            assert current == correct[seen]
            immediate &= current == seen
        assert current == ALL
        topo += immediate
        total += 1
    assert (total, topo) == (362880, 9)
    # A sender that drops non-ready records after one offer loses eight records here.
    once = 0
    for i in reversed(range(len(NAMES))):
        once = retry(once, once | (1 << i))
    assert names(once) == "A"
    print("orders", total, "nonempty prefixes", total * len(NAMES), "topological", topo)


if __name__ == "__main__":
    versions()
    routes()
