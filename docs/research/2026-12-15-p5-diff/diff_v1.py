"""Claude's reference for P5's frozen whole-draft diff, v1 (owner item 8 (a); docs/work/2-p5.md, 6b).

Trim (prefix, then suffix), then forward greedy Myers with every round stored,
the in-grid move rule (ties to delete), the work count W and the backtrack.
Self-checks: exhaustive small alphabets and seeded random pairs against an
indel edit-distance DP, the replay, and the work bound. Exit 0 when all pass.
"""
import itertools
import sys


class Fallback(Exception):
    pass


def trim(a, b):
    p = 0
    while p < len(a) and p < len(b) and a[p] == b[p]:
        p += 1
    s = 0
    while s < len(a) - p and s < len(b) - p and a[-1 - s] == b[-1 - s]:
        s += 1
    return p, s


def myers(a, b, d_max, w_max):
    """Return (D, W, moves) with moves a list of 'R' (delete a[x]),
    'D' (insert b[y]), 'M' (match)."""
    n, m = len(a), len(b)
    assert n > 0 and m > 0
    if abs(n - m) > d_max:
        raise Fallback("lower bound")
    off = n + m + 1
    v = [-1] * (2 * off + 1)  # -1: no point on this diagonal yet
    rounds = []
    w = 0
    d = 0
    while True:
        if d > d_max:
            raise Fallback("d")
        for k in range(-d, d + 1, 2):
            if k < -m or k > n:
                continue
            if d == 0:
                x = 0
            else:
                xr = v[off + k - 1]  # predecessor for a right move (delete)
                xd = v[off + k + 1]  # predecessor for a down move (insert)
                right_ok = k - 1 >= -m and xr >= 0 and xr < n
                down_ok = k + 1 <= n and xd >= 0 and xd - (k + 1) < m
                if down_ok and (not right_ok or k == -d or (k != d and xr < xd)):
                    x = xd
                elif right_ok:
                    x = xr + 1
                else:
                    v[off + k] = -1
                    continue
            y = x - k
            w += 1
            while x < n and y < m and a[x] == b[y]:
                x += 1
                y += 1
                w += 1
            if w > w_max:
                raise Fallback("w")
            v[off + k] = x
            if x == n and y == m:
                rounds.append(dict((kk, v[off + kk]) for kk in range(-d, d + 1, 2)))
                return d, w, backtrack(a, b, rounds, d, k)
        rounds.append(dict((kk, v[off + kk]) for kk in range(-d, d + 1, 2)))
        d += 1


def backtrack(a, b, rounds, d_end, k_end):
    n, m = len(a), len(b)
    moves = []
    x, k = n, k_end
    for d in range(d_end, 0, -1):
        prev = rounds[d - 1]
        xr = prev.get(k - 1, -1)
        xd = prev.get(k + 1, -1)
        right_ok = k - 1 >= -m and xr >= 0 and xr < n
        down_ok = k + 1 <= n and xd >= 0 and xd - (k + 1) < m
        if down_ok and (not right_ok or k == -d or (k != d and xr < xd)):
            x0, kp, mv = xd, k + 1, "D"
        else:
            x0, kp, mv = xr + 1, k - 1, "R"
        # snake from (x0, x0-k) to (x, x-k)
        moves.extend("M" * (x - x0))
        moves.append(mv)
        x = x0 - 1 if mv == "R" else x0
        k = kp
    moves.extend("M" * x)  # round 0 snake from (0,0)
    moves.reverse()
    return moves


def hunks(a, b, moves, base):
    out, x, y, i = [], 0, 0, 0
    while i < len(moves):
        if moves[i] == "M":
            assert a[x] == b[y]
            x += 1
            y += 1
            i += 1
            continue
        start, dels, ins = x, 0, []
        while i < len(moves) and moves[i] != "M":
            if moves[i] == "R":
                x += 1
                dels += 1
            else:
                ins.append(b[y])
                y += 1
            i += 1
        out.append((base + start, dels, "".join(ins)))
    assert x == len(a) and y == len(b)
    return out


