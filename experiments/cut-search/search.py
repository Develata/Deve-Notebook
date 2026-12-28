"""docs/work/5b-cut.md, draft 4: a random search over members that keep the rules, removed ones
that do not know it yet, new ones, and any order of delivery. Sets are bit masks over op numbers.
No code is shared with experiments/epoch-model.

    python3 -I search.py all SECONDS FIRST_SEED      every rule on
    python3 -I search.py RULE SECONDS FIRST_SEED     one rule off: it has to fail
"""
import random, sys, time
from collections import namedtuple

Op = namedtuple("Op", "kind key grant par L R reach ask X")  # L, R strict pasts
PROTO = {"ask", "promise", "cut", "cancel"}


def bits(m):
    while m:
        b = m & -m
        yield b.bit_length() - 1
        m ^= b


class Fail(Exception):
    pass


class World:
    def __init__(s, off=()):
        s.ops, s.T, s.off, s.memo = [], 0, set(off), {}
        s.kinds = {k: 0 for k in ("grant", "revoke", "ask", "promise", "cut", "cancel")}

    def add(s, kind, key, grant, deps, par=0, reach=0, ask=None, X=0):
        L = deps | par
        for i in bits(deps | par):
            L |= s.ops[i].L
        R = par
        for i in bits(par):
            R |= s.ops[i].R
        s.ops.append(Op(kind, key, grant, par, L, R, reach, ask, X))
        i = len(s.ops) - 1
        if kind in ("ins", "ctl"):
            s.T |= 1 << i
        else:
            s.kinds[kind] |= 1 << i
        return i

    def revoked(s, V, g):  # the grant g is revoked in the set V
        return any(s.ops[r].X >> g & 1 for r in bits(V & s.kinds["revoke"]))

    def removed(s, a, g):
        return s.revoked(s.ops[a].L, g)

    def knows(s, g, a):
        return s.ops[g].L >> a & 1

    def promised(s, V, a, key):
        return any(s.ops[p].ask == a and s.ops[p].key == key for p in bits(V & s.kinds["promise"]))

    def answered(s, V, a, g):
        """The key of g has answered while g was good, so it named all that it signed with g."""
        if "same-grant" in s.off:
            return s.ops[g].X == s.ops[a].key or s.promised(V, a, s.ops[g].X)
        if s.ops[g].X == s.ops[a].key:
            return not s.revoked(V, g)
        return any(s.ops[p].ask == a and s.ops[p].key == s.ops[g].X and not s.revoked(s.ops[p].L, g)
                   for p in bits(V & s.kinds["promise"]))

    def missing(s, a, V):
        out = []
        for g in bits(V & s.kinds["grant"]):
            if s.knows(g, a) or s.answered(V, a, g):
                continue
            if s.revoked(V if "revoked-in-ask" in s.off else s.ops[a].L, g):
                continue
            out.append(g)
        return out

    def valid(s, V):
        """The cuts in V that have all answers, by their own pasts alone: (cut, ask, start, past)."""
        out = []
        for c in bits(V & s.kinds["cut"]):
            o = s.ops[c]
            if not any(s.ops[e].ask == o.ask for e in bits(o.L & (s.kinds["cut"] | s.kinds["cancel"]))) \
                    and not s.missing(o.ask, o.L):
                out.append((c, o.ask, s.safe(s.ops[o.ask].X, o.L), o.L))
        return out

    def standing(s, cuts):
        """d leaves c out if c needs an op by somebody that d's ask knew as removed, and d had not taken it.
        c stands if all that leave it out are out. It is out if one that stands leaves it out."""
        def leaves(d, c):
            return any(s.removed(d[1], s.ops[e].grant) for e in bits((c[3] | 1 << c[0]) & s.proto() & ~(d[3] | 1 << d[0])))
        by = {c[0]: [d for d in cuts if d is not c and leaves(d, c)] for c in cuts}
        stand, out = set(), set()
        while True:
            more = {c for c in by if c not in out and all(d[0] in out for d in by[c])}
            gone = {c for c in by if any(d[0] in more for d in by[c])}
            if (more, gone) == (stand, out):
                return [c for c in cuts if c[0] in stand]
            stand, out = more, gone

    def proto(s):
        return s.kinds["ask"] | s.kinds["promise"] | s.kinds["cut"] | s.kinds["cancel"]

    def winner(s, cuts):
        """The one cut that counts: the largest start, then the smaller number."""
        return max(cuts, key=lambda c: (c[2].bit_count(), -c[0]), default=(None, None, 0, 0))

    def floor(s, V):
        """The start that the signer of an op with the past V knew."""
        if ("floor", V) not in s.memo:
            s.memo["floor", V] = s.winner(s.standing(s.valid(V)))[2]
        return s.memo["floor", V]

    def safe(s, X, V):
        if (X, V) not in s.memo:
            s.memo[X, V] = s.safe_(X, V)
        return s.memo[X, V]

    def safe_(s, X, V):
        T = V & s.T
        C = X & T
        while True:
            D = C
            for o in bits(T & ~C):
                D &= s.ops[o].R
                hit = 0 if "reach" in s.off else s.ops[o].reach & D & ~s.floor(s.ops[o].L)
                D &= ~hit
            for y in bits(D):
                if s.ops[y].R & ~D:
                    D &= ~(1 << y)
            if D == C:
                return C
            C = D

    def judge(s, S, keys, mine):
        """What a device with the ops S shows. keys: those it signs for. mine: their grants."""
        tag = (S, keys, mine)
        if tag in s.memo:
            return s.memo[tag]
        known = s.valid(S)
        while True:  # a cut that waits does not count and leaves nothing out: the list only shrinks
            cuts = s.standing(known)
            adm, late = s.pass_(S, keys, mine, cuts)
            wait = [c for c in cuts if not adm >> c[0] & 1]
            if not wait:
                break
            known = [c for c in known if c not in wait]
        for c in cuts:
            for d in cuts:
                if c[2] & ~d[2] and d[2] & ~c[2]:
                    raise Fail("two starts that do not contain each other")
        start = s.winner(cuts)[2]
        s.memo[tag] = (adm, late, cuts, start)
        return s.memo[tag]

    def over(s, a, adm, cuts):
        for e in bits(adm & (s.kinds["cut"] | s.kinds["cancel"])):
            if s.ops[e].ask == a:
                return True
        if "over" in s.off:
            return False
        for c, b, C, V in cuts:
            if b == a or not V >> a & 1:
                continue
            if s.removed(b, s.ops[a].grant):
                return True  # its cut would be in V if anybody had taken it
            if any(s.removed(b, g) for g in s.missing(a, V)):
                return True  # nor would the promise that a still needs
        return False

    def bound(s, S, keys, mine, adm, cuts):
        for a in bits(S & s.kinds["ask"]):
            if s.ops[a].key in keys or s.over(a, adm, cuts):
                continue
            if any(s.promised(S, a, k) for k in keys) or any(s.knows(g, a) for g in mine):
                yield a

    def pass_(s, S, keys, mine, cuts):
        adm = late = 0
        # Whether an ask is over depends on what is taken: judge asks first with all of S.
        guards = []
        for a in s.bound(S, keys, mine, S, cuts):
            seen = 0
            if "witness" not in s.off:
                for q in bits(S):
                    o = s.ops[q]
                    if o.grant is None or not s.removed(a, o.grant):
                        seen |= o.L
            guards.append((a, seen))
        best = s.winner(cuts)
        for i in bits(S):
            o, b = s.ops[i], 1 << i
            if o.L & late:
                late |= b
                continue
            if o.L & ~adm:
                continue
            text = s.T & b
            bad = wait = False
            c, _, C, V = best
            if text and c is not None and not (V | 1 << c) & b:
                bad = bool(C & ~o.R or (not o.L >> c & 1 and o.reach & C))
            if o.kind in PROTO:
                bad = any(not (V | 1 << c) & b and s.removed(a, o.grant) for c, a, _, V in cuts)
            for a, seen in guards:
                if o.grant is None or not s.removed(a, o.grant) or seen & b or "removed" in s.off:
                    continue
                X = s.ops[a].X
                if text and not (X & ~o.R or o.reach & X) or not text and o.kind not in PROTO:
                    continue
                wait = True
            if bad:
                late |= b
            elif not wait:
                adm |= b
        return adm, late


