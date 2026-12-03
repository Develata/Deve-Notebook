"""Independent model of S2 §2.2's overlap rules for one splice (replace,
pure delete, pure insert), with and without --merge, in a gap model of a
FugueMax list.

Setting: base B = old chars b0..b(n-1). Gap i lies between b(i-1) and b(i)
(gap 0 after the start sentinel, gap n before the end sentinel). The current
version C = B with any subset of old chars deleted concurrently and at most
one concurrent insert X_i per gap (visible). Every insert, concurrent or the
request's own, has old neighbours as origins, so in the merged tree two
inserts interact only when they sit in the same old gap; their order there is
FugueMax's, and both orders are checked.

The request (against B): replace [p,q) -> Z, or delete [p,q), or insert Z at p.
Rules (S2 §2.2):
  delete/replace run: b(p..q-1) all visible in C, and no X in inner gaps
    p+1..q-1 (consecutive);
  insert at p: gap p clean;
  clean gap i: neighbours (sentinel or b) visible in C, and no X_i;
  replace gap: q-p >= 2 -> gap p+1; q-p == 1 -> left gap p if clean, else
    right gap p+1 if clean, else BaseConflict.
  --merge: no checks; replace gap as above but a single char with both gaps
    dirty uses the left gap.
Expected result when accepted (Codex's criterion, study 1 S2-a): C's visible
sequence with the run b(p..q-1) replaced by Z (insert: Z placed in gap p,
between its two still-adjacent neighbours).
"""
import itertools


def merged(n, deleted, xs, ztarget_gap, z, del_range, order):
    """Visible merge. order: 'XZ' or 'ZX' for a shared gap."""
    out = []
    for i in range(n + 1):
        items = []
        if i in xs:
            items.append(xs[i])
        if ztarget_gap == i and z:
            items.append(z)
        if len(items) == 2 and order == "ZX":
            items.reverse()
        out.extend(items)
        if i < n:
            if i not in deleted and not (del_range[0] <= i < del_range[1]):
                out.append(f"b{i}")
    return out


def clean(i, n, deleted, xs):
    left_ok = i == 0 or (i - 1) not in deleted
    right_ok = i == n or i not in deleted
    return left_ok and right_ok and i not in xs


def judge(n, deleted, xs, p, q, z, merge):
    """Returns (accepted, gap for Z or None)."""
    if q > p:  # delete or replace
        run_ok = all(i not in deleted for i in range(p, q)) and all(
            g not in xs for g in range(p + 1, q))
        if not run_ok and not merge:
            return False, None
        if not z:
            return True, None
        if q - p >= 2:
            return True, p + 1
        if clean(p, n, deleted, xs):
            return True, p
        if clean(p + 1, n, deleted, xs):
            return True, p + 1
        return (True, p) if merge else (False, None)
    # pure insert
    if clean(p, n, deleted, xs) or merge:
        return True, p
    return False, None


def expected(n, deleted, xs, p, q, z):
    """C's visible sequence with the run replaced by Z (or Z put in gap p)."""
    seq = merged(n, deleted, xs, None, "", (0, 0), "XZ")
    if q > p:
        run = [f"b{i}" for i in range(p, q)]
        k = next(j for j in range(len(seq)) if seq[j:j + len(run)] == run)
        return seq[:k] + ([z] if z else []) + seq[k + len(run):]
    # insert at p: right after b(p-1) (or start), which is adjacent to b(p)
    if p == 0:
        return [z] + seq
    k = seq.index(f"b{p-1}")
    return seq[:k + 1] + [z] + seq[k + 1:]


