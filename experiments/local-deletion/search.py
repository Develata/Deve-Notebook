"""Each device deletes old history from itself only. The rules are in docs/work/5b-cut.md, §§2 to 4.
Ops are numbers, sets of ops are bit masks. It checks who holds which history, not the replay of a text.
  python3 -I search.py all|wait|safe|compare|grants SECONDS SEED      (all rules, or one of them off: that has to fail)"""
import random, sys, time

def bits(m):
    while m:
        b = m & -m
        yield b.bit_length() - 1
        m ^= b

class Fail(Exception): pass

class World:
    """What was ever signed. R is the past through the text, L through everything, both with the op itself."""
    def __init__(s): s.R, s.L, s.reach, s.by, s.new, s.rev, s.gov = [], [], [], [], [], [], 0
    def add(s, by, base, reach=0, deps=0, new=None, rev=0, gov=False):
        n = len(s.R); R = L = 0
        for i in bits(base): R |= s.R[i]
        for i in bits(base | deps): L |= s.L[i]
        s.R.append(R | 1 << n); s.L.append(L | 1 << n)
        s.reach.append(reach); s.by.append(by); s.new.append(new); s.rev.append(rev)
        if gov: s.gov |= 1 << n
        return n
    def safe(s, X, V):
        """The greatest safe start inside X, for a device that has V."""
        T = V & ~s.gov; C = X & T
        while True:
            D = C
            for o in bits(T & ~C): D &= s.R[o] & ~s.reach[o]
            for y in bits(D):
                if s.R[y] & ~D: D &= ~(1 << y)
            if D == C: return C
            C = D
    def members(s, V):
        gone = 0
        for r in bits(V & s.gov): gone |= s.rev[r]
        return {s.new[g] for g in bits(V & s.gov & ~gone) if s.new[g] is not None}

class Device:
    def __init__(s, name): s.name, s.V, s.C, s.said, s.aside, s.stayed, s.old, s.filler = name, 0, 0, {}, 0, True, None, None

def tell(w, a, b):
    """Statements: each says what it has, and passes on what others said."""
    for x, y in ((a, b), (b, a)):
        for n, W in {**x.said, x.name: x.V}.items():
            if n != y.name and W.bit_count() > y.said.get(n, 0).bit_count(): y.said[n] = W

def give(w, g, d, rnd, part, tally):
    """g hands d ops that d lacks, with the history that they need. Exact, or Fail."""
    new = 0
    for i in bits(g.V & ~d.V):
        if w.L[i] & ~(d.V | new | 1 << i) or part and rnd.random() < .35: continue
        new |= 1 << i
    if new & g.C: raise Fail("an op that the other lacks is already deleted")
    V = d.V | new
    if w.safe(d.C, V) != d.C:
        held = (d.V & ~d.C) | (g.V & ~g.C)
        if w.safe(g.C, V) != g.C: raise Fail("the start of the giver is not safe")
        if V & ~w.gov & ~g.C & ~held: raise Fail("neither has the history that the op needs")
        d.C = g.C; tally["back"] += 1
    d.V = V

def anew(w, g, d, tally):
    """d lacks something that g has deleted. It takes the document from g and keeps what does not fit aside."""
    if d.stayed: raise Fail("a device that stayed a member has to begin anew")
    N = d.V & ~g.V & ~d.C
    while True:
        M = N
        for o in bits(N):
            if w.L[o] & ~(g.V | M) or o not in bits(w.gov) and (g.C & ~w.R[o] or g.C & w.reach[o]): M &= ~(1 << o)
        if M == N: break
        N = M
    d.aside |= d.V & ~(g.V | N) & ~w.gov
    d.V, d.C = g.V | N, g.C; tally["anew"] += 1

def meet(w, a, b, rnd, part, off, tally):
    for x, y in ((a, b), (b, a)):
        if not x.V: continue
        if y.V and off != "grants": y.V |= x.V & w.gov     # grants and revocations go first, and all of them
    first = [x for x in (a, b) if not x.V]
    if first:
        d = first[0]; g = b if d is a else a
        if len(first) == 1 and d.name in w.members(g.V) and g.name in w.members(g.V):
            d.V, d.C, d.stayed, d.filler = g.V, g.C, g.stayed, g    # the first load, whole
            tell(w, a, b); tally["first"] += 1
        return
    m = w.members(a.V)
    if a.name not in m or b.name not in m: return
    la, lb = b.C & ~a.V, a.C & ~b.V                # each looks whether it has all of the other's start
    if (la or lb) and off != "compare":
        if la and lb: tally["both"] += 1; d = a if not a.stayed else b
        else: d = a if la else b
        anew(w, b if d is a else a, d, tally)
        return meet(w, a, b, rnd, part, off, tally)
    give(w, a, b, rnd, part, tally)
    if not part or rnd.random() < .7: give(w, b, a, rnd, part, tally)
    tell(w, a, b)

def unknown(w, ds, f, V):
    """The devices that began with what f gave them, and whose grant is not in V. Nobody waits for them."""
    for e in ds:
        g = e.filler
        while g and g is not f: g = g.filler
        if g and not any(w.new[i] == e.name for i in bits(V & w.gov)): e.stayed = False