class Device:
    def __init__(s, w, keys):
        s.w, s.keys, s.S, s.grants = w, frozenset(keys), 0, {}
        s.shown, s.start, s.counted, s.steady = 0, 0, set(), True

    def mine(s):
        return frozenset(s.grants.values())

    def view(s):
        return s.w.judge(s.S, s.keys, s.mine())

    def live(s, k):
        return k in s.grants and not s.w.revoked(s.S, s.grants[k])

    def put(s, i):
        s.S |= 1 << i
        return i


def heads(w, m):
    r = m
    for i in bits(m):
        r &= ~w.ops[i].R
    return r


def tops(w, m):
    r = m
    for i in bits(m):
        r &= ~w.ops[i].L
    return r


def edit(w, d, k, rnd, old, undo):
    adm, _, cuts, start = d.view()
    text = adm & w.T
    base = text
    if old and text:
        base = 0
        for i in rnd.sample(list(bits(text)), min(2, text.bit_count())):
            base |= 1 << i | w.ops[i].R
        base |= start
        for i in bits(start):
            base |= w.ops[i].R
    reach = 0
    if undo:  # it may touch the start too, and then acts on the rest only
        pool = list(bits(base))
        for i in rnd.sample(pool, min(len(pool), rnd.randint(1, 3))):
            reach |= 1 << i
        if not reach & ~start:
            return
    for a in bits(adm & w.kinds["ask"]):  # the rule for signing
        if w.ops[a].key == k or w.over(a, adm, cuts):
            continue
        if w.promised(d.S, a, k) or w.knows(d.grants[k], a):
            X = w.ops[a].X
            if "sign-base" not in w.off and X & ~base:
                return
            if "sign-undo" not in w.off and reach & X & (~start if "strict" in w.off else ~0):
                return
    names = 0
    if undo and cuts and "duty" not in w.off:
        names = 1 << w.winner(cuts)[0]
    d.put(w.add("ctl" if undo else "ins", k, d.grants[k], 1 << d.grants[k] | names, heads(w, base), reach))


