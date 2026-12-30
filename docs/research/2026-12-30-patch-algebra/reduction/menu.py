"""Compare direct button presses, cone rows, and all antitone row tables."""
from itertools import combinations, product

from check import bits, graphs, pair, table, truth
from cones import cone


def meet(sets, indices):
    value = sets[0]  # Row zero is permanent, including an arbitrary base mask.
    for i in indices:
        value &= sets[i]
    return value


def direct(scopes, masks, buttons):
    # Simulate a batch of button presses removing entire names. Repeats have
    # no effect. masks[i] is the complement of the local targets of name i.
    result = []
    for pressed in range(1 << buttons):
        surviving = (1 << len(scopes)) - 1
        for j in bits(pressed):
            for i, scope in enumerate(scopes):
                if scope >> j & 1:
                    surviving &= ~(1 << i)
        result.append(meet(masks, bits(surviving)))
    return result


def compare(g, out, scopes, buttons):
    n = len(g)
    cols = table(n)
    masks = range(1 << n)
    norm = [cone(g, out, m) for m in masks]
    answers = []
    for m in masks:
        live = truth(g, [v if m >> i & 1 else 0 for i, v in enumerate(cols)])
        answers.append(tuple(live[i] for i in bits(out)))

    # The raw model operates on names. The reconstruction knows only one
    # normalized row per distinct scope, with no name-to-target mapping.
    full = (1 << buttons) - 1
    labels = sorted(set(scopes))
    read = [[i for i, q in enumerate(labels) if not q & pressed]
            for pressed in range(full + 1)]
    by_row, by_response = {}, {}
    cases = 0
    for masks_by_name in product(masks, repeat=len(scopes)):
        raw = direct(scopes, masks_by_name, buttons)
        rows = tuple(norm[raw[full ^ q]] for q in labels)
        reconstructed = tuple(norm[meet(rows, indices)] for indices in read)
        assert reconstructed == tuple(norm[m] for m in raw)
        pair(by_row, by_response, rows, tuple(answers[m] for m in raw))
        cases += 1

    # Enumerate all decreasing maps without referring to a history.
    constraints = [(i, j) for i, x in enumerate(labels) for j, y in enumerate(labels)
                   if x != y and x & y == x]
    predicted = {rows for rows in product(set(norm), repeat=len(labels))
                 if all(not rows[j] & ~rows[i] for i, j in constraints)}
    assert predicted == set(by_row)
    for rows in predicted:
        raw = direct(labels, rows, buttons)
        assert tuple(answers[m] for m in raw) == by_row[rows]
    # Each row can carry a distinction invisible to all other rows.
    for i in range(len(labels)):
        assert len({r[:i] + r[i + 1:] for r in predicted}) < len(predicted)
    return cases, len(predicted)


def examples():
    # Left cancels a,c. Right cancels b,c. Reading i is the only output.
    assert compare((0,), 1, (0, 1, 2, 3), 2) == (16, 6)
    # With three independent buttons the eight possible tests need four rows.
    assert compare((0,), 1, (0, 1, 2, 4), 3) == (16, 9)
    # Two names always cancelled together. The second permanent name can
    # merge with the base. Both statements hold for nontrivial local graphs.
    a = compare((0, 1, 2), 1, (0, 1, 2), 2)
    assert a[1] == compare((0, 1, 2), 1, (0, 0, 1, 1, 2), 2)[1]
    print("menus: overlapping=6, independent=9, duplicate and permanent scopes")


def exhaustive():
    cases = classes = trials = 0
    for n in range(1, 4):
        for g in graphs(n):
            for k in range(4):
                for scopes in combinations(range(1, 8), k):
                    count, kinds = compare(g, 1, (0, *scopes), 3)
                    cases += count
                    classes += kinds
                    trials += 1
    print(f"menus/graphs={trials}, external assignments={cases}, classes={classes}")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    examples()
    exhaustive()
