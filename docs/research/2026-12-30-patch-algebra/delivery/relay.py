"""Can an admitted-only comparison unlock material a holder cannot yet send?"""
from itertools import product


def expand(mask, graph, allowed):
    reached = mask & allowed
    while True:
        bigger = reached
        for origin, dest in graph:
            if reached & origin:
                bigger |= dest & allowed
        if bigger == reached:
            return bigger
        reached = bigger


def layers(full, kept, deps, graphs):
    sites = []
    for raw, body, graph in zip(kept, deps, graphs):
        ready = full
        for requirement in body:
            ready &= sites[requirement]
        sites.append(expand(raw, graph, ready))
    return sites


def transport(full, kept, deps, graphs, backwards):
    # Separate local admission and transmission. Wire copies may arrive early.
    live = [0] * len(kept)
    raw = list(kept)
    order = tuple(range(len(kept)))
    if backwards:
        order = order[::-1]
    while True:
        before = (tuple(live), tuple(raw))
        for x in order:
            can_use = raw[x]
            for y in deps[x]:
                can_use &= live[y]
            live[x] |= can_use
            for i, j in graphs[x]:
                if live[x] & i:
                    raw[x] |= j
        if before == (tuple(live), tuple(raw)):
            assert all(0 <= z <= full for z in live)
            return live


def examples():
    # Left has a parked pin, right has the missing requirement. Both send to C.
    # Direct per-item paths to C exist but the pin cannot leave the left site yet.
    graph = ((1, 4), (2, 4))
    deps = [(), (0,)]
    assert layers(7, (2, 1), deps, [graph, graph]) == [6, 0]
    assert transport(7, (2, 1), deps, [graph, graph], False) == [6, 0]
    assert layers(7, (2, 1), deps, [graph + ((4, 1),), graph]) == [7, 5]
    # No direct gap at the source or end. The middle hop cannot forward a pending item.
    assert layers(7, (5, 1), deps, [(), ((1, 2), (2, 4))]) == [5, 1]


def check():
    examples()
    arrows = [(1 << i, 1 << j) for i in range(3) for j in range(3) if i != j]
    graphs = [tuple(edge for j, edge in enumerate(arrows) if mask >> j & 1)
              for mask in range(64)]
    counts = [0, 0, 0]
    # All 3-item DAGs with fixed topological order, arbitrary common directed links.
    # Also vary the two link relations independently for a two-item dependency.
    def run(kept, deps, links, reach):
        expected = layers(7, kept, deps, links)
        for backwards in (False, True):
            assert transport(7, kept, deps, links, backwards) == expected
        every = all(v == 7 for v in expected)
        assert every == all(row[held] == 7 for row, held in zip(reach, kept))
        counts[0] += 1
        counts[1] += every
        counts[2] += bool(all(row[v] & 4 for row, v in zip(reach, kept))
                          and not all(v & 4 for v in expected))

    reach = {g: [expand(i, g, 7) for i in range(8)] for g in graphs}
    for g in graphs:
        for b, c in product(range(2), range(4)):
            deps = [(), (0,) if b else (), tuple(i for i in range(2) if c >> i & 1)]
            for kept in product(range(8), repeat=3):
                run(kept, deps, [g] * 3, [reach[g]] * 3)
    for a, b in product(graphs, repeat=2):
        for kept in product(range(8), repeat=2):
            run(kept, [(), (0,)], [a, b], [reach[a], reach[b]])
    assert counts[2]
    print("relay cases, full, raw paths insufficient at C", *counts)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    check()
