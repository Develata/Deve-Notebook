"""Independent complete-history oracle, all small typed graphs, late references."""
from collections import Counter
from itertools import combinations, product

from reader import Boundary, Image, Kept, Missing, covered


def subsets(items):
    values = tuple(items)
    for i in range(len(values) + 1):
        yield from map(frozenset, combinations(values, i))


def maximal(s, past):
    return s.difference(*(past[x] for x in s))


def bits(s):
    return sum(1 << e for e in s)


def closure(edges):
    # Work to a fixed point without using the reader's frontier recurrence.
    out = list(edges)
    while True:
        new = [row.union(*(out[x] for x in row)) for row in out]
        if new == out:
            return out
        out = new


def graphs(n):
    ids = tuple(range(n))
    pairs = list(combinations(ids, 2))
    for tracks in product((frozenset('a'), frozenset('b'), frozenset('ab')), repeat=n):
        # None: absent. Empty: evidence only. Any other set: parents
        # on exactly those tracks. Equal endpoints on several tracks bind
        # to one indivisible event, not successive internal observations.
        choices = [(None, *subsets(tracks[x] & tracks[y])) for x, y in pairs]
        for labels in product(*choices):
            deps = [set() for _ in ids]
            p = {d: [set() for _ in ids] for d in 'ab'}
            for (x, y), mask in zip(pairs, labels):
                if mask is not None:
                    deps[y].add(x)
                    for d in mask:
                        p[d][y].add(x)
            yield tracks, deps, closure(deps), {d: closure(rows) for d, rows in p.items()}


def batch(n, counts):
    ids = frozenset(range(n))
    cases = tuple(subsets(ids))
    for tracks, deps, past, order in graphs(n):
        counts['graphs'] += 1
        entire = {q: q.union(*(past[i] for i in q)) for q in cases}
        scope = {d: frozenset(i for i in ids if d in tracks[i]) for d in 'ab'}
        must = {q: maximal(full & scope['a'], past) | maximal(full & scope['b'], past)
                for q, full in entire.items()}
        for cut in cases:
            live = ids - cut
            if any(not (cut & scope[d]) <= order[d][r] for r in live for d in tracks[r]):
                continue
            counts['safe'] += 1
            kept = {i: Kept(tracks[i], frozenset(deps[i])) for i in live}
            heads = {d: (maximal(cut & scope[d], order[d]), maximal(cut & scope[d], past))
                     for d in 'ab'}
            # Different homes and different valid ways to cover a slice.
            # Identical boundary rows need only be tested once.
            candidates = {}
            for e in cut:
                choices = set()
                for home in tracks[e]:
                    d = 'b' if home == 'a' else 'a'
                    section = frozenset(past[e] & scope[d])
                    minimum = maximal(section, past)
                    for extra in subsets(section - minimum):
                        choices.add(Boundary(minimum | extra, bits(past[e] | {e})))
                candidates[e] = choices
            for rows in product(*candidates.values()):
                counts['images'] += 1
                image = Image(kept, cut, dict(zip(candidates, rows)))
                tops = {d: h[1] for d, h in heads.items()}
                for subset in subsets(live):
                    assert image.maxima(subset, tops) == maximal(subset | cut, past)
                    counts['frontiers'] += 1
                for q, past_q in entire.items():
                    got = image.read(q)
                    assert got.live == past_q - cut
                    assert must[q] <= got.cover() <= past_q
                    # W(i) is a distinct basis bit for every event. Taking any
                    # union of columns gives the result for that binary marking.
                    all_windows = got.history | bits(got.live)
                    assert all_windows == bits(past_q)
                    for d in 'ab':
                        p_heads, l_heads = heads[d]
                        actual = l_heads if d in got.touched else l_heads & got.named
                        assert actual == l_heads & past_q
                        want = cut & scope[d] <= past_q
                        assert covered(got, d, p_heads, l_heads) == want
                        if covered(got, d, p_heads) is None:
                            counts['unknown_true' if want else 'unknown_false'] += 1
                        else:
                            assert want
                    counts['queries'] += 1


def require_missing(call):
    try:
        call()
    except Missing:
        return
    raise AssertionError('missing inputs must not be guessed')


