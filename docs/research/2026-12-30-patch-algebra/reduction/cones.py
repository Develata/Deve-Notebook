"""Boundary messages for fixed outputs on a fixed, known local DAG."""
from check import bits, graphs, pair, table, truth


def cone(g, out, available):
    # Older targets are already decided when a controller is considered.
    alive = out & available
    for v in bits(available):
        if g[v] & alive:
            alive |= 1 << v
    return alive


def exhaustive():
    tests = classes = products = 0
    for n in range(1, 6):
        cols = table(n)
        choices = range(1 << n)
        for g in graphs(n):
            for out in (range(1, 1 << n) if n < 5 else [1, 21]):
                by_cone, by_response = {}, {}
                results = [cone(g, out, s) for s in choices]
                for s, c in enumerate(results):
                    live = truth(g, [col if s >> i & 1 else 0 for i, col in enumerate(cols)])
                    answer = tuple(live[i] for i in bits(out))
                    pair(by_cone, by_response, c, answer)
                    assert results[c] == c
                    tests += 1
                    for t, other in enumerate(results):
                        assert results[s & t] == results[c & other]
                        products += 1
                classes += len(by_cone)
    print(f"external states={tests}, response classes={classes}, intersections={products}")


def chain_and_fan():
    for m in range(1, 11):
        chain = (0,) + tuple(1 << i for i in range(m))
        fan = (0,) + (1,) * m
        allowed = range(1, 1 << (m + 1), 2)  # insertion itself is always enabled
        assert len({cone(chain, 1, s) for s in allowed}) == m + 1
        assert len({cone(fan, 1, s) for s in allowed}) == 1 << m
        # One named remote blocker per control. Cancel all other blockers,
        # then test the prefix through j. Each answer recovers bit j.
        answers = set()
        for s in allowed:
            result = []
            for j in range(1, m + 1):
                prefix = (1 << j) - 1
                selected = prefix | (s & (1 << j))
                enabled = [selected >> i & 1 for i in range(m + 1)]
                result.append(truth(chain, enabled)[0])
            answers.add(tuple(result))
        assert len(answers) == 1 << m
    print("m=1..10: chain m+1, fan 2^m, chain with named remote redo 2^m")


def exceptions():
    # 2 blocks 1, 1 blocks 0. Reactivating 1 needs the forgotten fact about 2.
    g = (0, 1, 2)
    assert cone(g, 1, 1) == cone(g, 1, 5) == 1
    outputs = truth(g, table(3))[0]
    assert not (outputs >> 3 & 1) and (outputs >> 7 & 1)
    # Intersection of two normalized states sometimes needs another projection.
    diamond = (0, 1, 1, 6)
    assert cone(diamond, 1, 11) & cone(diamond, 1, 13) == 9
    assert cone(diamond, 1, 9) == 1
    print("controls: reactivation and intersection without reprojection")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    exhaustive()
    chain_and_fan()
    exceptions()