def diff(a, b, d_max=10**9, w_max=10**18):
    p, s = trim(a, b)
    am, bm = a[p:len(a) - s], b[p:len(b) - s]
    if not am and not bm:
        return [], 0, 0
    if not am or not bm:
        return [(p, len(am), bm)], 0, 0
    try:
        d, w, mv = myers(am, bm, d_max, w_max)
    except Fallback:
        return [(p, len(am), bm)], None, None
    return hunks(am, bm, mv, p), d, w


def replay(a, hs):
    out, pos = [], 0
    for p, l, t in hs:
        out.append(a[pos:p])
        out.append(t)
        pos = p + l
    out.append(a[pos:])
    return "".join(out)


def indel(a, b):
    n, m = len(a), len(b)
    dp = list(range(m + 1))
    for i in range(1, n + 1):
        prev, dp[0] = dp[0], i
        for j in range(1, m + 1):
            cur = dp[j]
            dp[j] = prev if a[i - 1] == b[j - 1] else 1 + min(dp[j], dp[j - 1])
            prev = cur
    return dp[m]


def exhaustive(alpha, maxlen):
    count = 0
    for la in range(maxlen + 1):
        for lb in range(maxlen + 1):
            for a in itertools.product(alpha, repeat=la):
                for b in itertools.product(alpha, repeat=lb):
                    a_, b_ = "".join(a), "".join(b)
                    hs, d, w = diff(a_, b_)
                    assert replay(a_, hs) == b_, (a_, b_, hs)
                    p, s = trim(a_, b_)
                    want = indel(a_[p:len(a_) - s], b_[p:len(b_) - s])
                    got = sum(l + len(t) for _, l, t in hs)
                    assert got == want == indel(a_, b_), (a_, b_, hs, want)
                    check_bound(a_, b_, d, w)
                    count += 1
    return count


def check_bound(a, b, d, w):
    """W <= (D+1)(D+2)/2 + (2D+1) * min(N', M') on the trimmed middle."""
    if d is None or w == 0:
        return
    p, s = trim(a, b)
    short = min(len(a), len(b)) - p - s
    assert w <= (d + 1) * (d + 2) // 2 + (2 * d + 1) * short, (a, b, d, w)


def random_checks(seed, cases):
    import random
    rng = random.Random(seed)
    for _ in range(cases):
        alpha = "ab" if rng.random() < 0.5 else "abcd"
        a = "".join(rng.choice(alpha) for _ in range(rng.randrange(0, 200)))
        b = list(a)
        for _ in range(rng.randrange(0, 12)):
            i = rng.randrange(0, len(b) + 1)
            if b and rng.random() < 0.5:
                del b[min(i, len(b) - 1)]
            else:
                b.insert(i, rng.choice(alpha))
        b = "".join(b)
        hs, d, w = diff(a, b)
        assert replay(a, hs) == b
        assert sum(l + len(t) for _, l, t in hs) == indel(a, b)
        check_bound(a, b, d, w)
    return cases


if __name__ == "__main__":
    print("ab -> ba:", diff("ab", "ba")[0])
    print("ba -> ab:", diff("ba", "ab")[0])
    print("aa -> bab (a tie):", diff("aa", "bab")[0])
    assert diff("ab", "ba")[0] == [(0, 1, ""), (2, 0, "a")]
    assert diff("aa", "bab")[0] == [(0, 0, "b"), (1, 1, "b")]
    for n in (10, 1000, 100000):
        hs, d, w = diff("a" + "z" * n + "b", "c" + "z" * n + "d")
        print(f"a z^{n} b -> c z^{n} d: D={d} W={w} hunks={hs}")
    a, b = "a" + "z" * 1000 + "b", "c" + "z" * 1000 + "d"
    for w_max in (2010, 2011):
        hs, d, w = diff(a, b, w_max=w_max)
        print(f"n=1000 at W_max={w_max}:", [(p, l, len(t)) for p, l, t in hs], d, w)
    for d_max in (3, 4):
        hs, d, w = diff(a, b, d_max=d_max)
        print(f"n=1000 at D_max={d_max}:", [(p, l, len(t)) for p, l, t in hs], d)
    print("binary <=7:", exhaustive("ab", 7))
    print("ternary <=5:", exhaustive("abc", 5))
    print("random (seed 182):", random_checks(182, 20000))
    sys.exit(0)
