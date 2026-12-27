"""Fifth suite: the steps of one move (Theorem 10), and what is not proved.

Run with gtimeout 55s python3 -B moves.py. `Sequence` keeps the prepare state
of walker.rs for each primary op and refuses what the walker refuses. Deletes
hide any set of characters visible at their parents, a superset of real ones.
`Metered` illustrates a remark of section 7 of the record. It is no model of a
kernel that rebuilds: it keeps one walker, takes the stored covers as given
and free, and pays for links after it has followed them.
"""
import random
from collections import Counter
from math import log

import histories as H
import literal as L
from literal import Broken, need


def random_text(rng, n):
    """(events, targets of each delete), with reverts of reverts and deletes."""
    h = H.random_history(rng, n)
    ev = [list(e) for e in L.plain(h)]
    hides = {}
    for v, e in enumerate(ev):
        if e[1] == "I" and v and rng.random() < 0.4:
            past = L.closure(ev, e[2])
            _, _, times = L.definition(ev, past)
            gone = {c for d in past if ev[d][1] == "D" and not times[d] for c in hides[d]}
            seen = sorted(c for c in past if ev[c][1] == "I" and not times[c] and c not in gone)
            if seen:
                e[1] = "D"
                hides[v] = rng.sample(seen, rng.randint(1, min(4, len(seen))))
        elif e[1] == "D":
            hides[v] = [0]
    return [tuple(e) for e in ev], hides


class Sequence:
    """`ins`, `undone` and `dels` of each character, as walker.rs keeps them."""

    def __init__(self, ev, hides):
        self.ev, self.hides = ev, hides
        self.here, self.hidden, self.dels = set(), set(), Counter()
        self.updates = 0  # character ranges visited for deletes

    def weigh(self, d, by):
        for c in self.hides[d]:
            need(c in self.here, "sequence: delete of an absent character")
            self.dels[c] += by
            self.updates += 1

    def flip(self, o, undone):
        need(o in self.here, "sequence: flip of an absent op")
        need((o in self.hidden) != undone, "sequence: flip without a change")
        (self.hidden.add if undone else self.hidden.discard)(o)
        if self.ev[o][1] == "D":
            self.weigh(o, -1 if undone else 1)

    def shift(self, o, forward):
        need(o not in self.hidden, "sequence: shift of an undone op")
        need((o in self.here) != forward, "sequence: shift without a change")
        if self.ev[o][1] == "D":
            self.weigh(o, 1 if forward else -1)
        else:
            need(not self.dels[o], "sequence: shift of a deleted character")
        (self.here.add if forward else self.here.discard)(o)

    def check(self, version):
        """(I2) of walker.rs, from the definition."""
        _, _, times = L.definition(self.ev, version)
        primary = {o for o in version if self.ev[o][1] in "ID"}
        need(self.here == primary, "sequence: present ops")
        need(self.hidden == {o for o in primary if times[o]}, "sequence: undone ops")
        count = Counter(c for d in primary if self.ev[d][1] == "D" and not times[d]
                        for c in self.hides[d])
        need(+self.dels == count, "sequence: deletes of each character")


def travel(seq, here, there, was, now, order="show, shift, hide"):
    """One move of the prepare version with bits from the sweep (Theorem 10)."""
    ev = seq.ev
    primary = lambda s: [o for o in sorted(s) if ev[o][1] in "ID"]

    def show():
        for o in was - now:
            seq.flip(o, False)

    def shift():
        for o in reversed(primary(here - there)):
            seq.shift(o, False)
        for o in primary(there - here):
            seq.shift(o, True)

    def hide():
        for o in now - was:
            seq.flip(o, True)

    for step in order.split(", "):
        {"show": show, "shift": shift, "hide": hide}[step]()


