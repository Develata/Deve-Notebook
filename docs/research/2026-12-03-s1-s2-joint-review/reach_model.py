"""Independent brute-force check of S1 §7's index rules, as S1 states them.

Model: random histories with three kinds of DAG (repository, tree, documents).
Each op has own-DAG `parents` (same DAG) and `auth_deps` (any earlier op,
disjoint from parents). Two indexes:
  L over parents ∪ auth_deps, R over parents.
Chain policy (S1 §7): candidates = own-DAG parents still the tail of their
chain; choose most table entries, then smallest OpId (here: a random 64-bit
label per op, to model the hash order independently of admission order);
none -> new chain.
Table: T(v) built from full(d) = T(d) + {chain(d): pos(d)}, per-chain max,
own chain implicit (P1 method "Building v's trie").
Queries checked against DFS ancestry:
  - table entries (prefix invariant),
  - membership g in past(o) by one probe per direct dependency,
  - revocation: first revoking position per (chain, grant),
  - anchor NotInPast (with the "frontier op is itself a dependency" shortcut)
    and NotAntichain by entry scan with the same-chain check.
Variant `merge_tables_only`: a reader who takes S1 §7's sentence "A merge
takes the maximum per chain" literally and omits full(d)'s own entry.
"""
import random
import sys


def build(ops, deps_of, parents_of, labels, merge_tables_only=False):
    chain, pos, table, tails = {}, {}, {}, []
    for v in ops:
        deps = deps_of[v]
        cands = [p for p in parents_of[v] if tails[chain[p]] == p]
        if cands:
            p = max(cands, key=lambda d: (len(table[d]), -labels[d]))
            c, ps = chain[p], pos[p] + 1
        else:
            p, c, ps = None, len(tails), 0
        t = {}
        for d in deps:
            src = dict(table[d])
            if not merge_tables_only:
                src[chain[d]] = max(src.get(chain[d], -1), pos[d])
            elif d == p:
                pass  # the extended parent's chain is v's own chain anyway
            for k, val in src.items():
                if val > t.get(k, -1):
                    t[k] = val
        t.pop(c, None)  # own chain implicit
        chain[v], pos[v], table[v] = c, ps, t
        if p is None:
            tails.append(v)
        else:
            tails[c] = v
    return chain, pos, table


def lookup(chain, pos, table, v, c):
    if chain[v] == c:
        return pos[v]
    return table[v].get(c, -1)


def past(v, deps_of, memo):
    if v in memo:
        return memo[v]
    s = set()
    for d in deps_of[v]:
        s.add(d)
        s |= past(d, deps_of, memo)
    memo[v] = s
    return s


def one_history(rng, n, ndocs):
    dag = {}
    parents_of, auth_of = {}, {}
    ops = list(range(n))
    labels = {v: rng.getrandbits(64) for v in ops}
    revokes = {}  # revocation op -> grant op (both repository ops)
    for v in ops:
        dag[v] = rng.choice(["R", "T"] + [f"D{i}" for i in range(ndocs)])
        same = [u for u in range(v) if dag[u] == dag[v]]
        other = [u for u in range(v) if dag[u] != dag[v]]
        ps = set(rng.sample(same, min(len(same), rng.choice([0, 1, 1, 1, 2, 3]))))
        ad = set(rng.sample(other + same, min(v, rng.choice([0, 0, 1, 2])))) - ps
        parents_of[v], auth_of[v] = sorted(ps), sorted(ad)
        if dag[v] == "R":
            grants = [u for u in range(v) if dag[u] == "R" and u not in revokes]
            if grants and rng.random() < 0.3:
                g = rng.choice(grants)
                revokes[v] = g
    return ops, dag, parents_of, auth_of, labels, revokes


def check(seed, n, ndocs, merge_tables_only=False):
    rng = random.Random(seed)
    ops, dag, parents_of, auth_of, labels, revokes = one_history(rng, n, ndocs)
    fails = 0
    for name, deps_of in (
        ("L", {v: sorted(set(parents_of[v]) | set(auth_of[v])) for v in ops}),
        ("R", {v: parents_of[v] for v in ops}),
    ):
        chain, pos, table = build(ops, deps_of, parents_of, labels, merge_tables_only)
        memo = {}
        incl = {v: past(v, deps_of, memo) | {v} for v in ops}
        chains = set(chain.values())
        # prefix invariant and exact tables
        for v in ops:
            for c in chains:
                truth = max((pos[u] for u in incl[v] if chain[u] == c), default=-1)
                members = sorted(pos[u] for u in incl[v] if chain[u] == c)
                if members != list(range(len(members))):
                    fails += 1
                if lookup(chain, pos, table, v, c) != truth:
                    fails += 1
        # membership by one probe per direct dependency
        for o in ops:
            strict = incl[o] - {o}
            for g in ops:
                got = any(lookup(chain, pos, table, d, chain[g]) >= pos[g] for d in deps_of[o])
                if got != (g in strict):
                    fails += 1
        if name == "L":
            # revocations: first revoking position per (chain, grant)
            first = {}
            for r, g in revokes.items():
                k = (chain[r], g)
                first[k] = min(first.get(k, 1 << 30), pos[r])
            for o in ops:
                strict = incl[o] - {o}
                for g in set(revokes.values()):
                    truth = any(r in strict for r, gg in revokes.items() if gg == g)
                    got = any(
                        lookup(chain, pos, table, d, c) >= f
                        for (c, gg), f in first.items() if gg == g
                        for d in deps_of[o]
                    )
                    if got != truth:
                        fails += 1
            # anchors: random frontiers
            for _ in range(40):
                f = rng.sample(ops, rng.randint(0, min(4, len(ops))))
                o_deps = rng.sample(ops, rng.randint(0, min(3, len(ops))))
                strict = set()
                for d in o_deps:
                    strict |= incl[d]
                not_in_past_truth = any(x not in strict for x in f)
                got = any(
                    not (x in o_deps or any(lookup(chain, pos, table, d, chain[x]) >= pos[x] for d in o_deps))
                    for x in f
                )
                if got != not_in_past_truth:
                    fails += 1
                antichain_truth = not any(a != b and a in incl[b] for a in f for b in f)
                on_chain, ok = {}, True
                for a in f:
                    if chain[a] in on_chain:
                        ok = False
                    on_chain[chain[a]] = pos[a]
                if ok:
                    for b in f:
                        for c, val in table[b].items():
                            if c == chain[b]:
                                continue
                            if c in on_chain and val >= on_chain[c]:
                                ok = False
                if ok != antichain_truth:
                    fails += 1
    return fails


def main():
    variant = "--merge-tables-only" in sys.argv
    total = 0
    cases = 0
    for seed in range(3000):
        n = 4 + seed % 21
        ndocs = 1 + seed % 3
        total += check(seed, n, ndocs, merge_tables_only=variant)
        cases += 1
    print(f"variant={'merge_tables_only' if variant else 's1_as_specified'} histories={cases} failures={total}")


if __name__ == "__main__":
    main()
