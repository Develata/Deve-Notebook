"""A short history for each rule that the random search seldom reaches: it holds with all rules
and fails without the one."""
import random
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from search import *

def start(off):
    w = World(off)
    ds = [Device(w, [0]), Device(w, [1]), Device(w, [2])]
    have = 1 << w.add("grant", 0, None, 0, X=0)
    for k in (1, 2):
        have |= 1 << w.add("grant", 0, 0, have, X=k)
    for d in ds:
        d.S = have
        renew(w, d)
    return w, ds

def text(w, d, base, undo=0):
    """Signs only what the rule for signing allows."""
    k = min(d.keys)
    adm, _, cuts, _ = d.view()
    for a in bits(adm & w.kinds["ask"]):
        if w.ops[a].key != k and not w.over(a, adm, cuts) and (w.promised(d.S, a, k) or w.knows(d.grants[k], a)):
            if "sign-base" not in w.off and w.ops[a].X & ~base:
                return None
            if undo & w.ops[a].X & (~d.view()[3] if "strict" in w.off else ~0):
                return None
    names = 0
    if undo and cuts and "duty" not in w.off:
        names = 1 << w.winner(cuts)[0]
    return d.put(w.add("ctl" if undo or names else "ins", k, d.grants[k], 1 << d.grants[k] | names, heads(w, base), undo))

def pick(w, d, X):
    k = min(d.keys)
    return d.put(w.add("ask", k, d.grants[k], tops(w, d.view()[0]), X=X))

def revoke(w, d, e):
    e.steady = False
    return d.put(w.add("revoke", 0, d.grants[0], tops(w, d.view()[0]), X=sum(1 << g for g in e.mine())))

def grant(w, d, key):
    known = 1 << d.grants[0] if "grant-names" in w.off else tops(w, d.view()[0])
    return d.put(w.add("grant", 0, d.grants[0], known, X=key))

def pass_on(w, m, *ns):
    for n in ns:
        send(w, m, n, random.Random(0), 1)
        renew(w, n)
        check(w, n)
        check(w, m)

def text_id(m):
    return m.bit_length() - 1

def common(off):
    w, (a, b, c) = start(off)
    x = 1 << text(w, b, 0)
    y = 1 << text(w, b, x)
    pass_on(w, b, a, c)
    return w, a, b, c, x, y

def base(off):  # an edit on an old copy after the promise
    w, a, b, c, x, y = common(off)
    q = pick(w, a, x | y)
    pass_on(w, a, b, c)
    assert answer(w, b, 1, q) and answer(w, c, 2, q)
    pass_on(w, b, a); pass_on(w, c, a)
    text(w, b, x); check(w, b)
    assert decide(w, a, 0, q)
    pass_on(w, a, b, c)
    return w, a

def duty(off):  # an undo after the cut that also reaches below the start
    w, a, b, c, x, y = common(off)
    q = pick(w, a, x)
    pass_on(w, a, b, c)
    assert answer(w, b, 1, q) and answer(w, c, 2, q)
    pass_on(w, b, a); pass_on(w, c, a)
    assert decide(w, a, 0, q)
    pass_on(w, a, b, c)
    u = text(w, b, x | y, x | y); check(w, b)
    if not b.view()[0] >> u & 1:
        raise Fail("an undo that its own device cannot take")
    return w, a

def strict(off):  # an undo that also touches an earlier start, while a second ask is open
    w, a, b, c, x, y = common(off)
    for X in (x, x | y):
        q = pick(w, a, X)
        pass_on(w, a, b, c)
        assert answer(w, b, 1, q) and answer(w, c, 2, q)
        pass_on(w, b, a); pass_on(w, c, a)
        if X == x:
            assert decide(w, a, 0, q)
            pass_on(w, a, b, c)
    z = 1 << text(w, b, x | y)
    text(w, b, x | y | z, x | z); check(w, b)
    assert decide(w, a, 0, q)
    pass_on(w, a, b, c)
    return w, a