def main():
    stats = {"cases": 0, "accepted": 0, "bad": 0}
    first_bad = None
    for n in range(1, 5):
        for dmask in range(1 << n):
            deleted = {i for i in range(n) if dmask >> i & 1}
            for xmask in range(1 << (n + 1)):
                xs = {i: f"X{i}" for i in range(n + 1) if xmask >> i & 1}
                reqs = [(p, q, "Z") for p in range(n) for q in range(p + 1, n + 1)]
                reqs += [(p, q, "") for p in range(n) for q in range(p + 1, n + 1)]
                reqs += [(p, p, "Z") for p in range(n + 1)]
                for p, q, z in reqs:
                    stats["cases"] += 1
                    ok, gap = judge(n, deleted, xs, p, q, z, merge=False)
                    if not ok:
                        continue
                    stats["accepted"] += 1
                    want = expected(n, deleted, xs, p, q, z)
                    for order in ("XZ", "ZX"):
                        got = merged(n, deleted, xs, gap, z, (p, q), order)
                        if got != want:
                            stats["bad"] += 1
                            first_bad = first_bad or (n, deleted, xs, p, q, z, order, want, got)
    print(f"plain: cases={stats['cases']} accepted={stats['accepted']} mismatches={stats['bad']}")
    if first_bad:
        print("  first mismatch:", first_bad)

    # The vector tables of §2.2, with L=b0 ... as named letters.
    def show(seq, names):
        return "".join(names.get(s, s[0]) for s in seq)

    vec_fail = 0
    # B = L b c R (b0..b3); replace bc (p=1,q=3) -> Z
    names = {"b0": "L", "b1": "b", "b2": "c", "b3": "R", "X1": "X", "X3": "Y", "X2": "X"}
    rows = [
        ({}, {1: "X1", 3: "X3"}, (1, 3, "Z"), False, "LXZYR"),
        ({}, {2: "X2"}, (1, 3, "Z"), False, None),
        ({1}, {}, (1, 3, "Z"), False, None),
    ]
    # B = L b R (b0..b2); replace b (p=1,q=2) -> Z
    names2 = {"b0": "L", "b1": "b", "b2": "R", "X1": "X", "X2": "Y"}
    rows2 = [
        ({}, {1: "X1"}, (1, 2, "Z"), False, "LXZR"),
        ({}, {2: "X2"}, (1, 2, "Z"), False, "LZYR"),
        ({}, {1: "X1", 2: "X2"}, (1, 2, "Z"), False, None),
        ({}, {1: "X1", 2: "X2"}, (1, 2, ""), False, "LXYR"),
    ]
    # --merge: B = a b c
    names3 = {"b0": "a", "b1": "b", "b2": "c", "X2": "X"}
    rows3 = [
        ({1}, {}, (1, 2, ""), True, "ac"),
        ({}, {2: "X2"}, (0, 3, ""), True, "X"),
    ]
    # --merge: B = a b, insert X at 1
    names4 = {"b0": "a", "b1": "b", "Z": "X"}
    rows4 = [
        ({0}, {}, (1, 1, "Z"), True, "Xb"),
        ({1}, {}, (1, 1, "Z"), True, "aX"),
        ({0, 1}, {}, (1, 1, "Z"), True, "X"),
    ]
    for n, nm, rs in ((4, names, rows), (3, names2, rows2), (3, names3, rows3), (2, names4, rows4)):
        for deleted, xs, (p, q, z), merge, want in rs:
            ok, gap = judge(n, deleted, xs, p, q, z, merge)
            if want is None:
                res = "BaseConflict" if not ok else "accepted"
                good = not ok
            else:
                outs = {show(merged(n, deleted, xs, gap, z, (p, q), o), nm) for o in ("XZ", "ZX")} if ok else {"BaseConflict"}
                res = "/".join(sorted(outs))
                good = ok and outs == {want}
            vec_fail += 0 if good else 1
            print(f"  vector n={n} del={sorted(deleted)} xs={sorted(xs)} req={(p, q, z)} merge={merge}: "
                  f"want={want or 'BaseConflict'} got={res} {'ok' if good else 'FAIL'}")
    print(f"vectors failed={vec_fail}")


if __name__ == "__main__":
    main()
