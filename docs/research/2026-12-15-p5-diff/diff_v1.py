"""Claude's reference for P5's frozen whole-draft diff, v1 (owner item 8 (a); docs/work/2-p5.md, 6b).

Trim (prefix, then suffix), the pre-check, forward greedy Myers over the in-range
diagonals with every round stored, the in-grid move rule (ties to delete), the
work count W as a hard cap, the backtrack, the fallback, then S2's slide.

Every result carries a trace: why the search stopped, the round and diagonal it
stopped at, and the work used; every hunk carries its slide range. Self-checks:
exhaustive small alphabets and seeded random pairs against an indel edit-distance
DP, the replay, the work bounds, and the grouping lemma behind the sharp bound.
Exit 0 when all pass. Run with `python3 -I`.
"""
import itertools
import random
import sys


class Stop(Exception):
    def __init__(self, reason, d, k, w):
        super().__init__(reason)
        self.reason, self.d, self.k, self.w = reason, d, k, w


def trim(a, b):
    """The longest common prefix, then the longest common suffix of the rest.

    The suffix is found the way the spec streams it: one forward pass over the
    last r = min(N - p, M - p) scalars of each side, counting the current run of
    equal pairs and resetting it on a mismatch; no subtraction can underflow.
    """
    p = 0
    while p < len(a) and p < len(b) and a[p] == b[p]:
        p += 1
    r = min(len(a) - p, len(b) - p)
    s = 0
    for x, y in zip(a[len(a) - r:], b[len(b) - r:]):
        s = s + 1 if x == y else 0
    return p, s


def myers(a, b, d_max, w_max, mutant=None):
    """Forward greedy Myers over the in-range diagonals.

    Returns (moves, D, w_used, snakes); raises Stop on the fallback. W gains one
    unit per diagonal visited (whether or not it gets a point) and one per snake
    step; before each unit, if W already equals W_max, the search stops, so W
    never exceeds W_max.
    """
    n, m = len(a), len(b)
    off = n + m + 1
    v = [-1] * (2 * off + 1)  # -1: no point on this diagonal
    rounds, snakes = [], []
    w = 0

    def unit(d, k):
        nonlocal w
        if mutant != "check-at-diagonal-start" and w == w_max:
            raise Stop("w_max", d, k, w)
        w += 1

    d = 0
    while True:
        if d > d_max:
            raise Stop("d_max", d, None, w)
        lo, hi = max(-d, -m), min(d, n)
        if (lo + d) % 2:
            lo += 1
        stored = {}
        for k in range(lo, hi + 1, 2):
            if mutant == "check-at-diagonal-start" and w >= w_max:
                raise Stop("w_max", d, k, w)
            unit(d, k)
            if d == 0:
                x = 0
            else:
                xr = v[off + k - 1]
                xd = v[off + k + 1]
                right_ok = xr >= 0 and xr < n
                down_ok = xd >= 0 and xd - (k + 1) < m
                if down_ok and (not right_ok or k == -d or (k != d and xr < xd)):
                    x = xd
                elif right_ok:
                    x = xr + 1
                else:
                    v[off + k] = -1
                    stored[k] = -1
                    continue
            x0, y = x, x - k
            while x < n and y < m and a[x] == b[y]:
                unit(d, k)
                x += 1
                y += 1
            snakes.append((d, k, x0, x))
            v[off + k] = x
            stored[k] = x
            if x == n and y == m:
                rounds.append(stored)
                return backtrack(n, m, rounds, d, k), d, w, snakes
        rounds.append(stored)
        d += 1


def backtrack(n, m, rounds, d_end, k_end):
    moves = []
    x, k = n, k_end
    for d in range(d_end, 0, -1):
        prev = rounds[d - 1]
        xr = prev.get(k - 1, -1)
        xd = prev.get(k + 1, -1)
        right_ok = xr >= 0 and xr < n
        down_ok = xd >= 0 and xd - (k + 1) < m
        if down_ok and (not right_ok or k == -d or (k != d and xr < xd)):
            x0, kp, mv = xd, k + 1, "D"
        else:
            x0, kp, mv = xr + 1, k - 1, "R"
        moves.extend("M" * (x - x0))
        moves.append(mv)
        x = x0 - 1 if mv == "R" else x0
        k = kp
    moves.extend("M" * x)
    moves.reverse()
    return moves