def removed(off):  # a removed device comes back with an old edit while an ask is open
    w, a, b, c, x, y = common(off)
    z = text(w, b, x)
    revoke(w, a, b)
    q = pick(w, a, x | y)
    pass_on(w, a, c)
    assert answer(w, c, 2, q)
    pass_on(w, c, a)
    grant(w, a, 1)
    pass_on(w, a, b, c)
    pass_on(w, b, c)
    assert c.S >> z & 1 and (off or not c.view()[0] >> z & 1)
    assert decide(w, a, 0, q)
    pass_on(w, a, c, b)
    assert off or c.view()[1] >> z & 1
    return w, a

def later(off):  # removed after the ask, and its last edit reached one member only
    w, a, b, c, x, y = common(off)
    q = pick(w, a, x | y)
    pass_on(w, a, c)
    assert answer(w, c, 2, q)
    pass_on(w, c, a)
    text(w, b, x)
    pass_on(w, b, c)
    revoke(w, a, b)
    decide(w, a, 0, q)
    pass_on(w, a, c)
    return w, a

def new_key(off):  # a grant by a member that has promised
    w, a, b, c, x, y = common(off)
    q = pick(w, b, x | y)
    pass_on(w, b, a, c)
    assert answer(w, a, 0, q) and answer(w, c, 2, q)
    pass_on(w, a, b); pass_on(w, c, b)
    g = grant(w, a, 4)
    d = Device(w, [4])
    d.S = 1 << g | w.ops[g].L | x | w.ops[text_id(x)].L
    renew(w, d)
    text(w, d, x); check(w, d)
    assert decide(w, b, 1, q)
    pass_on(w, b, a, d)
    return w, a

def after_cut(off):  # a grant that knows nothing of a cut which its host has taken
    w, a, b, c, x, y = common(off)
    q = pick(w, b, x | y)
    pass_on(w, b, a, c)
    assert answer(w, a, 0, q) and answer(w, c, 2, q)
    pass_on(w, a, b); pass_on(w, c, b)
    assert decide(w, b, 1, q)
    pass_on(w, b, a, c)
    g = grant(w, a, 4)
    d = Device(w, [4])
    d.S = 1 << g | w.ops[g].L | x | w.ops[text_id(x)].L
    renew(w, d)
    base = d.view()[0] & w.T if not off else x  # what it has of the text
    assert text(w, d, base); check(w, d)
    pass_on(w, b, a, d)
    return w, a

def late_cut(off):  # the asker is removed with all promises in hand
    w, a, b, c, x, y = common(off)
    q = pick(w, b, x | y)
    pass_on(w, b, a, c)
    assert answer(w, a, 0, q) and answer(w, c, 2, q)
    pass_on(w, a, b); pass_on(w, c, b)
    old = 1 << b.put(w.add("cut", 1, b.grants[1], tops(w, b.view()[0]), ask=q))
    revoke(w, a, b)
    r = pick(w, a, x)
    pass_on(w, a, c)
    assert answer(w, c, 2, r)
    vote = [i for i in bits(c.S & w.kinds["promise"]) if w.ops[i].ask == r]
    grant(w, a, 1); pass_on(w, a, b, c)
    pass_on(w, b, c)            # c has promised r: the old cut waits here
    assert c.S & old and (off or not c.view()[2])
    a.S |= 1 << vote[0] | w.ops[vote[0]].L
    assert decide(w, a, 0, r)
    pass_on(w, a, c, b)
    assert text(w, c, x); check(w, c)
    pass_on(w, c, a, b); pass_on(w, b, a, c)
    return w, a

if __name__ == "__main__":
    for play, rule in ((base, "sign-base"), (duty, "duty"), (strict, "strict"), (removed, "removed"), (later, "revoked-in-ask"),
                       (new_key, "grant-names"), (after_cut, "grant-names"), (late_cut, "removed")):
        play([])  # raises if anything is wrong
        try:
            play([rule])
            sys.exit(f"{play.__name__} without {rule}: nothing noticed")
        except Fail as e:
            print(play.__name__, "without", rule, ":", e)