def ask(w, d, k, rnd, clear=False):
    adm, _, _, start = d.view()
    text = adm & w.T
    if clear:
        X = start
    else:
        pool = list(bits(text & ~start))
        if not pool:
            return None
        i = rnd.choice(pool[-4:])
        X = 1 << i | w.ops[i].R | start
        if rnd.random() < .5:  # it need not be safe
            X = w.safe(X, adm)
    return d.put(w.add("ask", k, d.grants[k], tops(w, adm) | 1 << d.grants[k], X=X))


def answer(w, d, k, a):
    adm, _, cuts, _ = d.view()
    if not adm >> a & 1 or w.ops[a].key == k or w.promised(d.S, a, k) or w.over(a, adm, cuts):
        return False
    if w.knows(d.grants[k], a) or w.removed(a, d.grants[k]):
        return False
    known = tops(w, adm)
    if "names-all" in w.off:
        known = 1 << a
    d.put(w.add("promise", k, d.grants[k], known | 1 << a | 1 << d.grants[k], ask=a))
    return True


def decide(w, d, k, a, cancel=False):
    adm, _, cuts, _ = d.view()
    if not adm >> a & 1 or w.ops[a].key != k or w.over(a, adm, cuts):
        return False
    if not cancel and w.missing(a, adm):
        return False
    d.put(w.add("cancel" if cancel else "cut", k, d.grants[k], tops(w, adm), ask=a))
    return True


def send(w, m, n, rnd, p):
    for k in m.keys:  # a removed device delivers nothing before a new grant (D163)
        if k not in m.grants:
            return
        if w.revoked(n.S, m.grants[k]):
            return
    for i in bits(m.S & ~n.S):
        if w.ops[i].L & ~n.S == 0 and rnd.random() < p:
            n.put(i)


