"""Independent finite checks. Graph rows are bit sets of frozen targets."""
from collections import Counter
from itertools import combinations, permutations, product


def bits(word):
    while word:
        first = word & -word
        yield first.bit_length() - 1
        word ^= first


def graphs(n, primaries=0):
    # Row x may only point to older nodes. A primary has no outgoing edges.
    return product(*(range(1 if x < primaries else 1 << x) for x in range(n)))


def table(n):
    # Bit m of column x gives the input for x in mask m.
    return [sum(1 << m for m in range(1 << n) if m >> x & 1) for x in range(n)]


def truth(g, columns, order=None):
    # Evaluate ALL external masks in parallel, independent of path search.
    live = columns.copy()
    for x in reversed(range(len(g)) if order is None else order):
        for y in bits(g[x]):
            live[y] &= ~live[x]
    return live


def width(g, out, x, y):
    """Number of enabled vertices on a shortest witness, zero if none."""
    front = 1 << y
    seen = g[x]
    size = 2
    while front:
        if front & out:
            return size
        targets = 0
        for v in bits(front):
            targets |= g[v]
        front = targets & ~seen
        seen |= front
        size += 1
    return 0


def keep(g, out):
    return tuple(sum(1 << y for y in bits(row) if width(g, out, x, y))
                 for x, row in enumerate(g))


def edges(g):
    return sum(row.bit_count() for row in g)


def pair(forward, backward, key, answer):
    assert forward.setdefault(key, answer) == answer
    assert backward.setdefault(answer, key) == key


def classifications():
    trials = smaller = classes = 0
    for n in range(1, 7):
        cols = table(n)
        for out in (range(1, 1 << n) if n < 6 else [1]):
            by_graph, by_response = {}, {}
            for g in graphs(n):
                k = keep(g, out)
                assert keep(k, out) == k
                old, new = truth(g, cols), truth(k, cols)
                result = tuple(old[v] for v in bits(out))
                assert result == tuple(new[v] for v in bits(out))
                pair(by_graph, by_response, k, result)
                trials += 1
                smaller += k != g
            classes += len(by_graph)
    print(f"fixed outputs: graphs/queries={trials}, reduced={smaller}, classes={classes}")


def labels(n):
    # Allow the two graphs under comparison to have DIFFERENT topological orders.
    for g in graphs(n):
        for order in permutations(range(n)):
            rows = [0] * n
            for x, y in enumerate(order):
                rows[y] = sum(1 << order[z] for z in bits(g[x]))
            yield tuple(rows), order


def shortest_tests():
    n = 4
    cols = table(n)
    seen = dict(labels(n))
    assert len(seen) == 543
    data = []
    for g, order in seen.items():
        widths = {(x, y): w for x, row in enumerate(g) for y in bits(row)
                  if (w := width(g, 1, x, y))}
        data.append((g, widths, truth(g, cols, order)[0]))
    counts = Counter()
    for (g, left, a), (h, right, b) in combinations(data, 2):
        # Does either graph need an edge absent from the other?
        predicted = min((w for d, other in ((left, h), (right, g))
                         for (x, y), w in d.items() if not (other[x] >> y & 1)),
                        default=0)
        actual = min((m.bit_count() for m in bits(a ^ b)), default=0)
        assert predicted == actual, (g, h, predicted, actual)
        counts[actual] += 1
    print(f"all labelled DAG pairs: {sum(counts.values())}, min support={dict(sorted(counts.items()))}")


def local(g, members):
    return tuple(row if members >> x & 1 else 0 for x, row in enumerate(g))


def forks():
    checked = merged = 0
    for g in graphs(5):
        versions = [m for m in range(32) if all(not g[x] & ~m for x in bits(m))]
        for out in (1, 3, 21):
            k = keep(g, out)
            pieces = {}
            for m in versions:
                pieces[m] = keep(local(g, m), out & m)
                assert pieces[m] == local(k, m)
                checked += 1
            for a, b in combinations(versions, 2):
                if a & b in (a, b):
                    continue
                joined = tuple(x | y for x, y in zip(pieces[a], pieces[b]))
                assert joined == pieces[a | b]
                merged += 1
    print(f"closed restrictions={checked}, incomparable merges={merged}")


def char_value(live, deletes):
    answer = live[0]
    for d in bits(deletes):
        answer &= ~live[d]
    return answer