def raw_hunks(a, b, moves, base):
    out, x, y, i = [], 0, 0, 0
    while i < len(moves):
        if moves[i] == "M":
            assert a[x] == b[y]
            x, y, i = x + 1, y + 1, i + 1
            continue
        start, dels, ins = x, 0, []
        while i < len(moves) and moves[i] != "M":
            if moves[i] == "R":
                x, dels = x + 1, dels + 1
            else:
                ins.append(b[y])
                y += 1
            i += 1
        out.append((base + start, dels, "".join(ins)))
    assert x == len(a) and y == len(b)
    return out


def slide(base, hunks, mutant=None):
    """S2's slide on raw hunks, in linear time (r5; the r4 re-review, S4): each
    hunk keeps its lengths, moves only over unchanged characters between its raw
    neighbours, and takes the leftmost placement that replays to the same text.
    With U the window of `base` between the raw neighbours, V the same window
    with the hunk applied, and l the hunk's deletion length, the legal relative
    starts are exactly the interval
        [max(0, |U| - l - lcsuffix(U, V)), min(|U| - l, lcp(U, V))],
    both computed by index, without copying the window. Each unchanged segment
    lies in at most two windows, so all hunks together take O(N + M).
    Returns (placed hunks, slide ranges)."""
    out, ranges = [], []
    for i, (p, l, t) in enumerate(hunks):
        left = hunks[i - 1][0] + hunks[i - 1][1] if i else 0
        right = hunks[i + 1][0] if i + 1 < len(hunks) else len(base)
        if mutant == "skip-slide":
            out.append((p, l, t))
            ranges.append(None)
            continue
        u_len, v_len, r = right - left, right - left - l + len(t), p - left

        def v_at(j):  # V[j] without building V
            if j < r:
                return base[left + j]
            if j < r + len(t):
                return t[j - r]
            return base[left + j - len(t) + l]

        lcp = 0
        while lcp < min(u_len, v_len) and base[left + lcp] == v_at(lcp):
            lcp += 1
        lcs = 0
        while lcs < min(u_len, v_len) and base[right - 1 - lcs] == v_at(v_len - 1 - lcs):
            lcs += 1
        lo, hi = max(0, u_len - l - lcs), min(u_len - l, lcp)
        assert lo <= r <= hi
        out.append((left + lo, l, "".join(v_at(j) for j in range(lo, lo + len(t)))))
        ranges.append((left + lo, left + hi))
    return out, ranges


def slide_enum(base, hunks):
    """The slide by enumeration, quadratic: the independent oracle for `slide`."""
    out, ranges = [], []
    for i, (p, l, t) in enumerate(hunks):
        left = hunks[i - 1][0] + hunks[i - 1][1] if i else 0
        right = hunks[i + 1][0] if i + 1 < len(hunks) else len(base)
        window_b = base[left:right]
        window_r = base[left:p] + t + base[p + l:right]
        cands = [
            q for q in range(0, right - left - l + 1)
            if window_r[:q] == window_b[:q]
            and window_r[q + len(t):] == window_b[q + l:]
        ]
        assert (p - left) in cands
        q = cands[0]
        out.append((left + q, l, window_r[q:q + len(t)]))
        ranges.append((left + cands[0], left + cands[-1]))
    return out, ranges


