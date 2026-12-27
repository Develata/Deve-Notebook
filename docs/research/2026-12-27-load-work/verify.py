"""Second suite: literal.py against model.py, new families, candidates, controls.

Run with gtimeout 55s python3 -B verify.py. check.py is the first suite.
Every check has a name. `controls` breaks each part once, wants the named
check to fail, and runs the sound version again.
"""
import random
from collections import Counter
from dataclasses import replace
from math import log

import histories as H
import literal as L
import model as M
import moves
from literal import Broken, need

SAME = ("visits", "entries", "retreats", "advances", "fast", "rebuilds", "replayed", "clears",
        "moves", "diff_pops", "propagations", "prep_flips", "effect_flips")


# ------------------------------------------------- the two models, 918 loads

def agree(h, limit=None, tree=L.Tree, **text):
    """Both models and the bounds of the record, on one load."""
    ev = L.plain(h)
    t = tree(ev, 8 if limit is None else limit)
    x = L.Text(ev, 64 if limit is None else limit, **text)
    g = M.Graph(h)
    mt = M.Covers(g, False, limit).cost
    mx = M.Text(M.Covers(g, True, limit)).cost
    need((t.n["questions"], t.n["visits"], t.n["lister_shifts"]) ==
         (mt["q"], mt["visits"], mt["reverse_shifts"]), "agreement: tree counters")
    need(x.n["questions"] == mx["q"] and all(x.n[c] == mx[c] for c in SAME),
         "agreement: text counters")
    n, edges, listed = len(ev), sum(len(e[2]) for e in ev), sum(len(e[4]) for e in ev)
    undos = Counter(e[3] for e in ev if e[1] == "U")
    moves = Counter(e[3] for e in ev if e[1] in "ID")
    pairs = sum(undos[key]*moves[key] for key in undos)
    u, c = sum(undos.values()), sum(map(len, L.definition(ev)[0].values()))
    turns = [i*(i+1)//2 + i + 2 for i in range(n)]
    need(max(t.n["questions"], x.n["questions"]) <= listed + pairs + u - len(undos), "bound: Q")
    need(t.n["visits"] <= u*edges and t.n["filtered"] <= pairs, "bound: tree V")
    need(t.n["lister_reads"] <= listed, "bound: settle")
    need(x.n["propagations"] <= sum(turns), "bound: propagations")
    need(x.n["retreats"] + x.n["advances"] <= sum(i*(i-1)//2 + i for i in range(n)), "bound: shifts")
    need(x.n["entries"] <= (c + listed)*sum(turns), "bound: L")
    need(x.n["visits"] <= edges*sum(i*p for i, p in enumerate(turns)), "bound: text V")
    return t, x, c


def cases(rng):
    special = [H.nested(3), H.three_chains(9), H.dense_lists(6), H.false_candidates(10),
               H.separated(4), H.line(65, 3, True)]
    return special + [H.random_history(rng, rng.randrange(8, 27)) for _ in range(96)]


def agreement():
    rng = random.Random(114)
    total, differ = Counter(), Counter()
    for h in cases(rng):
        seen = []
        for order in (h, h.shuffled(rng), h.shuffled(rng)):
            for limit in (None, 0, 3):
                t, x, c = agree(order, limit, audit=len(h) < 40)
                total.update(loads=1, covers=len(t.kept), pairs=c)
            seen.append((t.n["questions"], t.n["visits"], x.n["questions"],
                         x.n["visits"], x.n["entries"]))
            candidates(L.plain(order))
        for name, values in zip(("tree Q", "tree V", "text Q", "text V", "text L"), zip(*seen)):
            differ[name] += len(set(values)) > 1
    need(total == Counter(loads=918, covers=5427, pairs=17532), "agreement: totals")
    need(differ["tree V"] == 0, "tree V: a function of the graph")
    print("two models agree:", dict(total))
    print("histories out of 102 whose work differs between three orders:", dict(differ))


def anchors():
    """Numbers that crates/deve-crdt/tests asserts of the real kernels."""
    for k, width, visits in ((9, 0, 754_272), (9, 9, 1_780_920)):
        t, x, _ = agree(H.three_chains(k, width, True))
        need(t.n["questions"] == x.n["questions"] == 997, "anchor: questions")
        need(x.n["visits"] == visits, "anchor: visits")
        need(x.n["entries"] == 771_039, "anchor: entries")


# ---------------------------------------------------------------- candidates

def candidates(ev, defect=None):
    """The sweep on the whole graph, and on each version a text load needs."""
    n = len(ev)
    _, on, times = L.definition(ev)
    effective, undone, units = L.sweep(ev, range(n), defect)
    need(effective == {c for c in on if on[c]} and undone == set(times), "sweep: tree")
    keys = len({ev[u][3] for u in effective if ev[u][1] == "U"})
    links, listed = sum(len(e[2]) for e in ev), sum(len(ev[r][4]) for r in effective)
    need(units == n + listed + keys + (n+links)*-(-keys//64) or defect, "sweep: units")
    if n < 40:
        swept_text(ev, check=True)


def swept_text(ev, check=False, defect=None):
    """One walker from the empty version, bits recomputed by the sweep.

    A move takes the symmetric difference. If it or the event holds a control,
    sweep the version wanted, and for a control the effect version too.
    """
    work = Counter()
    here = set()
    for v, (_, kind, parents, _, _) in enumerate(ev):
        there = L.closure(ev, parents)
        moved = here ^ there
        work["shifts"] += len(moved)
        control = kind in "UR"
        here = there | {v}
        if control or any(ev[i][1] in "UR" for i in moved):
            effect = set(range(v+1))
            for version in [here, effect] if control else [here]:
                swept = effect if defect == "effect version" else version
                effective, undone, units = L.sweep(ev, sorted(swept))
                work["units"] += units
                if check:
                    _, on, times = L.definition(ev, version)
                    need(effective == {c for c in on if on[c]} and undone == set(times),
                         "sweep: text version")
    n, edges = len(ev), sum(len(e[2]) for e in ev)
    listed = sum(len(e[4]) for e in ev)
    batches = -(-len({e[3] for e in ev if e[1] == "U"})//64)
    price = n + listed + len({e[3] for e in ev if e[1] == "U"}) + (n+edges)*batches
    need(work["units"] <= 2*n*price, "bound: swept text")
    need(work["shifts"] <= n*(n-1)//2, "bound: one walker")
    return work


def summed(ev):
    """Cover sizes by adding the parents' sizes. Wrong as soon as paths meet."""
    covers = L.definition(ev)[0]
    for u, cover in covers.items():
        size = []
        for _, kind, parents, key, _ in ev[:u+1]:
            size.append((kind in "ID" and key == ev[u][3]) + sum(size[p] for p in parents))
        need(size[u] == len(cover), "summed parents: cover size")


def diamond():
    h = H.History()
    h.put(key=0)
    h.put(parents=[0], key=0)
    h.put(parents=[0], key=0)
    h.put("U", [1, 2], 0)
    return L.plain(h)


# ----------------------------------------------- reductions of lower bounds

def prepared(A, B):
    """Drops coordinates that no vector of B has. None if a vector of A is
    then zero: it is orthogonal to all of B, and the answer is yes."""
    used = [i for i in range(len(B[0])) if any(w[i] for w in B)]
    A, B = ([tuple(v[i] for i in used) for v in side] for side in (A, B))
    return (A, B) if all(map(any, A)) else None


def met(v, B):
    return sum(any(p and q for p, q in zip(v, w)) for w in B)


def join(h, nodes):
    """At most two parents with the same past, by unrelated ops of this list."""
    while len(nodes) > 2:
        nodes = [h.put(parents=nodes[i:i+2]) for i in range(0, len(nodes), 2)]
    return nodes


def ov_covers(A, B, defect=None):
    """One undo per vector of A covers the primaries of the vectors it meets."""
    want = any(met(v, B) < len(B) for v in A)
    ready = (A, B) if defect == "unused coordinate" else prepared(A, B)
    if ready is None:
        need(want, "OV: a zero vector")
        return
    A, B = ready
    h = H.History()
    b = [h.put(key=0) for _ in B]
    coord = [h.put(parents=join(h, [b[j] for j, w in enumerate(B) if w[i]])) for i in range(len(A[0]))]
    if defect == "lost coordinate":
        coord[0] = h.put()
    us = [h.put("U", join(h, [coord[i] for i, bit in enumerate(v) if bit]), 0) for v in A]
    ev = L.plain(h)
    need(all(len(e[2]) <= 2 for e in ev), "OV: fan-in two")
    covers, _, times = L.definition(ev)
    need(all(covers[u] for u in us), "OV: empty cover")
    t = L.Tree(ev)
    size = {u: len(t.kept[u][1]) if t.kept[u][0] == "list" else t.kept[u][2] for u in us}
    need([size[u] for u in us] == [met(v, B) for v in A], "OV: cover size")
    need([t.times[o] for o in b] == [met(w, A) for w in B], "OV: undone count")
    need(want == (min(size.values()) < len(B)), "OV: the answer")


def ov_events(A, B, piece=3, defect=None):
    """A text without undo: rows (kind, parents, pos, len) and the ops of A.

    Fan-in is two, no insert is longer than `piece`. A join inserts one
    character at the front and deletes it. Whoever has the delete in its past
    has the insert too, so the visible length never changes. N characters of
    padding do, since every vector meets another one after `prepared`.
    """
    rows, N = [], len(B)

    def add(kind, parents, pos, size=1):
        rows.append((kind, sorted(parents), pos, size))
        return len(rows) - 1

    def join_text(nodes):
        while len(nodes) > 2:
            pairs = [nodes[i:i+2] for i in range(0, len(nodes), 2)]
            nodes = [add("D", [add("I", p, 0)], 0) if len(p) > 1 else p[0] for p in pairs]
        return nodes

    length, pad, tip = N - (defect == "short padding"), [], []
    while len(pad) < length:
        size = min(piece, length - len(pad))
        tip = [add("I", tip, len(pad), size)]
        pad += [(tip[0], i) for i in range(size)]
    b = [add("I", tip, 0) for _ in B]
    coord = []
    for i in range(len(A[0])):
        ones = [b[j] for j, w in enumerate(B) if w[i]]
        coord.append(add("I", join_text(ones), len(ones) + length))
    a = [add("I", join_text([coord[i] for i, bit in enumerate(v) if bit]), N) for v in A]
    return rows, pad, b, a


def ov_read(visible, pad, b, a):
    """The counts, off one scan of the final visible characters (op, offset)."""
    index, first, got, left = {c: i for i, c in enumerate(pad)}, set(b), {}, None
    vectors = set(a)
    for char in visible:
        if char[0] not in vectors:
            left = char
        elif left in index:
            got[char[0]] = len(b) - 1 - index[left]
        else:
            need(left is not None and left[0] in first, "OV: final text")
            got[char[0]] = len(b)
    return [got[v] for v in a]


def ov_text(A, B, rng, defect=None):
    """Any protocol that leaves a character between the two its author saw will
    do, so the slot between them is drawn at random."""
    ready = prepared(A, B)
    if ready is None:
        return
    A, B = ready
    rows, pad, b, a = ov_events(A, B, defect=defect)
    ones = sum(map(sum, A + B))
    need(len(rows) <= 2*ones + 3*len(B) + len(A[0]) and all(len(r[1]) <= 2 for r in rows),
         "OV: linear size, fan-in two")
    line, past, dead = [], [], {}
    for name, (kind, parents, pos, size) in enumerate(rows):
        seen = set(parents).union(*(past[p] for p in parents))
        past.append(seen)
        shown = [i for i, c in enumerate(line) if c[0] in seen and dead.get(c) not in seen]
        if kind == "D":
            dead[line[shown[pos]]] = name
            continue
        need(pos <= len(shown), "OV: position")
        lo = shown[pos-1] + 1 if pos else 0
        hi = shown[pos] if pos < len(shown) else len(line)
        at = rng.randint(lo, hi)
        line[at:at] = [(name, i) for i in range(size)]
    got = ov_read([c for c in line if c not in dead], pad, b, a)
    need(got == [met(v, B) for v in A], "OV: final text")


def triangles(size, rng, defect=None):
    """One key per edge (a, c). Its first primary is undone iff a triangle has it.

    The graph is any graph on `size` vertices. Each edge counts in both
    directions between the copies A, B and C of the vertices.
    """
    edges = {(i, j) for i in range(size) for j in range(i) if rng.random() < 0.5}
    near = {v: sorted({x for e in edges if v in e for x in e} - {v}) for v in range(size)}
    both = sorted((v, x) for v in near for x in near[v])
    h = H.History()
    first = {e: h.put(key=k) for k, e in enumerate(both)}
    dummy = {e: h.put(key=k) for k, e in enumerate(both)}
    if defect != "isolated vertex":
        near = {v: x for v, x in near.items() if x}
    c = {v: h.put(parents=join(h, [first[x, v] for x in near[v]])) for v in near}
    b = {v: h.put(parents=join(h, [c[x] for x in near[v]])) for v in near}
    a = {v: h.put(parents=join(h, [b[x] for x in near[v]])) for v in near}
    for k, (v, x) in enumerate(both):
        h.put("U", [a[v], dummy[v, x]], k)
    ev = L.plain(h)
    need(len(ev) <= 9*len(both) and all(len(e[2]) <= 2 for e in ev), "triangle: linear size")
    undone = L.sweep(ev, range(len(ev)))[1]
    for v, x in both:
        need((first[v, x] in undone) == any(x in near[y] for y in near[v]), "triangle: undone primary")
        need(dummy[v, x] in undone, "triangle: dummy primary")


def reductions():
    rng = random.Random(5)
    for _ in range(300):
        d, N = 4, rng.randrange(2, 12)
        vector = lambda: tuple(int(rng.random() < 0.5) for _ in range(d))
        A, B = ([vector() for _ in range(N)] for _ in "AB")
        ov_text(A, B, rng)
        ov_covers(A, B)
        triangles(rng.randrange(3, 8), rng)
    # A coordinate that B lacks says nothing about the answer.
    for A in ([(1, 0, 0), (1, 1, 0)], [(1, 0, 0), (0, 1, 0)]):
        ov_covers(A, [(1, 0, 0), (1, 1, 0)])
    print("reductions: 300 random instances each of OV covers, OV text, triangles, fan-in two")


# ------------------------------------------------------- limits at admission

def admitted(h, rule, order):
    """IDs taken when each op is judged on arrival and dependents fall with it."""
    taken = set()
    for i in order:
        e = h[i]
        if all(p in taken for p in e.parents) and rule(h, i, taken):
            taken.add(i)
    return taken


def limits():
    m, u, bound = 6, 9, 30
    h = H.line(m, u, True)
    first = list(range(m))
    forward, backward = first + list(range(m, m+u)), first + list(range(m+u-1, m-1, -1))

    def total(h, i, taken):  # pairs so far, an order-dependent budget
        return h[i].kind != "U" or m*(1 + sum(h[j].kind == "U" for j in taken)) <= bound

    def own(h, i, taken):  # pairs of this undo alone, from its past
        return h[i].kind != "U" or m <= bound

    need(admitted(h, own, forward) == admitted(h, own, backward) == set(range(m+u)),
         "limit: a rule on the past takes every sibling")
    a, b = admitted(h, total, forward), admitted(h, total, backward)
    need(a != b and len(a) == len(b), "limit: a budget picks winners by order")
    pairs = m*sum(h[i].kind == "U" for i in admitted(h, own, forward))
    need(pairs > bound, "limit: the union passes the bound of its members")

    # Outside the class: a list of IDs fixed in advance treats siblings apart.
    def named(h, i, taken):
        return h[i].oid < m+2

    c, d = admitted(h, named, forward), admitted(h, named, backward)
    need(c == d == set(range(m+2)), "limit: a fixed list bounds in every order")
    renamed = H.History(replace(e, oid=m+u-1-(e.oid-m)) if e.kind == "U" else e for e in h)
    fair = admitted(renamed, named, forward) == c
    return a == b, fair


# -------------------------------------------------------------------- growth

def no_undo(k):
    """Two branches, k alternations, k rounds of join and fork. No control."""
    h = H.History()
    z, a = h.put(), h.put()
    tips = [z, a]
    for _ in range(k):
        tips[1] = h.put(parents=[tips[1]])
    for i in range(k):
        tips[i % 2] = h.put(parents=[tips[i % 2]])
    for _ in range(k):
        tips = [h.put(parents=tips), h.put(parents=[a])]
    return h


def closed(k, b, d, rounds=True):
    """Exact text V of the nested family, as derived in the record."""
    s = k + k*(k+1)//2
    crossings = k*(2*k+1+k % 2) if rounds else 0
    return (b+k+d)*((k+2+crossings)*s + (2*k*k if rounds else 0))


def costs(k):
    """(name, proved degree in k, value) at one size.

    Covers of 4 with a list limit of 3, not the product's 64: small sizes show
    the degree. With the product's limit such a cover costs no link at all.
    """
    def text(h):
        return M.Text(M.Covers(M.Graph(h), True, 3)).cost

    for name, width, d in (("sparse", 0, 0), ("dense", k, k*k+2*k-1)):
        h = H.nested(k, 4, width)
        x = text(h)
        need(x["visits"] == closed(k, 4, d), "closed form: text V")
        yield f"{name} V, today", 6 if width else 5, x["visits"]
        ev = L.plain(h)
        yield f"{name} units, sweep", 3 if width else 2, swept_text(ev)["units"]
        yield f"{name} tree V, today", 3 if width else 2, M.Covers(M.Graph(h), False, 3).cost["visits"]
        yield f"{name} tree units, sweep", 2 if width else 1, L.sweep(ev, range(len(ev)))[2]
    ev = L.plain(no_undo(k))
    for name, degree, keep in (("no undo shifts, today", 3, False), ("no undo shifts, kept", 2, True)):
        x = L.Text(ev, keep=keep).n
        need(x["replayed"] <= 3*len(ev) or not keep, "kept walker: replay is linear")
        yield name, degree, x["retreats"] + x["advances"]


def kept_nested(k):
    """The kept walker alone, literal, still with the cascades."""
    x = L.Text(L.plain(H.nested(k, 4)), 3, keep=True).n
    need(x["replayed"] <= 3*(4+6*k+1), "kept walker: replay is linear")
    yield "sparse V, kept walker", 4, x["visits"]


def fit(sample, sizes):
    xs = [log(k) for k in sizes]
    mean = sum(xs)/len(xs)
    for row in zip(*(list(sample(k)) for k in sizes), strict=True):
        values = [r[2] for r in row]
        slope = sum((x-mean)*log(v) for x, v in zip(xs, values))/sum((x-mean)**2 for x in xs)
        last = log(values[-1]/values[-2])/(xs[-1]-xs[-2])
        print(f"{row[0][0]:26} proved {row[0][1]}  fitted {slope:.2f}  last step {last:.2f} ", *values)


def growth():
    fit(costs, (8, 16, 32))
    fit(kept_nested, (6, 12, 24))
    print("covers of 65 ops, the product's limit of 64: links today, units by sweeps")
    for k in (8, 16, 32):
        h = H.nested(k)
        x = M.Text(M.Covers(M.Graph(h), True)).cost
        need(x["visits"] == closed(k, 65, 0), "closed form: text V")
        print(f"  k={k}: n {len(h)}, {x['visits']} links, {swept_text(L.plain(h))['units']} units")
    print("local slope of the exact text V from k to 2k, covers of 65:")
    for name, dense in (("sparse, limit 5", 0), ("dense, limit 6", 1)):
        slope = lambda k: log(closed(2*k, 65, dense*(4*k*k+4*k-1)) /
                              closed(k, 65, dense*(k*k+2*k-1)), 2)
        print(f"  {name:16}", *(f"k={k}: {slope(k):.2f}" for k in (4, 12, 48, 200, 1000, 10**4, 10**6)))


# --------------------------------------------------------- negative controls

class CountsYesOnly(L.Tree):
    """Forgets the questions whose answer is no."""
    def ask(self, v, candidate):
        yes = super().ask(v, candidate)
        self.n["questions"] -= not yes
        return yes


def controls():
    rng = random.Random(7)
    A, B = [(1, 1, 0), (0, 1, 1)], [(0, 1, 0), (1, 0, 0), (1, 1, 1)]
    zero = [(0, 1), (1, 0)], [(1, 0), (1, 0), (0, 1)]
    lacking = [(0, 0, 1)], [(1, 0, 0), (1, 1, 0)]
    ev, turn = L.plain(H.nested(4)), L.plain(moves.simple())

    def many(f):
        for _ in range(200):
            f()

    def form(k, rounds):
        x = M.Text(M.Covers(M.Graph(H.nested(k)), True)).cost
        need(x["visits"] == closed(k, 65, 0, rounds), "closed form: text V")

    def plain_form(k, extra):
        x = M.Text(M.Covers(M.Graph(H.nested(k, 65, 0, 0)), True)).cost
        s = k + k*(k+1)//2
        need(x["visits"] == (65+k)*((k+2)*s + extra), "closed form: text V, no rounds")

    def scan(first):
        lone = L.plain(H.line(1, 0, False))  # one op, no undo, no batch
        need(L.sweep(lone, range(1))[2] == first*len(lone), "sweep: units")

    def never_falls(size):
        h, last = H.History(), 0
        for parents in ((), (), (), (0, 1, 2)):  # three roots and their join
            h.put(parents=parents)
            now = size(len(h), sum(len(e.parents) for e in h))
            need(now >= last, "limit: a measure of the graph never falls")
            last = now

    def budget(equal):
        need(limits()[0] == equal, "limit: a budget is the same in every order")

    def allowlist(fair):
        need(limits()[1] == fair, "limit: a fixed list treats siblings alike")

    table = [
        ("a cover with a hole is taken for a prefix", "tree settle: undone_by",
         lambda: L.Tree(ev, 0), lambda: L.Tree(ev, 0, "hole")),
        ("a stack in place of the heap", "text: undone counts",
         lambda: L.Text(tangled()), lambda: L.Text(tangled(), defect="stack")),
        ("only questions answered yes are counted", "agreement: tree counters",
         lambda: agree(H.false_candidates(6)), lambda: agree(H.false_candidates(6), tree=CountsYesOnly)),
        ("the sweep follows one parent", "sweep: tree",
         lambda: candidates(diamond_two()), lambda: candidates(diamond_two(), "first parent only")),
        ("the sweep counts undos that are reverted", "sweep: tree",
         lambda: candidates(redone()), lambda: candidates(redone(), "every undo counts")),
        ("the sweep takes the effect version for the prepare version", "sweep: text version",
         lambda: swept_text(ev, True), lambda: swept_text(ev, True, "effect version")),
        ("a move shifts before it shows and hides", "sequence: shift of an undone op",
         lambda: moves.bits_only(turn, {}), lambda: moves.bits_only(turn, {}, "shift, show, hide")),
        ("a move hides before it shifts", "sequence: flip of an absent op",
         lambda: moves.bits_only(turn, {}), lambda: moves.bits_only(turn, {}, "show, hide, shift")),
        ("cover sizes are added over parents", "summed parents: cover size",
         lambda: summed(L.plain(H.line(5, 3, False))), lambda: summed(diamond())),
        ("the closed form leaves out the rebuilds", "closed form: text V",
         lambda: form(5, True), lambda: form(5, False)),
        ("a coordinate of the OV instance is lost", "OV: cover size",
         lambda: ov_covers(A, B), lambda: ov_covers(A, B, "lost coordinate")),
        ("the padding of the OV text is one short", "OV: final text",
         lambda: many(lambda: ov_text(*zero, rng)),
         lambda: many(lambda: ov_text(*zero, rng, "short padding"))),
        ("a running total is called a function of the graph", "limit: a budget is the same in every order",
         lambda: budget(False), lambda: budget(True)),
        ("a list of IDs fixed in advance is called symmetric", "limit: a fixed list treats siblings alike",
         lambda: allowlist(False), lambda: allowlist(True)),
        ("the first scan is not charged", "sweep: units", lambda: scan(1), lambda: scan(0)),
        ("2n - E is taken for a measure that never falls", "limit: a measure of the graph never falls",
         lambda: never_falls(lambda n, links: n + links), lambda: never_falls(lambda n, links: 2*n - links)),
        ("a coordinate that B lacks settles the answer", "OV: empty cover",
         lambda: ov_covers(*lacking), lambda: ov_covers(*lacking, "unused coordinate")),
        ("an isolated vertex keeps its copies", "triangle: linear size",
         lambda: many(lambda: triangles(3, rng)), lambda: many(lambda: triangles(3, rng, "isolated vertex"))),
        ("the formula without rounds keeps the reads of the rounds", "closed form: text V, no rounds",
         lambda: plain_form(2, 0), lambda: plain_form(2, 8)),
    ]
    for name, check, sound, broken in table:
        sound()
        try:
            broken()
        except Broken as error:
            need(str(error) == check, f"control {name}: {error}")
        else:
            raise SystemExit(f"control not caught: {name}")
        sound()
        print(f"control caught: {name} -> {check}")


def tangled():
    """Reverting s frees both u and its lister r. Whoever visits u first errs."""
    h = H.History()
    h.put()
    a = h.put(key=0)
    u = h.put("U", [a], 0)
    r = h.put("R", [u], targets=[u])
    s = h.put("R", [r], targets=[u, r])
    h.put("R", [s], targets=[s])
    return L.plain(h)


def redone():
    """One op, its undo, and the revert of the undo."""
    h = H.History()
    a = h.put(key=0)
    u = h.put("U", [a], 0)
    h.put("R", [u], targets=[u])
    return L.plain(h)


def diamond_two():
    """Two primaries of one key on two branches, joined by the undo."""
    h = H.History()
    a, b = h.put(key=0), h.put(key=0)
    h.put("U", [a, b], 0)
    return L.plain(h)


if __name__ == "__main__":
    agreement()
    anchors()
    reductions()
    limits()
    growth()
    controls()
    print("OK")
