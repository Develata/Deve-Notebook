"""Check real-key restrictions separately from arbitrary masks on graph vertices."""
from itertools import product


def family(keys):
    # The insertion is bit 0. All other primary edits delete this character.
    # Each key exists in the document. It may be unrelated to this character.
    return tuple(sum(1 << p for p, k in enumerate(keys) if k == j) for j in range(3))


def possible_old(whole):
    # Zero also covers an already cancelled Undo. An old key can have seen
    # any subset of concurrent deletions, but must see their causal insertion.
    rows = {0}
    for group in whole:
        hit = group
        while hit:
            rows.add(hit | (group & 1))
            hit = (hit - 1) & group
    return sorted(rows)


def combined(hits, selection):
    dead = 0
    for x, row in enumerate(hits):
        if selection >> x & 1:
            dead |= row
    return dead


def response(n, hits):
    # Scalar oracle. The only way to see the insertion is to mask all deletions alone.
    need = (1 << n) - 2
    return tuple(combined(hits, s) == need for s in range(1 << len(hits)))


def form(n, hits):
    forbid, *clauses = (sum(1 << j for j, h in enumerate(hits) if h >> p & 1)
                        for p in range(n))
    choices = {q & ~forbid for q in clauses}
    if 0 in choices:
        return None
    return forbid, tuple(sorted(q for q in choices
                                if not any(r != q and r & q == r for r in choices)))


def evaluate(normal, s):
    return normal is not None and not (normal[0] & s) and all(s & q for q in normal[1])


def exercise(keys, old, whole):
    # The three full-key variables precede the two old Undo variables.
    n = len(keys)
    hits = whole + old
    answer = response(n, hits)
    normal = form(n, hits)
    assert all(evaluate(normal, s) == v for s, v in enumerate(answer))
    dead = combined(old, 3)
    cost = min(((s & 7).bit_count() + int(s >> 3 != 3)
                for s, v in enumerate(answer) if v), default=None)
    remaining = {keys[p] for p in range(1, n) if not dead >> p & 1}
    predicted = None if 0 in keys[1:] else len(remaining) + (dead & 1)
    assert cost == predicted, (keys, old, cost, predicted)

    for k in range(3):
        after = response(n, hits + (whole[k],))
        for s, v in enumerate(after):
            rewritten = (s & 31) | ((1 << k) if s & 32 else 0)
            assert v == evaluate(normal, rewritten)
    for remove in (8, 16, 24):
        after = response(n, tuple(0 if remove >> j & 1 else h for j, h in enumerate(hits)))
        assert all(v == evaluate(normal, s & ~remove) for s, v in enumerate(after))
    return answer, normal, cost


def fixed_horizon():
    # Same fixed frozen set for every new command. The frozen activity is
    # supplied independently, even if the joint state has no signed history.
    tests = possible = rescued = 0
    for length in range(4):
        all_items = (1 << (length + 1)) - 1
        deletes = all_items ^ 1
        for ds in product(range(3), repeat=length):
            keys = (0, *ds)
            whole = family(keys)
            for old in product(possible_old(whole), repeat=2):
                past = combined(old, 3)
                outcomes = [combined(whole + old, s) for s in range(32)]
                for frozen in range(1 << (length + 1)):
                    if frozen and not frozen & 1:
                        continue  # Freezing a deletion also freezes its insertion.
                    free = all_items ^ frozen
                    needed = {keys[p] for p in range(1, length + 1)
                              if (free & ~past) >> p & 1}
                    same_free = bool((whole[0] & deletes & free) and (free & 1))
                    for active in range(frozen + 1):
                        if active & ~frozen:
                            continue
                        cost = min(((s & 7).bit_count() + int(s >> 3 != 3)
                                    for s, dead in enumerate(outcomes)
                                    if (active | (free & ~dead)) == 1), default=None)
                        fatal = (frozen & ~active & 1) or (deletes & active) or same_free
                        expected = None if fatal else len(needed) + (past & free & 1)
                        assert cost == expected, (keys, old, frozen, active, cost, expected)
                        tests += 1
                        possible += cost is not None
                        rescued += cost is not None and bool(whole[0] & deletes & free)
    assert rescued > 0
    print(f"fixed horizon: cases={tests}, recoverable={possible}, same-key exceptions={rescued}")


def check():
    by_answer, by_form = {}, {}
    count = hidden = 0
    costs = set()
    for length in range(4):
        for ds in product(range(3), repeat=length):
            keys = (0, *ds)
            whole = family(keys)
            for old in product(possible_old(whole), repeat=2):
                answer, normal, cost = exercise(keys, old, whole)
                assert by_answer.setdefault(answer, normal) == normal
                assert by_form.setdefault(normal, answer) == answer
                count += 1
                hidden += cost is None
                if cost is not None:
                    costs.add(cost)
    print(f"intent cases={count}, permanently hidden={hidden}, classes={len(by_form)}")
    print(f"minimum commands={sorted(costs)}, update comparisons={count * (3*64 + 3*32)}")

    # One or two concurrent same-key deletions are indistinguishable at
    # full tip, yet an Undo that had seen only the first separates them.
    assert response(2, family((0, 1))) == response(3, family((0, 1, 1)))
    assert response(2, (2,))[1] and not response(3, (2,))[1]
    # A split horizon can make a same-key deletion independently targetable.
    assert response(2, family((0, 0)) + (2,))[8]
    print("outside scope: late partial coverage and split horizon both distinguish")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    check()
    fixed_horizon()
