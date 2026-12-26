"""Finite replay DAGs. IDs order ties, array positions order delivery.

I is a one-scalar insert at zero. D deletes the sole root scalar on a base
containing only that root, so even the conservative stored delete low is 0.
For tree counts both are independent creations at ROOT. Integers used as
keys stand for whole (author, intent) pairs. U names a key, R lists controls.
"""
from dataclasses import dataclass, replace


@dataclass(frozen=True)
class Event:
    oid: int
    kind: str
    parents: tuple
    key: int = -1
    targets: tuple = ()


class History(list):
    def put(self, kind="I", parents=(), key=-1, targets=(), oid=None):
        i = len(self)
        self.append(Event(i if oid is None else oid, kind, tuple(sorted(set(parents))),
                          key, tuple(sorted(targets, key=lambda j: self[j].oid))))
        return i

    def reorder(self, order):
        pos = {i: j for j, i in enumerate(order)}
        assert len(pos) == len(order) == len(self)
        out = History()
        for i in order:
            e = self[i]
            out.append(replace(e, parents=tuple(sorted(pos[j] for j in e.parents)),
                               targets=tuple(pos[j] for j in e.targets)))
        return out

    def shuffled(self, rng):
        waiting = [len(e.parents) for e in self]
        children = [[] for _ in self]
        for i, e in enumerate(self):
            for p in e.parents:
                children[p].append(i)
        ready = [i for i, d in enumerate(waiting) if not d]
        order = []
        while ready:
            i = ready.pop(rng.randrange(len(ready)))
            order.append(i)
            for v in children[i]:
                waiting[v] -= 1
                if not waiting[v]:
                    ready.append(v)
        return self.reorder(order)


def line(m, u, fork):
    h = History()
    p = ()
    for _ in range(m):
        p = (h.put(parents=p, key=0),)
    for _ in range(u):
        x = h.put("U", p, 0)
        if not fork:
            p = (x,)
    return h


def many_keys(k):
    h = History()
    p = ()
    for i in range(k):
        p = (h.put(parents=p, key=i),)
    for i in range(k):
        p = (h.put("U", p, i),)
    return h


def false_candidates(k):
    """Only the first of k matching primaries is in any undo's past."""
    h = History()
    h.put()  # separate root keeps the usable text prefix empty
    a = [h.put(key=0) for _ in range(k)]
    for _ in range(k):
        h.put("U", [a[0]], 0)
    return h


def dense_lists(k):
    """Reverse arrival by ID. A final revert cancels the whole middle layer."""
    h = line(1, k, True)
    us = list(range(1, k + 1))
    rs = [h.put("R", us, targets=us, oid=2*k - i) for i in range(k)]
    h.put("R", rs, targets=rs)
    return h


def layers(h, p, width):
    if width:
        for _ in range(2):
            p = [h.put(parents=p) for _ in range(width)]
    return p


def extension(h, undos, outside, root, extra_heads, rounds):
    k = len(undos)
    r = None
    for u in undos:
        ts = [u] if r is None else [u, r]
        r = h.put("R", ts, targets=ts)
    tips = [outside, r]
    for i in range(k):
        tips[i % 2] = h.put(parents=[tips[i % 2]])
    heads = tips + extra_heads
    for _ in range(rounds):
        heads = [h.put(parents=heads), h.put(parents=[root])]
    return h


def nested(k, b=65, width=0, rounds=None):
    """One hole, one identical cover. Separate its size from walk length."""
    h = History()
    z = h.put(key=0)
    a = h.put(key=0)
    p = [a]
    for _ in range(b - 1):
        p = [h.put(parents=p, key=0)]
    p = layers(h, p, width)
    for _ in range(k):
        p = [h.put(parents=p)]
    us = [h.put("U", p, 0) for _ in range(k)]
    return extension(h, us, z, a, [], k if rounds is None else rounds)


def three_chains(k, width=0, extend=False):
    """Baseline Rust trusted/d114.rs, including the optional extra layers."""
    h = History()
    z = h.put()
    root = h.put()
    a, b, c = [root], [root], [root]
    for j in range(1, 4*k + 1):
        for branch in (a, b, c):
            p = [branch[-1]]
            if j == 2 and branch is a:
                p = layers(h, p, width)
            branch.append(h.put(parents=p, key=0))
    us = [h.put("U", [a[4*k-i], b[i], c[-1]], 0) for i in range(1, k+1)]
    if extend:
        extension(h, us, z, root, [a[-1], b[-1]], k)
    return h


def separated(m):
    """m is a power of two. Two blocks of balanced parity cuts, fan-in <= 2."""
    assert m >= 4 and m & (m - 1) == 0
    h = History()
    h.put()
    rows = []
    for _ in range(2):
        heads = []
        for _ in range(m):
            p = ()
            for _ in range(m):
                p = (h.put(parents=p, key=0),)
            heads.append(p[0])
        block = []
        for y in range(1, m):
            cols = [p for x, p in enumerate(heads) if (x & y).bit_count() % 2]
            while len(cols) > 1:
                cols = [h.put(parents=cols[i:i+2]) for i in range(0, len(cols), 2)]
            block.append(cols[0])
        rows.append(block)
    for a in rows[0]:
        for b in rows[1]:
            h.put("U", [a, b], 0)
    return h


def random_history(rng, n):
    """Nonempty valid covers, redundant branches, reverts of reverts, deletes."""
    h = History()
    h.put(key=0)
    past = [set()]
    for i in range(1, n):
        parents = set(rng.sample(range(i), rng.randint(1, min(4, i))))
        # A frontier of incomparable parents is enough for all the examples.
        parents -= set().union(*(past[p] for p in parents))
        seen = parents | set().union(*(past[p] for p in parents))
        controls = sorted(j for j in seen if h[j].kind in "UR")
        p = rng.random()
        if p < 0.29 and controls:
            targets = rng.sample(controls, rng.randint(1, min(4, len(controls))))
            h.put("R", parents, targets=targets)
        elif p < 0.60:
            key = rng.choice([h[j].key for j in sorted(seen) if h[j].kind in "ID"])
            h.put("U", parents, key)
        elif p < 0.73:
            h.put("D", [0], rng.randrange(4))
            seen = {0}
        else:
            h.put(parents=parents, key=rng.randrange(4))
        past.append(seen)
    # Decouple ID order from both causality and arrival.
    ids = rng.sample(range(10*n), n)
    for i, e in enumerate(h):
        h[i] = replace(e, oid=ids[i], targets=tuple(sorted(e.targets, key=ids.__getitem__)))
    return h