def run(seed, off, tally):
    rnd = random.Random(seed); w = World(); ds = []; lost = 0
    n0 = rnd.randint(2, 4); base = 0
    for n in range(n0): base |= 1 << w.add(None, 0, deps=base, new=n, gov=True)
    for n in range(n0): ds.append(Device(n)); ds[-1].V = base
    for _ in range(rnd.randint(10, 60)):
        d = rnd.choice(ds); x = rnd.random()
        if not d.V: x = .5
        T = d.V & ~w.gov; on = d.name in w.members(d.V)
        if x < .36:
            if not on: continue
            b = T
            if rnd.random() < .4 and T & ~d.C:     # on an old version that this device still has
                b = d.C
                for i in rnd.sample(list(bits(T)), min(2, T.bit_count())): b |= w.R[i]
            pool = list(bits(b & ~d.C)); r = 0
            if pool and rnd.random() < .35: r = sum(1 << i for i in set(rnd.choices(pool, k=2)))
            d.V |= 1 << w.add(d.name, b, r, d.V & w.gov)
        elif x < .76:
            e = rnd.choice(ds)
            if e is not d: meet(w, d, e, rnd, rnd.random() < .4, off, tally)
        elif x < .92:
            pool = list(bits(T))
            if not pool or not on: continue
            X = w.R[rnd.choice(pool)] | d.C
            for n in w.members(d.V) - {d.name}:
                W = d.said.get(n, 0)
                if W & ~d.V & ~w.gov: W = 0        # d cannot read a statement whose heads it lacks
                if off != "wait": X &= W
            C = w.safe(X, d.V) if off != "safe" else X
            if C & ~d.C and not d.C & ~C: tally["deletes"] += 1; tally["ops"] += (C & ~d.C).bit_count(); d.C = C
        elif x < .94 and len(ds) < 6 and on:       # a new device, let in by d, filled by whom it meets first
            ds.append(Device(len(ds))); d.V |= 1 << w.add(d.name, 0, deps=d.V & w.gov, new=len(ds) - 1, gov=True)
        elif x < .96 and on:                       # a removal. A new grant can come later
            n = rnd.choice(sorted(w.members(d.V) - {d.name}) or [None])
            if n is None: continue
            gone = sum(1 << g for g in bits(d.V & w.gov) if w.new[g] == n)
            d.V |= 1 << w.add(d.name, 0, deps=d.V & w.gov, rev=gone, gov=True); ds[n].stayed = False
            unknown(w, ds, ds[n], d.V)             # who removes it may not know whom it let in
        elif x < .98 and on:
            out = [n for n in range(len(ds)) if ds[n].V and n not in w.members(d.V)
                   and any(w.new[g] == n for g in bits(d.V & w.gov))]
            if out: d.V |= 1 << w.add(d.name, 0, deps=d.V & w.gov, new=rnd.choice(out), gov=True); tally["again"] += 1
        elif x < .985:                             # history that d has deleted, from one that still has it
            e = rnd.choice(ds)
            if d.V and e.V and not (d.C & ~e.V or e.C & ~d.V) and d.C & ~e.C:
                if e.C & ~d.C or w.safe(e.C, d.V) != e.C: raise Fail("older history cannot be fetched")
                d.C = e.C; tally["older"] += 1
        elif d.old is None: d.old = (d.V, d.C, dict(d.said))   # a copy of its disk
        else:
            lost |= d.V & ~d.old[0]; d.V, d.C, d.said = d.old[0], d.old[1], dict(d.old[2])
            d.old = None; d.stayed = False; tally["restored"] += 1
            unknown(w, ds, d, d.V)                 # it has forgotten whom it let in
    every = [d for d in ds if d.V]
    if off == "grants": return
    for _ in range(2 * len(every) + 2):
        for a in every:
            for b in every:
                if a is not b: meet(w, a, b, rnd, False, off, tally)
    m = w.members(every[0].V); alive = [d for d in every if d.name in m]
    if any(d.V & w.gov != every[0].V & w.gov for d in every): raise Fail("grants differ at the end")
    if alive and len({d.V for d in alive}) != 1: raise Fail("they do not come together")
    for d in every:
        if w.safe(d.C, d.V) != d.C: raise Fail("a start is not safe")
    kept = lost
    for d in every: kept |= d.V | d.aside
    if ((1 << len(w.R)) - 1) & ~w.gov & ~kept: raise Fail("an edit is nowhere")
    for d in alive: tally["aside"] += (d.aside & ~d.V).bit_count()

off, seconds, seed = sys.argv[1], float(sys.argv[2]), int(sys.argv[3])
end, n, bad = time.time() + seconds, 0, {}
tally = dict.fromkeys(("deletes", "ops", "back", "first", "again", "restored", "anew", "both", "aside", "older"), 0)
while time.time() < end:
    n += 1
    try: run(seed + n, off, tally)
    except Fail as e: bad.setdefault(str(e), []).append(seed + n)
print(off, n, "histories", tally)
for k, v in bad.items(): print("  FAIL", len(v), "times, seed", v[0], ":", k)
sys.exit(bool(bad))
