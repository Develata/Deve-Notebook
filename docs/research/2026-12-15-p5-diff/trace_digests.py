"""Digests of diff_v1.py's traces, for the Rust builder's differential test (P5-6 step 2).

The Rust test cannot run Python, so this script runs `diff_v1.diff` on five
fixed input sets and publishes, per set, the number of cases and the SHA-256 of
one canonical line per case. The Rust test formats its own results the same way
and compares the digests. `--dump SET` prints the lines, to find a mismatch.

Canonical line, fields joined by U+001F, ended by "\\n":
    a, b, d_max, w_max, reason, D, d_stop, k_stop, w, hunks, ranges
- d_max and w_max: decimal, or "inf" for the reference's defaults (no limit);
- reason: equal | one-sided | precheck | d_max | w_max | myers;
- D, d_stop, k_stop: decimal, or "-" when the reference has none;
- hunks: the final (slid) hunks, "pos,del,text" joined by ";" (empty if none);
- ranges: each hunk's slide range "lo,hi", joined by ";" (empty if none).
All strings here use the letters a, b, c, d only, so no escaping is needed.

The sets, each enumerated in this order:
- binary7: every pair over {a, b}, lengths 0..=7 each; for la, for lb, for a in
  product(repeat=la), for b in product(repeat=lb); no limits.
- ternary5: the same over {a, b, c}, lengths 0..=5; no limits.
- random: 20,000 pairs from splitmix64 seeded with 182 (below); no limits.
- reference_random: the reference's own random set, the 20,000 pairs that
  diff_v1.py's `random_checks(182, 20000)` draws from CPython's
  `random.Random(182)`, collected by standing in for its `check_pair`; no
  limits. Its entry also carries `inputs_sha256`, the SHA-256 of
  a + U+001F + b + "\\n" per pair, so a port of the generator can be checked
  on its own. With g() the next tempered 32-bit MT19937 output, a port
  needs: MT19937 seeded by init_by_array with key [182];
  random() = ((g() >> 5) * 2**26 + (g() >> 6)) / 2**53; randrange(0, n) and
  choice(s) draw _randbelow(n) (n = len(s) for choice): k = n.bit_length(),
  repeat r = g() >> (32 - k) until r < n. Draw order as in random_checks.
- limits: every pair over {a, b}, lengths 0..=5 each, in binary7's order, and
  for each pair, for d_max in (0, 1, 2, 3, 4), for w_max in (0, 1, 2, 3, 5, 8,
  13, 21, 34).

splitmix64 (state s, all arithmetic mod 2^64):
    s += 0x9E3779B97F4A7C15; z = s
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9
    z = (z ^ (z >> 27)) * 0x94D049BB133111EB
    return z ^ (z >> 31)
below(n) = next() % n. One random pair:
    alpha = "ab" if below(2) == 0 else "abcd"
    a = below(200) letters, each alpha[below(len(alpha))]
    b = list(a); then repeat below(12) times:
        i = below(len(b) + 1)
        if b and below(2) == 0: delete b[min(i, len(b) - 1)]
        else: insert alpha[below(len(alpha))] at i
Draws happen in exactly the order written.

Checked with CPython 3.13 (any Python 3 with the same `random` runs it).
Run from the repository root: `python3 -I <this file> --check` (exit 0 when
trace_digests.json matches), or without arguments to rewrite it.
"""
import hashlib
import importlib.util
import itertools
import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE / "trace_digests.json"
SEP = "\x1f"
MASK = (1 << 64) - 1

# Load the reference from its source bytes, never from a cached .pyc, whose
# validation by timestamp and size could let a stale reference pass --check.
spec = importlib.util.spec_from_file_location("diff_v1", HERE / "diff_v1.py")
diff_v1 = importlib.util.module_from_spec(spec)
sys.modules["diff_v1"] = diff_v1
exec(compile((HERE / "diff_v1.py").read_bytes(), str(HERE / "diff_v1.py"), "exec"), diff_v1.__dict__)


