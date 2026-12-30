"""Independent changes of one mask, and whole-decision support tests."""
from collections import Counter

from check import bits, graphs, table, truth


def path_signs(g, source, root):
    """Count only induced paths. A previous source forbids all shortcuts."""
    todo = [(source, 0, 1)]
    signs = set()
    while todo:
        x, forbidden, sign = todo.pop()
        if x == root:
            signs.add(sign)
            continue
        for y in bits(g[x] & ~forbidden):
            todo.append((y, forbidden | g[x], -sign))
    return signs


def differences(source, col, answer):
    # Compare every mask containing the source to the same mask without it.
    with_source = answer & col[source]
    without = (answer & ~col[source]) << (1 << source)
    signs = set()
    if with_source & ~without:
        signs.add(1)
    if without & ~with_source:
        signs.add(-1)
    return signs


def exhaustive():
    counts = Counter()
    for n in range(2, 7):
        cols = table(n)
        for g in graphs(n):
            answer = truth(g, cols)[0]
            for source in range(1, n):
                got = differences(source, cols, answer)
                assert got == path_signs(g, source, 0)
                counts[tuple(sorted(got))] += 1
    print(f"single inputs={sum(counts.values())}, signs={dict(sorted(counts.items()))}")


def joint():
    # i, u0, u1, u2, r1, r2, A, B, C. All candidates point into the old version.
    g = (0, 1, 1, 1, 4, 8, 2, 16 | 8, 32 | 4)
    cols = table(9)
    answer = truth(g, cols)[0]
    success = {s for s in range(8) if answer >> (63 | (s << 6)) & 1}
    assert success == {1, 7}
    assert all(7 ^ (1 << j) not in success for j in range(3))
    minimal = {s for s in success if all(t & s != t for t in success - {s})}
    stable = {s for s in success if all(t in success for t in range(8) if t & s == s)}
    assert minimal == {1} and stable == {7}
    assert path_signs((0, 1, 2, 6), 3, 0) == {1}
    print("three decisions: minimal={A}, stable={A,B,C}, single removals all fail")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    joint()
    exhaustive()
