"""Multi-splice composition under S2 §2.2 ("processed from right to left, each
on the heads the previous one produced") and §6 ("ordered, disjoint and
against B"), in a plain list model with no concurrency (C = B).

Meaning of a request (simultaneous, against B): walk B; at each position p,
first emit the text of every zero-width splice at p (in list order), then the
replacement text of a non-zero splice starting at p, skipping its run.

Two processing readings, each applying one splice at a time to the current
sequence with its B positions:
  rev_list:   reverse list order;
  desc_start: sort by start position, descending (stable on list order).
"Ordered" is taken as end_i <= start_{i+1} for consecutive entries.
"""
import itertools


def meaning(b, splices):
    out, i = [], 0
    ins = {}
    runs = {}
    for k, (p, ln, t) in enumerate(splices):
        if ln == 0:
            ins.setdefault(p, []).append(t)
        else:
            runs[p] = (ln, t)
    while i <= len(b):
        for t in ins.get(i, []):
            out.extend(t)
        if i == len(b):
            break
        if i in runs:
            ln, t = runs[i]
            out.extend(t)
            i += ln
        else:
            out.append(b[i])
            i += 1
    return out


def apply_one(cur, p, ln, t):
    return cur[:p] + list(t) + cur[p + ln:]


def run(b, splices, order):
    cur = list(b)
    idx = list(range(len(splices)))
    if order == "rev_list":
        seq = list(reversed(idx))
    else:
        seq = sorted(idx, key=lambda k: -splices[k][0])
    for k in seq:
        p, ln, t = splices[k]
        cur = apply_one(cur, p, ln, t)
    return cur


def ordered(splices):
    return all(splices[i][0] + splices[i][1] <= splices[i + 1][0] for i in range(len(splices) - 1))


def main():
    checked = {"rev_list": [0, 0], "desc_start": [0, 0]}
    example = {}
    for n in range(0, 5):
        b = [f"b{i}" for i in range(n)]
        singles = [(p, ln, t) for p in range(n + 1) for ln in range(0, n - p + 1) for t in ("", "X")
                   if not (ln == 0 and t == "")]
        for s1, s2 in itertools.product(singles, repeat=2):
            sp = [s1, (s2[0], s2[1], s2[2].replace("X", "Y"))]
            if not ordered(sp):
                continue
            want = meaning(b, sp)
            for order in checked:
                got = run(b, sp, order)
                checked[order][0] += 1
                if got != want:
                    checked[order][1] += 1
                    example.setdefault(order, (b, sp, want, got))
    for order, (cases, bad) in checked.items():
        print(f"{order}: ordered two-splice requests={cases} mismatches={bad}")
        if order in example:
            b, sp, want, got = example[order]
            print(f"  first mismatch: B={b} splices={sp} meaning={want} got={got}")


if __name__ == "__main__":
    main()
