"""Deterministic checks of the finite mathematical models. No application imports or I/O."""

from collections import Counter, deque
from itertools import combinations, combinations_with_replacement, permutations, product
from math import inf

count = Counter()


def bits(n):
    return range(1 << n)


def normalize(path):
    # Integer labels are original input slots. Literals are strings.
    source, target = [], []
    for insert, i, a in path:
        while len(target) < i + int(not insert):
            target.append(len(source))
            source.append(len(source))
        if insert:
            target.insert(i, a)
        else:
            old = target.pop(i)
            if isinstance(old, int):
                source[old] = a
            elif old != a:
                return None
    return tuple(source), tuple(target)


def direct(path, word):
    for insert, i, a in path:
        if insert and i <= len(word):
            word = word[:i] + a + word[i:]
        elif not insert and i < len(word) and word[i] == a:
            word = word[:i] + word[i + 1:]
        else:
            return None
    return word


def apply_form(form, word):
    if form is None:
        return None
    p, q = form
    if len(word) < len(p) or any(isinstance(a, str) and word[i] != a for i, a in enumerate(p)):
        return None
    return "".join(word[a] if isinstance(a, int) else a for a in q) + word[len(p):]


def templates():
    alphabet = list(product((True, False), range(3), "ab"))
    inputs = ["".join(w) for n in range(7) for w in product("ab", repeat=n)]
    tables, forms = {}, {}
    for depth in range(5):
        for path in product(alphabet, repeat=depth):
            form = normalize(path)
            table = tuple(direct(path, w) for w in inputs)
            assert tables.setdefault(form, table) == table
            assert forms.setdefault(table, form) == form
            count["template paths"] += 1
            count["direct evaluations"] += len(inputs)
    for form, table in tables.items():
        assert tuple(apply_form(form, w) for w in inputs) == table
    count["distinct templates"] = len(forms)
    short = [p for n in range(3) for p in product(alphabet, repeat=n)]
    for x, y in product(short, repeat=2):
        xy, yx = normalize(x + y), normalize(y + x)
        assert (xy == yx) == (tables[xy] == tables[yx])
        count["composite pairs"] += 1
        count["both zero"] += xy is None and yx is None
        count["equal nonzero"] += xy is not None and xy == yx


def residuals():
    # p represents the already composed u b. Exhaust the possible residual b'.
    maps = []
    for seq in product((0, 1, 2, None), repeat=3):
        f = {i: a for i, a in enumerate(seq) if a is not None}
        if len(set(f.values())) == len(f):
            maps.append(f)

    def compose(f, g):
        return {i: g[j] for i, j in f.items() if j in g}

    for p, w in product(maps, repeat=2):
        solutions = [r for r in maps if set(r.values()) <= w.keys() and compose(r, w) == p]
        inverse = {j: i for i, j in w.items()}
        expected = [compose(p, inverse)] if set(p.values()) <= inverse.keys() else []
        assert solutions == expected
        count["residual pairs"] += 1


def positions():
    # Exact domains matter. A short input must still be rejected after padding.
    def insert(w, i, a):
        return w[:i] + a + w[i:] if i <= len(w) else None

    def edit(w, e, tag):
        i, deletion, insertion = e
        if i + deletion <= len(w):
            return w[:i] + tuple((tag, j) for j in range(insertion)) + w[i + deletion:]

    for n in range(7):
        for word in product("ab", repeat=n):
            w = "".join(word)
            for a, i in product("ab", range(8)):
                for j in range(i, 10):
                    pad = "a" * (j - i)
                    padded = insert(pad + w, j, a)
                    if padded is not None:
                        assert padded.startswith(pad)
                        padded = padded[len(pad):]
                    assert padded == insert(w, i, a)
                    count["padding"] += 1

    for n in range(11):
        w = tuple(range(n))
        ins = [(i, 0, k) for i in range(n + 1) for k in (1, 2, 3)]
        dels = [(i, k, 0) for i in range(n) for k in range(1, n - i + 1)]
        for x, y in product(ins + dels, repeat=2):
            if x[1] and y[2]:
                continue  # Count the mixed case only once.
            xy = edit(edit(w, x, "X"), y, "Y")
            yx = edit(edit(w, y, "Y"), x, "X")
            if xy is None or yx is None:
                continue
            assert (xy == yx) == bool(x[1] and y[1] and x[0] == y[0])
            count["raw pairs"] += 1
            count["raw equal"] += xy == yx