class SplitMix64:
    def __init__(self, seed):
        self.s = seed & MASK

    def next(self):
        self.s = (self.s + 0x9E3779B97F4A7C15) & MASK
        z = self.s
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
        return z ^ (z >> 31)

    def below(self, n):
        return self.next() % n


def opt(x):
    return "-" if x is None else str(x)


def line(a, b, d_max=None, w_max=None):
    kw = {}
    if d_max is not None:
        kw["d_max"] = d_max
    if w_max is not None:
        kw["w_max"] = w_max
    hunks, ranges, tr = diff_v1.diff(a, b, **kw)
    fields = [
        a, b,
        "inf" if d_max is None else str(d_max),
        "inf" if w_max is None else str(w_max),
        tr["reason"], opt(tr["D"]), opt(tr["d_stop"]), opt(tr["k_stop"]), str(tr["w"]),
        ";".join(f"{p},{l},{t}" for p, l, t in hunks),
        ";".join("-" if r is None else f"{r[0]},{r[1]}" for r in ranges),
    ]
    return SEP.join(fields) + "\n"


def pairs(alpha, maxlen):
    for la in range(maxlen + 1):
        for lb in range(maxlen + 1):
            for a in itertools.product(alpha, repeat=la):
                for b in itertools.product(alpha, repeat=lb):
                    yield "".join(a), "".join(b)


def random_pairs(seed, cases):
    rng = SplitMix64(seed)
    for _ in range(cases):
        alpha = "ab" if rng.below(2) == 0 else "abcd"
        a = "".join(alpha[rng.below(len(alpha))] for _ in range(rng.below(200)))
        b = list(a)
        for _ in range(rng.below(12)):
            i = rng.below(len(b) + 1)
            if b and rng.below(2) == 0:
                del b[min(i, len(b) - 1)]
            else:
                b.insert(i, alpha[rng.below(len(alpha))])
        yield a, "".join(b)


def reference_random_pairs(seed, cases):
    """diff_v1.py's own random_checks inputs, in its order."""
    out = []
    saved = diff_v1.check_pair
    diff_v1.check_pair = lambda a, b: out.append((a, b))
    try:
        diff_v1.random_checks(seed, cases)
    finally:
        diff_v1.check_pair = saved
    return out


SETS = {
    "binary7": lambda: (line(a, b) for a, b in pairs("ab", 7)),
    "ternary5": lambda: (line(a, b) for a, b in pairs("abc", 5)),
    "random": lambda: (line(a, b) for a, b in random_pairs(182, 20_000)),
    "reference_random": lambda: (line(a, b) for a, b in reference_random_pairs(182, 20_000)),
    "limits": lambda: (
        line(a, b, d, w)
        for a, b in pairs("ab", 5)
        for d in (0, 1, 2, 3, 4)
        for w in (0, 1, 2, 3, 5, 8, 13, 21, 34)
    ),
}


def digests():
    out = {}
    for name, make in SETS.items():
        h, n = hashlib.sha256(), 0
        for text in make():
            h.update(text.encode())
            n += 1
        out[name] = {"cases": n, "sha256": h.hexdigest()}
    inputs = hashlib.sha256()
    for a, b in reference_random_pairs(182, 20_000):
        inputs.update((a + SEP + b + "\n").encode())
    out["reference_random"]["inputs_sha256"] = inputs.hexdigest()
    return out


def main(argv):
    if len(argv) == 2 and argv[0] == "--dump":
        sys.stdout.writelines(SETS[argv[1]]())
        return 0
    data = (json.dumps(digests(), indent=2, sort_keys=True) + "\n").encode()
    if argv == ["--check"]:
        if OUT.read_bytes() != data:
            print("trace_digests.json differs from the reference's output", file=sys.stderr)
            return 1
        print("trace digests match")
        return 0
    if argv:
        print("usage: trace_digests.py [--check | --dump SET]", file=sys.stderr)
        return 2
    OUT.write_bytes(data)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