def bits_only(ev, hides, order="show, shift, hide"):
    """A whole load by sweeps: one walker, a prepare and an effect version."""
    seq, eff = Sequence(ev, hides), Sequence(ev, hides)
    here = set()
    for v, (_, kind, parents, _, _) in enumerate(ev):
        past = L.closure(ev, parents)
        there = past | {v} if kind in "UR" else past
        travel(seq, here, there, set(seq.hidden), L.sweep(ev, sorted(there))[1], order)
        seq.check(there)
        everything = set(range(v+1))
        if kind in "UR":
            travel(eff, everything, everything, set(eff.hidden), L.sweep(ev, range(v+1))[1], order)
        else:
            for s in (seq, eff):
                s.shift(v, True)
        eff.check(everything)
        here = past | {v}


# ------------------------------------------------------ counts, then the sweep

class Stop(Exception):
    pass


class Metered:
    """Cascades on counts while they are cheap, sweeps from then on.

    The meter runs over the whole load. Each event first adds the price of the
    sweeps it would take, then the cascades pay by the entry and by the link.
    When they would pay more than was allowed, the load stops inside a cascade,
    drops the counts, reads the bits of the version the sequence stands at by
    one more sweep, and goes on by sweeps.
    """

    def __init__(self, ev, hides, limit=64, stop_at=None, meter="load", recover="sweep"):
        self.ev, self.stop_at, self.meter, self.recover = ev, stop_at, meter, recover
        self.kept = L.Text(ev, limit)
        self.seq, self.eff = Sequence(ev, hides), Sequence(ev, hides)
        self.pc, self.ec = Counter(), Counter()
        self.spent = self.swept = self.base = self.allowed = self.price = 0
        self.at, self.counting = set(), True
        for v in range(len(ev)):
            self.apply(v)
        self.seq.check(self.at)
        self.eff.check(set(range(len(ev))))

    def pay(self, units):
        self.spent += units
        over = self.spent > self.stop_at if self.stop_at is not None else (
            self.spent - self.base > (self.price if self.meter == "cascade" else self.allowed))
        if over:
            self.spent -= units  # not done
            raise Stop

    def listed(self, c):
        if self.ev[c][1] == "R":
            return self.ev[c][4]
        before = self.kept.n["visits"]
        cover = self.kept.stored(c)
        self.pay(self.kept.n["visits"] - before)
        return cover

    def cascade(self, c, on, counts):
        if self.meter == "cascade":
            self.base = self.spent
        work, before, touched = [c], {c: not on}, {}
        while work:
            t = max(work)
            work.remove(t)
            now = on if t == c else counts[t] == 0
            if now == before[t]:
                continue
            for o in self.listed(t):
                self.pay(1)
                old = counts[o]
                counts[o] += 1 if now else -1
                if self.ev[t][1] == "U":
                    touched.setdefault(o, old > 0)
                elif o not in before:
                    before[o] = old == 0
                    work.append(o)
        return [(o, counts[o] > 0) for o, was in touched.items() if (counts[o] > 0) != was]

    def sweep(self, version):
        _, undone, units = L.sweep(self.ev, sorted(version))
        self.swept += units
        return undone

    def apply(self, v):
        ev, kind = self.ev, self.ev[v][1]
        control = kind in "UR"
        past = L.closure(ev, ev[v][2])
        there, before = past | {v} if control else past, set(range(v))
        moving = any(ev[c][1] in "UR" for c in self.at ^ there)
        links, listed = (sum(len(e[i]) for e in ev[:v+1]) for i in (2, 4))
        keys = len({e[3] for e in ev[:v+1] if e[1] == "U"})
        self.price = v+1 + listed + keys + (v+1 + links)*-(-keys//64)
        self.allowed += self.price*(moving + control)  # one sweep for each version
        if self.counting:
            try:
                self.count(v, past, control)
            except Stop:
                self.counting = False
                self.resume(v, there, before)
        else:
            self.travel(there, set(self.seq.hidden), moving)
            if control:
                self.effect(before | {v}, set(self.eff.hidden))
        self.at = past | {v}
        if not control:
            self.seq.shift(v, True)
            self.eff.shift(v, True)

    def count(self, v, past, control):
        """The kernel's way: shift by shift, then the event in both versions."""
        self.effected = False
        for o in sorted(self.at - past, reverse=True):
            self.step(o, False)
        for o in sorted(past - self.at):
            self.step(o, True)
        if control:
            for o, undone in self.cascade(v, True, self.ec):
                self.eff.flip(o, undone)
            self.effected = True
            for o, undone in self.cascade(v, True, self.pc):
                self.seq.flip(o, undone)

    def resume(self, v, there, before):
        """After a stop. Flips follow a whole cascade, so each sequence stands at
        a version, whatever the counts say. One sweep of it gives its bits."""
        if self.recover == "sweep":
            known = self.sweep(self.at)
            need(known == self.seq.hidden, "stop: the sequence stands at a version")
        else:
            known = {o for o in self.at if self.ev[o][1] in "ID" and self.pc[o]}
        self.travel(there, known, True)
        if v in there and not self.effected:
            self.effect(before | {v}, self.sweep(before))

    def travel(self, there, known, sweeping):
        travel(self.seq, self.at, there, known, self.sweep(there) if sweeping else known)

    def effect(self, version, known):
        travel(self.eff, version, version, known, self.sweep(version))

    def step(self, o, forward):
        """walker.rs `shift`: the sequence follows once a cascade is complete."""
        if self.ev[o][1] in "UR":
            for p, undone in self.cascade(o, forward, self.pc):
                self.seq.flip(p, undone)
        else:
            self.seq.shift(o, forward)
        (self.at.add if forward else self.at.discard)(o)


def crossings(k):
    """k ops, k sibling undos, a join, then k turns between it and a lone root."""
    h = H.History()
    lone = h.put()
    p = ()
    for _ in range(k):
        p = (h.put(parents=p, key=0),)
    us = [h.put("U", p, 0) for _ in range(k)]
    tips = [h.put(parents=us), lone]
    for i in range(2*k):
        tips[i % 2] = h.put(parents=[tips[i % 2]])
    return L.plain(h)


def meters(meter="load"):
    for k in (6, 12, 24):
        ev = crossings(k)
        x = Metered(ev, {}, meter=meter)
        sweeps = Metered(ev, {}, stop_at=0).swept
        need(x.spent <= x.allowed, "meter: cascades cost at most the sweeps")
        need(x.spent + x.swept <= x.allowed + 4*x.price, "meter: the whole load")
        yield k, L.Text(ev).n["entries"], x.spent + x.swept, sweeps


# -------------------------------------------------------------- delete ranges

def deletes(m, turns, rounds=0):
    """A lone root, m inserts, m sibling deletes, their join, then turns.

    One range for each insert, since a record never spans two ops. A round
    joins both tips and puts an insert after the first one of the line, which
    makes today's kernel replay everything.
    """
    h, hides = H.History(), {}
    lone, p, line, dels = h.put(), (), [], []
    for _ in range(m):
        p = (h.put(parents=p),)
        line.append(p[0])
    for i in range(m):
        dels.append(h.put("D", p, 10**6 + i))
        hides[dels[-1]] = line
    tips = [h.put(parents=dels), lone]
    for i in range(turns):
        tips[i % 2] = h.put(parents=[tips[i % 2]])
    for _ in range(rounds):
        tips = [h.put(parents=tips), h.put(parents=[line[0]])]
    return L.plain(h), hides


def flapping(m):
    """One delete of m inserts, m pairs of its undo and the revert, m turns.

    From the second review. Each turn costs the cascade 3m entries, and it
    flips the delete 2m times.
    """
    h, hides = H.History(), {}
    lone, p, line = h.put(), (), []
    for _ in range(m):
        p = (h.put(parents=p),)
        line.append(p[0])
    tip = h.put("D", p, 0)
    hides[tip] = line
    for _ in range(m):
        undo = h.put("U", [tip], 0)
        tip = h.put("R", [undo], targets=[undo])
    tips = [h.put(parents=[tip]), lone]
    for i in range(m):
        tips[i % 2] = h.put(parents=[tips[i % 2]])
    return L.plain(h), hides


def visits(ev, hides, cascades):
    """Ranges of deletes visited in the prepare version."""
    x = Metered(ev, hides, stop_at=None if cascades else 0)
    need(x.counting or not cascades, "meter: the cascades stay within the allowance")
    ranges = sum(map(len, hides.values()))
    # At most twice for each move, and once when the delete itself arrives.
    need(x.seq.updates <= (2*len(ev) + 1)*ranges, "ranges: two visits for each move")
    return x.seq.updates


def slope(rows):
    (a, x), (b, y) = rows[-2:]
    return log(y/x)/log(b/a)


def controls():
    ev = L.plain(simple())
    rng = random.Random(3)
    samples = [random_text(rng, 16) for _ in range(40)]

    def half(recover):
        for history, hides in samples:
            total = Metered(history, hides, limit=2).spent
            for stop in range(total):
                Metered(history, hides, limit=2, stop_at=stop, recover=recover)

    table = [
        ("every shift comes before the flips", "sequence: shift of an undone op",
         lambda: bits_only(ev, {}), lambda: bits_only(ev, {}, "shift, show, hide")),
        ("every flip comes before the shifts", "sequence: flip of an absent op",
         lambda: bits_only(ev, {}), lambda: bits_only(ev, {}, "show, hide, shift")),
        ("the meter starts again with each cascade", "meter: cascades cost at most the sweeps",
         lambda: list(meters()), lambda: list(meters("cascade"))),
        ("after a stop the bits are read off the counts", None,
         lambda: half("sweep"), lambda: half("counts")),
        ("the bound on ranges is claimed for cascades too", "ranges: two visits for each move",
         lambda: visits(*flapping(32), False), lambda: visits(*flapping(32), True)),
    ]
    for name, check, sound, broken in table:
        sound()
        try:
            broken()
        except Broken as error:
            need(str(error) == check or check is None and str(error).startswith("sequence: "),
                 f"control {name}: {error}")
            check = str(error)
        else:
            raise SystemExit(f"control not caught: {name}")
        sound()
        print(f"control caught: {name} -> {check}")


def simple():
    """x, its undo, then a move to a lone root and back."""
    h = H.History()
    x = h.put(key=0)
    u = h.put("U", [x], 0)
    lone = h.put()
    h.put(parents=[lone])
    h.put(parents=[u])
    return h


if __name__ == "__main__":
    rng = random.Random(10)
    stops = 0
    for _ in range(150):
        history, targets = random_text(rng, rng.randrange(8, 24))
        bits_only(history, targets)
        for limit in (0, 64):
            whole = Metered(history, targets, limit)
            for stop in rng.sample(range(whole.spent+1), min(6, whole.spent+1)):
                Metered(history, targets, limit, stop_at=stop)
                stops += 1
    print(f"150 histories by sweeps, {stops} loads stopped inside a cascade: every state right")
    for k, today, metered, sweeps in meters():
        print(f"k={k}: entries today {today}, metered load {metered}, sweeps alone {sweeps}")
    rows = [(m, visits(*flapping(m), False)) for m in (8, 16, 32)]
    print("one delete undone and back, sweeps:", *(f"m={m}: {a};" for m, a in rows), f"last slope {slope(rows):.2f}")
    rows = []
    for m in (8, 16, 32):
        x = Metered(*flapping(m))
        need(x.counting, "meter: the cascades stay within the allowance")
        rows.append((m, x.seq.updates))
    print("the same, metered cascades:", *(f"m={m}: {a};" for m, a in rows), f"last slope {slope(rows):.2f}")
    rows = [(m, m*L.Text(deletes(m, m, m)[0]).n["deletes_moved"]) for m in (8, 16, 32)]
    need(all(visits >= m**4 for m, visits in rows), "ranges: today, with rounds")
    print("sibling deletes, today with rounds:", *(f"m={m}: {a};" for m, a in rows), f"last slope {slope(rows):.2f}")
    controls()
    print("OK")