def diff(a, b, d_max=10**9, w_max=10**18, mutant=None):
    """Return (hunks, ranges, trace), trace = dict(reason, D, d_stop, k_stop, w)."""
    p, s = trim(a, b)
    n_mid, m_mid = len(a) - p - s, len(b) - p - s
    trace = dict(reason=None, D=None, d_stop=None, k_stop=None, w=0)
    if n_mid == 0 and m_mid == 0:
        trace["reason"] = "equal"
        return [], [], trace
    if n_mid == 0 or m_mid == 0:
        trace["reason"] = "one-sided"
        raw = [(p, n_mid, b[p:p + m_mid])]
    elif abs(n_mid - m_mid) > d_max:
        trace["reason"] = "precheck"
        raw = [(p, n_mid, b[p:p + m_mid])]
    else:
        am, bm = a[p:p + n_mid], b[p:p + m_mid]
        try:
            moves, dd, w, _ = myers(am, bm, d_max, w_max, mutant)
            trace.update(reason="myers", D=dd, w=w)
            raw = raw_hunks(am, bm, moves, p)
        except Stop as e:
            trace.update(reason=e.reason, d_stop=e.d, k_stop=e.k)
            trace["w"] = e.w
            raw = [(p, n_mid, b[p:p + m_mid])]
    trace["raw"] = raw
    if mutant == "fallback-skips-slide" and trace["reason"] in ("w_max", "d_max", "precheck"):
        return raw, [None] * len(raw), trace
    hunks, ranges = slide(a, raw, mutant if mutant == "skip-slide" else None)
    return hunks, ranges, trace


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


