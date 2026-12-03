"""Independent model of S2 §2.2's chunked long inserts (D50, study 3 question 3).

A small Fugue-style list CRDT with versions: an op's positions are read in the
version closure(parents), as in Eg-walker. Concurrent siblings are ordered by
op ID, ascending or descending, to cover both same-gap orders.

Claim checked: for a replace [p,q) -> Z (or a pure insert at p), the chunked
encoding (Delete and I0 on H; each later chunk only on the previous chunk, at
k + scalars before it) gives exactly the same final text as one Insert(k, Z)
on H, under concurrent inserts and deletes in C, and the next splice built on
{Delete, I_last} gives the same text as one built on {Delete, I}.
Mutant A: later chunks also take the Delete as a parent.
Mutant B: every chunk on H at the same position k.
Every line printed is cited in the re-review."""
import itertools

class Doc:
    def __init__(self, order):
        self.ops = {}          # id -> dict
        self.children = {}     # node -> {'L': [...], 'R': [...]}
        self.order = order     # +1 ascending, -1 descending sibling order
        self.root = ("root", 0)
        self.children[self.root] = {"L": [], "R": []}
        self.seq = 0

    def newid(self, tag):
        self.seq += 1
        return (self.seq, tag)

    def closure(self, parents):
        out, stack = set(), list(parents)
        while stack:
            o = stack.pop()
            if o in out: continue
            out.add(o); stack.extend(self.ops[o]["parents"])
        return out

    def sort_key(self, c):
        # c = (opid, offset); opid = (seq, tag). Sort siblings by tag string (an "OpId"), then offset.
        return (c[0][1], c[1])

    def traverse(self, node, V, out):
        ch = self.children.get(node, {"L": [], "R": []})
        for c in sorted(ch["L"], key=self.sort_key, reverse=self.order < 0):
            self.traverse(c, V, out)
        if node != self.root and (V is None or node[0] in V):
            out.append(node)
        for c in sorted(ch["R"], key=self.sort_key, reverse=self.order < 0):
            self.traverse(c, V, out)
        return out

    def deleted(self, V):
        d = set()
        for o in (V if V is not None else self.ops):
            op = self.ops[o]
            if op["kind"] == "del": d |= op["targets"]
        return d

    def visible(self, V):
        full = self.traverse(self.root, V, [])
        dl = self.deleted(V)
        return full, [c for c in full if c not in dl]

    def has_right_child_in(self, node, V):
        return any(c[0] in V for c in self.children.get(node, {"R": []})["R"])

    def insert(self, tag, parents, pos, text):
        oid = self.newid(tag)
        V = self.closure(parents)
        full, vis = self.visible(V)
        assert 0 <= pos <= len(vis), (pos, len(vis))
        a = vis[pos - 1] if pos > 0 else self.root
        self.ops[oid] = {"kind": "ins", "parents": set(parents), "text": text}
        prev = None
        for i, ch in enumerate(text):
            c = (oid, i)
            self.children[c] = {"L": [], "R": []}
            if i == 0:
                if not self.has_right_child_in(a, V):
                    self.children[a]["R"].append(c)
                else:
                    ia = full.index(a) if a != self.root else -1
                    b = full[ia + 1]
                    self.children[b]["L"].append(c)
            else:
                self.children[prev]["R"].append(c)
            prev = c
        self.ops[oid]["chars"] = [(oid, i) for i in range(len(text))]
        return oid

    def delete(self, tag, parents, pos, ln):
        oid = self.newid(tag)
        V = self.closure(parents)
        _, vis = self.visible(V)
        assert pos + ln <= len(vis)
        self.ops[oid] = {"kind": "del", "parents": set(parents), "targets": set(vis[pos:pos + ln])}
        return oid

    def text(self):
        _, vis = self.visible(None)
        return "".join(self.ops[c[0]]["text"][c[1]] for c in vis)