def char_keep(g, deletes):
    # When insertion 0 acts, none of its direct controllers acts.
    silent = tuple(0 if row & 1 else row for row in g)
    return tuple(x | y for x, y in zip(keep(g, 1), keep(silent, deletes)))


def characters():
    # 0 inserts a character. 1 and 2 are possible deletions. Others are controls.
    cols = table(6)
    by_graph, by_response = {}, {}
    cases = better = 0
    for g in graphs(6, primaries=3):
        raw = truth(g, cols)
        for deletes in (0, 2, 4, 6):
            k = char_keep(g, deletes)
            answer = char_value(raw, deletes)
            assert char_value(truth(k, cols), deletes) == answer
            assert char_keep(k, deletes) == k
            pair(by_graph, by_response, (deletes, k), answer)
            # Equivalent single-output encoding. Only here delete → insertion
            # is a virtual visibility edge, never a signed control target.
            bridge = tuple(deletes >> x & 1 for x in range(len(g)))
            expanded = tuple(a | b for a, b in zip(g, bridge))
            assert truth(expanded, cols)[0] == answer
            assert keep(expanded, 1) == tuple(a | b for a, b in zip(k, bridge))
            better += edges(k) < edges(keep(g, 1 | deletes))
            cases += 1
    print(f"character observations={cases}, gated savings={better}, classes={len(by_graph)}")


def edge(actor, author, level):
    return level if actor == author else 2


def grant(g):
    # One MAIN history. 0 = Alice's insertion. Undo(0) is her own.
    # Compute only D176 levels. No guarded items or proposal sources here.
    author = "AABA"
    level = [0, 1]
    for x in (2, 3):
        level.append(max(edge(author[x], author[y], level[y]) for y in bits(g[x])))
    return level[3]


def receipt_level(actor, crossings):
    # All crossing controls of the explicit source, whether active or not.
    return max((edge(actor, writer, level) for writer, level in crossings), default=0)


def receipts():
    own = (("A", 1),)
    assert receipt_level("B", ()) == 0
    assert receipt_level("A", own) == 1
    assert receipt_level("B", own) == 2
    assert receipt_level("A", own + (("A", 2),)) == 2
    assert receipt_level("A", own + (("B", 1),)) == 2

    # All grants here have the right branch, scope and signed past. Bind the
    # signer and the receipt actor separately, then check ONE grant covers all.
    def passes(signer, actor, grants):
        need = receipt_level(actor, own)
        return any((s, a) == (signer, actor) and adopt and level >= need
                   for s, a, adopt, level in grants)

    delegated = [("B", "A", True, 1)]
    assert passes("B", "A", delegated)
    assert not passes("A", "A", delegated)
    assert not passes("B", "B", delegated)
    assert not passes("B", "B", [("B", "B", True, 1), ("B", "B", False, 2)])
    assert passes("B", "B", [("B", "B", True, 2)])
    print("receipts: explicit scope, actor, signer and one sufficient grant")


def controls():
    # 0 = insertion, 1 = Undo, 2 = Revert(1), 3 = Revert(1, 2).
    g = (0, 1, 2, 6)
    k = keep(g, 1)
    assert k == (0, 1, 2, 2)
    assert truth(g, table(4))[0] == truth(k, table(4))[0]
    assert (grant(g), grant(k)) == (2, 1)
    assert truth(g, table(4))[0] != truth((0, 1, 2, 4), table(4))[0]
    assert truth(g, table(4))[2] != truth(k, table(4))[2]
    # Splitting a frozen source between two fragments defeats merge equality.
    left, right = (0, 1, 2, 2), (0, 1, 2, 4)
    assert tuple(a | b for a, b in zip(keep(left, 1), keep(right, 1))) != k
    # Text can be equal even if the deletion's activity differs.
    hidden = (0, 0, 3)
    assert char_keep(hidden, 2) == (0, 0, 1)
    assert truth(hidden, table(3))[1] != truth(char_keep(hidden, 2), table(3))[1]
    # Two live branches both hide 0, but only one has a second cause.
    assert truth((0, 1, 0), table(3))[0] & (1 << 7) == 0
    assert truth((0, 1, 1), table(3))[0] & (1 << 7) == 0
    assert (truth((0, 1, 0), table(3))[0] ^ truth((0, 1, 1), table(3))[0]) & (1 << 5)
    print("controls: D176 level, transitive reduction, new output, split source, deletion, second cause")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    controls()
    receipts()
    classifications()
    shortest_tests()
    forks()
    characters()