def renew(w, d):
    """A device uses the newest grant of each key that it has taken."""
    for k in d.keys:
        for g in bits(d.S & w.kinds["grant"]):
            if w.ops[g].X == k and not w.revoked(d.S, g) and (not d.live(k) or g > d.grants[k]):
                d.grants[k] = g


def check(w, d):
    adm, late, cuts, start = d.view()
    for o in bits(adm & w.T & ~start):  # by the definition, not by safe()
        if start & ~w.ops[o].R or w.ops[o].reach & start & ~w.floor(w.ops[o].L):
            raise Fail(f"{sorted(d.keys)}: the start is not safe for an op that is shown")
    if d.steady:
        if d.shown & ~adm:
            raise Fail(f"{sorted(d.keys)} showed {list(bits(d.shown & ~adm))} and takes it back")
        if d.start & ~start:
            raise Fail("a start went back")
        if d.counted - {c[0] for c in cuts}:
            raise Fail("a cut that counted counts no more")
        d.shown, d.start, d.counted = adm, start, {c[0] for c in cuts}


def run(seed, steps, off, tally):
    rnd = random.Random(seed)
    w = World(off)
    star = rnd.random() < .4
    root = w.add("grant", 0, None, 0, X=0)
    devices = [Device(w, [0]), Device(w, [1]), Device(w, [2, 3])]
    everyone = 1 << root
    for k in (1, 2, 3):
        everyone |= 1 << w.add("grant", 0, root, everyone, X=k)
    for d in devices:
        d.S = everyone
        renew(w, d)
    owner = devices[0]
    gone, fresh = [], 4
    old_text = rnd.random() < .7
    for _ in range(rnd.randint(0, 5)):  # a common beginning
        d = rnd.choice(devices)
        edit(w, d, min(d.keys), rnd, False, False)
        for e in devices:
            for n in (owner, *devices):
                if e is not n:
                    send(w, e, n, rnd, 1)
                    send(w, n, e, rnd, 1)
    most = rnd.randint(1, 4)
    weight = [rnd.expovariate(1) * f for f in (3, 2, .5, 2, .15, .15)]
    if rnd.random() < .5:
        weight[4] = weight[5] = 0
    for _ in range(steps):
        d = rnd.choice(devices)
        k = rnd.choice(sorted(d.keys))
        x = rnd.choices(range(6), weight)[0]
        if x == 0:
            n = rnd.choice(devices)
            if star and d is not owner:
                n = owner
            if n is not d:
                send(w, d, n, rnd, rnd.choice((1, 1, .7)))
                for e in (d, n):
                    renew(w, e)
        elif x < 4 and (not d.live(k) or not d.view()[0] >> d.grants[k] & 1):
            continue
        elif x == 1:
            edit(w, d, k, rnd, old_text and rnd.random() < .5, rnd.random() < .35)
        elif x == 2 and w.kinds['ask'].bit_count() < most:
            ask(w, d, k, rnd, rnd.random() < .05)
        elif x in (2, 3):
            asks = list(bits(d.S & w.kinds["ask"]))
            if asks:
                a = rnd.choice(asks)
                if w.ops[a].key == k:
                    decide(w, d, k, a, rnd.random() < .06)
                else:
                    answer(w, d, k, a)
        elif x == 4:
            if gone:
                continue
            e = rnd.choice(devices[1:])
            adm = owner.view()[0]
            hit = 0
            for g in bits(adm & w.kinds["grant"]):
                if w.ops[g].X in e.keys:
                    hit |= 1 << g
            if hit:
                owner.put(w.add("revoke", 0, owner.grants[0], tops(w, adm), X=hit))
                e.steady = False
                gone.append(e)
        else:
            adm = owner.view()[0]
            known = tops(w, adm)
            if "grant-names" in off:
                known = 1 << owner.grants[0]
            if gone and rnd.random() < .5:
                for key in sorted(gone[0].keys):
                    owner.put(w.add("grant", 0, owner.grants[0], known, X=key))
                gone.clear()
            elif fresh < 6:
                g = owner.put(w.add("grant", 0, owner.grants[0], known, X=fresh))
                e = Device(w, [fresh])
                e.S = 1 << g | w.ops[g].L
                renew(w, e)
                devices.append(e)
                fresh += 1
        for e in devices:
            check(w, e)
    # Quiet: all that are not removed are online. Every ask has to end.
    for e in devices:
        for _ in range(2):
            send(w, owner, e, rnd, 1)
            renew(w, e)
    here = [e for e in devices if all(e.live(k) for k in e.keys) and e not in gone]
    for turn in range(14):
        for _ in range(3):
            for m in here:
                for n in here:
                    if m is not n and (not star or owner in (m, n)):
                        send(w, m, n, rnd, 1)
                        renew(w, n)
        busy = False
        for e in here:
            for k in sorted(e.keys):
                for a in bits(e.S & w.kinds["ask"]):
                    busy |= answer(w, e, k, a) or decide(w, e, k, a)
            check(w, e)
        if not busy:
            adm, _, cuts, _ = owner.view()
            left = [a for a in bits(owner.S & w.kinds["ask"])
                    if not w.over(a, adm, cuts) and adm >> a & 1]
            if not left:
                break
            stuck = any(w.revoked(adm, g) for a in left for g in [w.ops[a].grant] + w.missing(a, adm))
            if not stuck:
                raise Fail(f"asks {left} never end")
            if turn > 8 or ask(w, owner, 0, rnd) is None:
                ask(w, owner, 0, rnd, True)
    else:
        raise Fail("no end")
    views = [e.view() for e in here]
    for e, v in zip(here, views):
        if (v[0], v[1], v[3]) != (views[0][0], views[0][1], views[0][3]) or e.S != here[0].S:
            raise Fail("two devices with the same ops differ")
        if e.S & ~(v[0] | v[1]):
            raise Fail(f"ops {list(bits(e.S & ~(v[0] | v[1])))} wait for ever")
    adm, late, cuts, start = views[0]
    for i in bits(late):
        if not w.revoked(owner.S, w.ops[i].grant):
            raise Fail(f"op {i} of a member that kept the rules is late")
    tally["cuts"] += len(cuts)
    tally["real"] += sum(1 for c in cuts if c[2])
    tally["smaller"] += sum(1 for c in cuts if c[2] != w.ops[c[1]].X)
    tally["late"] += late.bit_count()
    tally["asks"] += w.kinds["ask"].bit_count()
    tally["two open"] += sum(1 for a in bits(w.kinds["ask"]) for b in bits(w.kinds["ask"])
                             if a < b and not w.ops[b].L >> a & 1)
    tally["removed"] += w.kinds["revoke"].bit_count()
    tally["ops"] += len(w.ops)


if __name__ == "__main__":
    rules = sys.argv[1:2]
    off = [] if not rules or rules[0] == "all" else rules
    seconds = float(sys.argv[2]) if len(sys.argv) > 2 else 20
    first = int(sys.argv[3]) if len(sys.argv) > 3 else 0
    tally = dict.fromkeys(("cuts", "real", "smaller", "late", "asks", "two open", "removed", "ops"), 0)
    end, seed, fails = time.time() + seconds, first, {}
    while time.time() < end:
        try:
            run(seed, 20 + seed % 70, off, tally)
        except Fail as e:
            text = str(e)
            kind = "".join(c for c in text if not c.isdigit() and c not in "[], ")
            fails.setdefault(kind, [0, seed, text])[0] += 1
            if len(fails[kind]) and seed % 70 < fails[kind][1] % 70:
                fails[kind][1:] = [seed, text]
        seed += 1
    print(off or "all rules", seed - first, "histories", {k: v for k, v in tally.items()})
    for n, s, t in fails.values():
        print("  FAIL", n, "times, e.g. seed", s, ":", t)