def check_pair(a, b):
    """Every property the spec states for one input with unbounded limits."""
    hs, ranges, tr = diff(a, b)
    assert replay(a, hs) == b, (a, b, hs)
    if tr["reason"] != "equal":
        assert (hs, ranges) == slide_enum(a, tr["raw"]), (a, b, hs, ranges)
    assert sum(l + len(t) for _, l, t in hs) == indel(a, b), (a, b, hs)
    if tr["reason"] != "myers":
        return
    p, s = trim(a, b)
    am, bm = a[p:len(a) - s], b[p:len(b) - s]
    n, m = len(am), len(bm)
    moves, d, w, snakes = myers(am, bm, 10**9, 10**18)
    assert d == indel(am, bm) == tr["D"]
    probes = w - sum(x1 - x0 for _, _, x0, x1 in snakes)
    # The proven bound: at most d + 1 diagonals visited in round d, each with at
    # most one probe and a snake of at most min(n, m) steps.
    assert probes <= (d + 1) * (d + 2) // 2
    assert w <= (d + 1) * (d + 2) // 2 * (1 + min(n, m)), (a, b, d, w)
    # The sharp bound and the grouping lemma behind it (P5-6, 6b).
    assert w <= (d + 1) * (d + 2) // 2 + (2 * d + 1) * min(n, m), (a, b, d, w)
    delta = n - m
    groups = {}
    for dd, k, x0, x1 in snakes:
        key = ("j", (dd - k) // 2) if k <= delta else ("i", (dd + k) // 2)
        groups.setdefault(key, []).append((dd, x0, x1, k))
    assert len(groups) <= 2 * d + 1, (a, b, groups)
    for key, seq in groups.items():
        seq.sort()
        for (d0, _, e0, k0), (d1, s1, _, k1) in zip(seq, seq[1:]):
            # x and y strictly past the previous snake's end, so no overlap
            assert s1 >= e0 and s1 - k1 >= e0 - k0, (a, b, key, seq)


def exhaustive(alpha, maxlen):
    count = 0
    for la in range(maxlen + 1):
        for lb in range(maxlen + 1):
            for a in itertools.product(alpha, repeat=la):
                for b in itertools.product(alpha, repeat=lb):
                    check_pair("".join(a), "".join(b))
                    count += 1
    return count


def random_checks(seed, cases):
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
        check_pair(a, "".join(b))
    return cases


def named():
    """The named cases of P5-6 (6b), each asserted."""
    assert diff("ab", "ba")[0] == [(0, 1, ""), (2, 0, "a")]
    assert diff("aa", "bab")[0] == [(0, 0, "b"), (1, 1, "b")]
    # aab -> aaab: the raw hunk at 2 slides to 0, its range [0, 2].
    hs, ranges, _ = diff("aab", "aaab")
    assert hs == [(0, 0, "a")] and ranges == [(0, 2)]
    assert diff("aab", "aaab", mutant="skip-slide")[0] == [(2, 0, "a")]
    # The r3 re-review's proof counterexample: rounds 1 and 3 share (3,2)->(4,3)
    # on diagonal 1; the grouping lemma assigns them to different groups.
    hs, _, tr = diff("abbaab", "bba")
    assert hs == [(0, 1, ""), (4, 2, "")] and tr["D"] == 3
    _, _, _, snakes = myers("abbaab", "bba", 10**9, 10**18)
    assert (1, 1, 1, 4) in snakes and (3, 1, 3, 4) in snakes
    # a z^n b -> c z^n d, n >= 1: D = 4; W at completion, and both sides of it.
    for n in (1, 10, 1000):
        a, b = "a" + "z" * n + "b", "c" + "z" * n + "d"
        hs, _, tr = diff(a, b)
        assert tr["D"] == 4 and hs == [(0, 1, "c"), (n + 1, 1, "d")]
        w = tr["w"]
        assert w == 2 * n + 11, (n, w)
        assert diff(a, b, w_max=w)[2]["reason"] == "myers"
        over = diff(a, b, w_max=w - 1)
        assert over[2]["reason"] == "w_max" and over[0] == [(0, n + 2, b)]
        assert diff(a, b, d_max=3)[2]["reason"] == "d_max"
        assert diff(a, b, d_max=4)[2]["reason"] == "myers"
    # The hard cap: at W_max = 5 the reference stops on the first step of the
    # long snake of round 2, diagonal 0, with W = 5; the mutant that checks only
    # at a diagonal's start runs the whole snake and stops later, past the cap.
    a, b = "a" + "z" * 1000 + "b", "c" + "z" * 1000 + "d"
    tr = diff(a, b, w_max=5)[2]
    assert (tr["reason"], tr["d_stop"], tr["k_stop"], tr["w"]) == ("w_max", 2, 0, 5)
    mut = diff(a, b, w_max=5, mutant="check-at-diagonal-start")[2]
    assert (mut["reason"], mut["d_stop"], mut["k_stop"], mut["w"]) == ("w_max", 2, 2, 1005)
    # a -> b^m: no match at all; every visited diagonal is charged, so the
    # search costs Theta(m^2) units and a budget below that cuts it off.
    for m in (10, 100, 500):
        tr = diff("a", "b" * m)[2]
        assert tr["D"] == m + 1
        assert tr["w"] >= (m + 1) * (m + 2) // 4, (m, tr)
        # the exact value, as the r4 re-review derived it
        assert tr["w"] == m + 2 + (m + 1) ** 2 // 4, (m, tr)
    tr = diff("a", "b" * 500, w_max=10_000)[2]
    assert (tr["reason"], tr["d_stop"], tr["k_stop"], tr["w"]) == ("w_max", 198, -196, 10_000)
    # The slide is linear: B = a^n, draft a^(n+1) is one-sided (no search), and
    # its one hunk's range is the whole of B, found without enumerating starts.
    for n in (4_000, 400_000):
        hs, ranges, tr = diff("a" * n, "a" * (n + 1))
        assert tr["reason"] == "one-sided" and hs == [(0, 0, "a")] and ranges == [(0, n)]
    # The pre-check at |N' - M'| = D_max and D_max + 1.
    # The pre-check on N' = 5, M' = 1 (D = 6): at D_max = 4 = |N' - M'| it lets
    # the search run (which then stops at round 5); at D_max = 3 it falls back.
    a5, b1 = "x" + "a" * 5 + "y", "x" + "b" + "y"
    assert diff(a5, b1, d_max=6)[2]["reason"] == "myers"
    assert diff(a5, b1, d_max=4)[2]["reason"] == "d_max"
    assert diff(a5, b1, d_max=3)[2]["reason"] == "precheck"
    # A fallback hunk keeps a (trivial) slide range; the mutant that skips the
    # slide on a fallback reports none.
    _, ranges, tr = diff(a, b, w_max=5)
    assert ranges == [(0, 0)]
    assert diff(a, b, w_max=5, mutant="fallback-skips-slide")[1] == [None]
    return "named cases"


if __name__ == "__main__":
    print(named())
    print("binary <= 7:", exhaustive("ab", 7))
    print("ternary <= 5:", exhaustive("abc", 5))
    print("random (seed 182):", random_checks(182, 20000))
    sys.exit(0)