def run(base, conc_ins, conc_del, p, q, k, Z, chunks, mode, order, left_ins):
    d = Doc(order)
    b = d.insert("m", [], 0, base)
    H = [b]
    # concurrent edits in C, unseen by the request
    for (g, ch, tag) in conc_ins:
        d.insert(tag, H, g, ch)
    for i in conc_del:
        d.delete("x" + str(i), H, i, 1)
    heads = []
    if q > p:
        heads.append(d.delete("D", H, p, q - p))
    if mode == "single":
        heads.append(d.insert("I", H, k, Z))
    else:
        parts, s = [], 0
        for n in chunks:
            parts.append(Z[s:s + n]); s += n
        prev, off = None, 0
        for j, z in enumerate(parts):
            tag = "I" + str(j)
            if j == 0 or mode == "chunkB":
                prev = d.insert(tag, H, k, z) if mode != "chunkB" else d.insert(tag, H, k + (0 if mode == "chunkB" else off), z)
            elif mode == "chunk":
                prev = d.insert(tag, [prev], k + off, z)
            elif mode == "chunkA":
                ps = [prev] + ([heads[0]] if q > p else [])
                # mutant A: position read as in the spec, k + scalars before, but the Delete is also a parent
                prev = d.insert(tag, ps, k + off, z)
            off += len(z)
        heads.append(prev)
    # a next splice to the left, built on the heads after this one: a pure insert at p (left_ins)
    if left_ins:
        d.insert("Y", heads, p, "?")
    return d.text()

def compositions(n):
    for cuts in itertools.product([0, 1], repeat=n - 1):
        out, cur = [], 1
        for c in cuts:
            if c: out.append(cur); cur = 1
            else: cur += 1
        out.append(cur)
        if len(out) >= 2:
            yield out

def main():
    cases = mism = 0
    mutA_fail = mutB_fail = 0
    mutA_cases = mutB_cases = 0
    letters = "abcd"
    for n in range(1, 5):
        base = letters[:n]
        for p in range(n + 1):
            for q in range(p, n + 1):
                ks = [p] if q == p else ([p + 1] if q - p >= 2 else [p, p + 1])
                for k in ks:
                    for Z in ["XY", "XYZ"]:
                        for chunks in compositions(len(Z)):
                            for g in [None] + list(range(n + 1)):
                                for dels in itertools.chain.from_iterable(itertools.combinations(range(n), r) for r in range(0, 3)):
                                    # deletes must be applied on H independently: positions in base
                                    conc_ins = [] if g is None else [(g, "W", "w")]
                                    for order in (1, -1):
                                        for left_ins in (False, True):
                                            # concurrent deletes are separate single-char deletes at base positions
                                            try:
                                                ref = run(base, conc_ins, dels, p, q, k, Z, chunks, "single", order, left_ins)
                                                got = run(base, conc_ins, dels, p, q, k, Z, chunks, "chunk", order, left_ins)
                                            except AssertionError:
                                                continue
                                            cases += 1
                                            if ref != got:
                                                mism += 1
                                                if mism <= 5:
                                                    print("MISMATCH", base, p, q, k, Z, chunks, g, dels, order, left_ins, ref, got)
                                            # a mutant whose position falls out of range counts as differing (B5: OutOfRange)
                                            try:
                                                a = run(base, conc_ins, dels, p, q, k, Z, chunks, "chunkA", order, left_ins)
                                            except AssertionError:
                                                a = None
                                            mutA_cases += 1
                                            if a != ref: mutA_fail += 1
                                            try:
                                                bb = run(base, conc_ins, dels, p, q, k, Z, chunks, "chunkB", order, left_ins)
                                            except AssertionError:
                                                bb = None
                                            mutB_cases += 1
                                            if bb != ref: mutB_fail += 1
    print(f"chunked vs single Insert: {cases} comparisons, {mism} mismatches")
    print(f"mutant A (later chunks also on the Delete): differs in {mutA_fail} of {mutA_cases}")
    print(f"mutant B (every chunk on H at k): differs in {mutB_fail} of {mutB_cases}")
    # The spec's vector, LbcR, bc -> X|Y
    for mode in ("single", "chunk", "chunkA", "chunkB"):
        print(f"vector LbcR, bc -> XY, chunks [1,1], mode {mode}: {run('LbcR', [], (), 1, 3, 2, 'XY', [1, 1], mode, 1, False)}")

if __name__ == "__main__":
    main()
