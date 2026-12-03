"""S2 §2.2 r2 'Several splices': reverse list order, each splice on the heads the
previous produced. Reuses chunk_model.Doc. Prints every line cited."""
import itertools, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from chunk_model import Doc  # noqa: E402  (module-level checks in chunk_model run on import)

def apply(base, splices, order_mode):
    d = Doc(1)
    b = d.insert("m", [], 0, base)
    heads = [b]
    seq = list(reversed(splices)) if order_mode == "reverse-list" else sorted(splices, key=lambda s: -s[0])
    for j, (p, ln, t) in enumerate(seq):
        new = []
        if ln: new.append(d.delete(f"D{j}", heads, p, ln))
        if t:  new.append(d.insert(f"I{j}", heads, p, t))
        heads = new
    return d.text()

def meaning(base, splices):
    out, i = [], 0
    for p, ln, t in splices:
        out.append(base[i:p]); out.append(t); i = p + ln
    out.append(base[i:])
    return "".join(out)

def ordered(sp):
    return all(sp[i][0] + sp[i][1] <= sp[i+1][0] for i in range(len(sp) - 1))

print("vector abcd [(1,0,X),(1,2,'')]: reverse-list ->", apply("abcd", [(1, 0, "X"), (1, 2, "")], "reverse-list"),
      "; sort-by-start ->", apply("abcd", [(1, 0, "X"), (1, 2, "")], "sort-by-start"))
print("vector ab [(1,0,X),(1,0,Y)]: reverse-list ->", apply("ab", [(1, 0, "X"), (1, 0, "Y")], "reverse-list"))
print("abcd [(1,2,''),(1,0,X)] ordered?", ordered([(1, 2, ""), (1, 0, "X")]))
tot = bad = 0
for n in range(1, 5):
    base = "abcd"[:n]
    sps = [(p, l, t) for p in range(n + 1) for l in range(n - p + 1) for t in ("", "X", "Y") if l or t]
    for a, b in itertools.product(sps, repeat=2):
        sp = [a, b]
        if not ordered(sp): continue
        tot += 1
        if apply(base, sp, "reverse-list") != meaning(base, sp): bad += 1
print(f"ordered two-splice requests over bases of 1-4 chars: {tot}, reverse-list mismatches vs meaning: {bad}")