def frozen():
    # Three independently named common-base edits. Compare a gap-wise specification
    # with incremental insertion and per-identity tags in all six delivery orders.
    for n in range(7):
        ops = [(i, i) for i in range(n + 1)] + list(combinations(range(n + 1), 2))
        for triple in product(ops, repeat=3):
            count["triples"] += 1
            expected = []
            for s in bits(3):
                word = []
                for i in range(n + 1):
                    hidden = False
                    for j, (l, r) in enumerate(triple):
                        if s >> j & 1:
                            if l == r == i:
                                word.append(n + j)
                            hidden |= l <= i < r
                    if i < n and not hidden:
                        word.append(i)
                expected.append(word)
            for order in permutations(range(3)):
                # Tuple (rank, identity, insert bit, delete bits). Rank breaks ties by j.
                cells = [(4 * i + 3, i, 8, 0) for i in range(n)]
                for j in order:
                    l, r = triple[j]
                    if l == r:
                        cells.append((4 * l + j, n + j, 1 << j, 0))
                        cells.sort()
                    else:
                        cells = [(k, c, a, d | (1 << j) if l <= c < r else d)
                                 for k, c, a, d in cells]
                for s in bits(3):
                    actual = [c for _, c, a, d in cells if a & (8 | s) and not d & s]
                    assert actual == expected[s]
                    count["frozen views"] += 1


def ideals():
    for n in range(6):
        labels = list(range(n))
        arcs = list(combinations(labels, 2))
        for code in bits(len(arcs)):
            pred = [0] * n
            for j, (u, v) in enumerate(arcs):
                if code >> j & 1:
                    pred[v] |= 1 << u
            if any(pred[u] & ~pred[v] for u, v in arcs if pred[v] >> u & 1):
                continue  # Only transitively closed relations, with a fixed topological labelling.
            count["posets"] += 1
            states = {s for s in bits(n) if all(not (s >> i & 1) or not (p & ~s)
                                                for i, p in enumerate(pred))}
            flips = {s: [i for i in labels if s ^ (1 << i) in states] for s in states}
            for s in states:
                dist = {s: 0}
                q = deque([s])
                while q:
                    x = q.popleft()
                    for i in flips[x]:
                        y = x ^ (1 << i)
                        if y not in dist:
                            dist[y] = dist[x] + 1
                            q.append(y)
                for t in states:
                    assert dist.get(t, inf) == (s ^ t).bit_count()
                    count["distances"] += 1
                for i in flips[s]:
                    for j in flips[s ^ (1 << i)]:
                        if i == j:
                            continue
                        independent = not (pred[i] >> j & 1 or pred[j] >> i & 1)
                        assert ((s ^ (1 << j)) in states) == independent
                        count["signed pairs"] += 1


def gate_tables(n, k, b):
    # Bit s in a table represents the value at the active subset s.
    def unions(width):
        tables = {0}
        for p in bits(n):
            if p.bit_count() <= width:
                term = sum(1 << s for s in bits(n) if s & p == p)
                tables |= {v | term for v in tables}
        return tables

    yes, no = unions(k), unions(b)
    return {x & ~y for x in yes for y in no}


def frontiers():
    # Freezing the same original events, compare the full powerset of lower
    # ideals with unions of <=2 principal pasts. Check every unary gate type.
    for n in range(5):
        nodes = range(n)
        edges = list(combinations(nodes, 2))
        for code in bits(len(edges)):
            past = [1 << i for i in nodes]
            for j, (u, v) in enumerate(edges):
                if code >> j & 1:
                    past[v] |= 1 << u
            if any(past[u] & ~past[v] for u, v in edges if past[v] >> u & 1):
                continue
            all_sets = [s for s in bits(n) if all(not (s >> i & 1) or not p & ~s
                                                  for i, p in enumerate(past))]
            small = {x | y for x in [0] + past for y in [0] + past}
            assert small <= set(all_sets)
            mask = sum(1 << s for s in small)
            # One required insertion (or constant baseline), arbitrary delete blockers.
            tables = {sum(1 << s for s in all_sets if s & p == p and not s & d)
                      for p in [0] + [1 << i for i in nodes] for d in bits(n)}
            assert len({t & mask for t in tables}) == len(tables)
            for x, y in combinations_with_replacement(tables, 2):
                assert not x & y or x & y & mask
                count["frontier pairs"] += 1
    # All redos have all undos as parents. The faulty reader misses only the
    # last redo's target. At every earlier cut, at least one undo still acts.
    for m in range(2, 10):
        u = [1] * m
        for chosen in bits(m):
            good = u + [2 << i for i in range(m) if chosen >> i & 1]
            bad = u + [2 << (i if i < m - 1 else 0) for i in range(m) if chosen >> i & 1]
            differs = (blocked(good) ^ blocked(bad)) & 1
            assert differs == (chosen == (1 << m) - 1)
            count["wide frontiers"] += 1


def small_queries():
    for n, k, b in [(4, 1, 1), (4, 1, 2), (5, 2, 1)]:
        tables = gate_tables(n, k, b)
        def limited(r):
            return sum(1 << s for s in bits(n) if s.bit_count() <= r)

        # Different unary outputs must be distinguishable on small sets.
        mask = limited(k + b)
        assert len({t & mask for t in tables}) == len(tables)
        count["distinct gates"] += len(tables)
        # Every co-visible pair has a small witness.
        mask = limited(2 * k)
        for x, y in combinations_with_replacement(tables, 2):
            assert not x & y or x & y & mask
            count["gate pairs"] += 1
        # Necessity of k+b, and of 2k observations for relative order.
        for size, order in ((k + b, False), (2 * k, True)):
            p, q = (1 << k) - 1, ((1 << size) - 1) ^ ((1 << k) - 1)
            for s in bits(size):
                x, y = s & p == p, s & q == q
                if order:
                    a, z = "x" * x + "y" * y, "y" * y + "x" * x
                else:
                    a, z = "x" * x, "x" * (x and not y)
                assert (a != z) == (s == (1 << size) - 1)


