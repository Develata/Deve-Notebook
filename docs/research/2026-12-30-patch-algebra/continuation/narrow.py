"""Downward-closed Undo bases for one character, without a freeze or a Decline."""
from itertools import product

from refine import bits


def orders(n):
    # One intent key for potential deletions. The insertion has its own key.
    for dag in product(*(range(1 << x) for x in range(n))):
        if all(not dag[y] & ~row for row in dag for y in bits(row)):
            yield dag


def maxima(dag, targets):
    selected = targets
    for x in bits(targets):
        selected &= ~dag[x]
    return selected


def summarize(dag, targets, labels):
    top = maxima(dag, targets)
    return top, tuple(hit & (top | (1 << len(dag))) for hit in labels)


def visible(targets, masked, ins):
    return not masked & ins and not targets & ~masked


def check():
    cases = classes = strict = cuts = extensions = 0
    for n in range(1, 5):
        ins = 1 << n
        for dag in orders(n):
            ideals = [q for q in range(ins) if all(not dag[x] & ~q for x in bits(q))]
            by_state, by_answer = {}, {}
            for x, y in product([ins, *ideals], repeat=2):
                # Arbitrary subsets of two older, still effective Undo names.
                tests = tuple(old | late for old in (0, x, y, x | y) for late in ideals)
                for deletes in range(ins):
                    summary = summarize(dag, deletes, (x, y))
                    top, (a, b) = summary
                    direct = tuple(visible(deletes, m, ins) for m in tests)
                    reduced = tuple(visible(top, old | late, ins)
                                    for old in (0, a, b, a | b) for late in ideals)
                    assert direct == reduced
                    assert by_answer.setdefault(direct, summary) == summary
                    assert by_state.setdefault(summary, direct) == direct
                    # A fresh control contributes one new coverage column.
                    for late in ideals:
                        assert summarize(dag, deletes, (x, y, late)) == (
                            top, (a, b, late & top))
                        extensions += 1
                    # A Redo drops its column, including at surviving maxima.
                    assert summarize(dag, deletes, (0, y)) == (top, (0, b))
                    cases += 1
                    strict += top != deletes
            classes += len(by_answer)
            for a, b in product(range(ins), repeat=2):
                assert maxima(dag, a | b) == maxima(dag, maxima(dag, a) | maxima(dag, b))
                cuts += 1
    print("narrow", dict(cases=cases, classes=classes, strict=strict, unions=cuts,
                         additions=extensions))


def examples():
    # Two incomparable deletions. A full-key query cannot tell which
    # additional deletion hit this identity. A narrow one separates them.
    assert [visible(1, m, 4) for m in (0, 3)] == [visible(3, m, 4) for m in (0, 3)]
    assert visible(1, 1, 4) and not visible(3, 1, 4)
    assert maxima((0, 0), 3) == 3
    # A causal successor replaces the earlier mark, but not for queries
    # that can mask just the newer item in violation of downward closure.
    assert maxima((0, 1), 3) == 2
    assert visible(2, 2, 4) and not visible(3, 2, 4)
    # Two branch-local live lists must not be merged by OR. The right
    # branch has retained the cancellation of the left branch's old Undo.
    assert visible(1, 1 | 0, 2) and not visible(1, 0, 2)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    examples()
    check()