def controls():
    # A retained root meets a late reference y. Old x on a second
    # track is also named in the row, without a boundary record of its own.
    keep = {7: Kept(frozenset('c'), frozenset([2])),
            5: Kept(frozenset('d'), frozenset())}
    old = frozenset([2, 9])
    y = Boundary(frozenset([9, 5]), 1)
    image = Image(keep, old, {})
    require_missing(lambda: image.read([7]))
    image.rows[2] = y
    assert image.read([7]).live == {7, 5}
    assert image.read([7]).cover() == {2, 9, 5, 7}
    assert image.windows([7], {5: 0, 7: 2}) == 3
    require_missing(lambda: image.windows([7], {7: 2}))
    require_missing(lambda: image.read([111]))
    require_missing(lambda: image.read([9]))
    assert covered(image.read([7]), 'b', {9}, {9})
    # A record validated at a different start must not be reused as a
    # cached live-only result. Node 9 has become live upon rolling back b.
    earlier = Image({**keep, 9: Kept(frozenset('b'), frozenset())}, old - {9}, image.rows)
    assert earlier.read([7]).live == {7, 5, 9}
    stale = earlier._replace(rows={2: Boundary(frozenset([5]), 1)})
    assert stale.read([7]).live != earlier.read([7]).live
    assert Image(keep, old, {2: Boundary(y.other, 0)}).windows([7], {5: 0, 7: 2}) == 2
    # Taking only global maxima before restricting to each track would
    # hide the older retained 5 behind the deleted 9 on another track.
    lost = Image(keep, old, {2: Boundary(frozenset([9]), 1)})
    assert lost.read([7]).live == {7}
    # A new stop on track e is built from just the receiver's output.
    relay = Boundary(image.read([7]).cover(), image.windows([7], {5: 0, 7: 2}) | 4)
    later = Image(keep, old | {11}, {2: y, 11: relay})
    assert later.read([11]).live == {7, 5}
    assert later.windows([11], {5: 0, 7: 2}) == 7
    require_missing(lambda: image.maxima({7}, {'b': {9}}))
    require_missing(lambda: image.maxima({111}, {}))


def lower_bound(k):
    # k first-track heads. Each x_i may be a dependency of y via evidence.
    # g -> f supply a taller independent foreign path. Separate live r_i
    # each refer to one head, so even the test roots are always antichains.
    cut = frozenset(range(k))
    y = k - 1
    g, f = k, k + 1
    views = set()
    signatures = set()
    for extra in subsets(cut - {y}):
        edges = [set([g]) for _ in cut] + [set(), {g}] + [{x} for x in range(k)]
        edges[y] = {f} | set(extra)
        past = closure(edges)
        old = maximal(cut, past)
        assert old == cut - extra
        height = [0] * len(edges)
        height[f] = 1
        for i in cut - {y}:
            height[i] = 1
        height[y] = 2
        for i in cut:
            assert height[i] == 1 + max(height[x] for x in edges[i])
        rows = {i: Boundary(frozenset(maximal(past[i] - cut, past)), 0) for i in cut}
        kept = {i: Kept(frozenset('b'), frozenset(edges[i]))
                for i in range(len(edges)) if i not in cut}
        views.add((tuple(height[:k]), tuple(sorted(rows.items())), tuple(sorted(kept.items()))))
        image = Image(kept, cut, rows)
        values = []
        for chosen in subsets(cut):
            roots = frozenset(k + 2 + i for i in chosen)
            assert maximal(roots, past) == roots
            want = cut <= roots.union(*(past[x] for x in roots))
            assert covered(image.read(roots), 'a', cut, old) == want
            values.append(want)
        signatures.add(tuple(values))
    assert len(views) == 1 and len(signatures) == 2 ** (k - 1)
    return len(signatures)


def pairs(n):
    # n-by-n optional evidence edges. All x_i and y_j have the same
    # final descendant s. Even every internal boundary row is supplied.
    g, f = 0, 1
    xs = frozenset(range(2, n + 2))
    ys = frozenset(range(n + 2, 2 * n + 2))
    s = 2 * n + 2
    cut = xs | ys | {s}
    fixed = set()
    answers = set()
    for matrix in product(tuple(subsets(xs)), repeat=n):
        edges = [set(), {g}] + [{g} for _ in xs]
        edges.extend({f} | row for row in matrix)
        edges.append(set(xs | ys))
        past = closure(edges)
        heights = []
        for inputs in edges:
            heights.append(max((heights[p] + 1 for p in inputs), default=0))
        rows = tuple((i, heights[i], frozenset(maximal(past[i] - cut, past)))
                     for i in sorted(cut))
        assert maximal(cut, past) == {s}
        fixed.add(rows)
        answers.add(tuple(maximal({x, y}, past) == {x, y}
                          for x in sorted(xs) for y in sorted(ys)))
    assert len(fixed) == 1 and len(answers) == 2 ** (n * n)
    return len(answers)


if __name__ == '__main__':
    if not __debug__:
        raise RuntimeError('assertions required')
    controls()
    print('distinguishable coverage functions', [lower_bound(k) for k in range(1, 10)])
    print('distinguishable pair tests', [pairs(n) for n in range(1, 4)])
    counts = Counter()
    for n in range(5):
        batch(n, counts)
        print('through', n, dict(counts), flush=True)