def blocked(targets, seed=0):
    for i in reversed(range(len(targets))):
        if not seed & (2 << i):
            seed |= targets[i]
    return seed


def graph_truth(targets):
    # Reference uses a recursive query over incoming edges for each ID.
    def active(i):
        return not any(active(j) for j in range(i + 1, len(targets) + 1)
                       if targets[j - 1] >> i & 1)

    return sum(1 << i for i in range(len(targets) + 1) if not active(i))


def controls():
    # Bit 0 is the inserted x. Each control is either an Undo covering x or
    # a Revert targeting a nonempty subset of strictly older controls.
    for n in range(7):
        choices = [[1] + [2 * t for t in range(1, 1 << i)] for i in range(n)]
        for events in product(*choices):
            oracle = graph_truth(events)
            assert blocked(events) == oracle
            count["control graphs"] += 1
            for cut in range(n + 1):
                if 1 in events[cut:]:
                    continue
                # Evaluate the new section with unchanged global ID numbering.
                old = (1 << (cut + 1)) - 1
                edge = blocked((0,) * cut + events[cut:]) & old
                assert blocked(events[:cut], edge) == oracle & old
                count["control cuts"] += 1
    # x, u1, u2, R(u1), R(u2).
    assert blocked([1, 1, 2]) & 1 and not blocked([1, 1, 2, 4]) & 1
    # At every tested depth a new parallel canceller cannot be detected
    # until the shared last member of the chain is itself addressable.
    for d in range(1, 10):
        chain = [1 << i for i in range(d + 1)]
        rival = chain + [chain[-1]]
        for mask in bits(d):
            assert (blocked(chain, 2 * mask) ^ blocked(rival, 2 * mask)) & 1 == 0
            count["shallow probes"] += 1
        top = 2 << d
        assert (blocked(chain, top) ^ blocked(rival, top)) & 1
        count["distinguishing probes"] += 1


def minima(family):
    return tuple(sorted(x for x in family if not any(y != x and y & x == y for y in family)))


def normal_forms():
    for m in range(5):
        full = (1 << m) - 1
        # The last surviving U_i can be read by cancelling all other U_j.
        for s in bits(m):
            result = sum(1 << i for i in range(m) if s & ~(full ^ (1 << i)))
            assert result == s
        for size in range(4):
            for ds in combinations_with_replacement(bits(m), size):
                for a in bits(m):
                    reduced = {d & ~a for d in ds}
                    normal = None if 0 in reduced else (a, minima(reduced))
                    # Independent reconstruction from observed successful queries alone.
                    good = {y for y in bits(m) if not y & a and all(y & d for d in ds)}
                    recovered = None
                    if good:
                        allowed = 0
                        for y in good:
                            allowed |= y
                        failed = {allowed ^ y for y in bits(m) if not y & ~allowed and y not in good}
                        # Every immediate proper subset must pass, since failures are
                        # upward closed in the set of excluded eligible names.
                        core = tuple(sorted(z for z in failed if all(
                            z ^ (1 << i) not in failed for i in range(m) if z >> i & 1
                        )))
                        recovered = (full ^ allowed, core)
                    assert normal == recovered
                    count["antichain models"] += 1


def examples():
    # A raw-coordinate tie breaker Y < X cannot recover two collapsed gaps.
    events = [(1, 1, "X"), (2, 0, "Y")]

    def render(collapsed):
        ranked = [(gap - int(collapsed and gap > 1), tie, ch) for gap, tie, ch in events]
        return "a" + "".join(ch for _, _, ch in sorted(ranked)) + "c"

    assert (render(False), render(True)) == ("aXYc", "aYXc")
    # After U hides X, identity-preserving D must move from coordinate 1 to 2.
    word = "aXb"
    during = word.replace("X", "")
    victim = during[1]
    assert word.replace(victim, "") == "aX"
    assert word[:1] + word[2:] != word.replace(victim, "")

    # D96 text projection, conditional on frozen order and no additional masks.
    def view(x, y, z):
        return "ab" + "3" * z + "11" * (x * y) + "2" * (x * (1 - z)) + "2" * x

    probes = [(1, 0, 0), (1, 0, 1), (1, 1, 1), (0, 1, 1), (1, 1, 1), (1, 1, 0)]
    assert [view(*v) for v in probes] == ["ab22", "ab32", "ab3112", "ab3", "ab3112", "ab1122"]


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions must be enabled")
    tests = (templates, residuals, positions, frozen, ideals, frontiers, small_queries,
             controls, normal_forms, examples)
    for test in tests:
        test()
    print("\n".join(f"{label} = {count[label]}" for label in sorted(count)))
