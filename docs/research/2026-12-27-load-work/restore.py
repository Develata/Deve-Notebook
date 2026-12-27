"""Fourth suite: the whole undo state of a tree from its stored graph alone.

Run with gtimeout 55s python3 -B restore.py. `judge` keeps the structural
errors of docs/work/2-p2c.md. `restore` then finds every stored cover and
count with one backward pass per 64 undos, and asks the index nothing. Both
are compared with the tree of literal.py, which follows the kernel. A text
also needs `low` of its deletes, which only placing them gives: not here.
"""
import random
from math import log2

import histories as H
import literal as L
from literal import Broken, need
from verify import cases


class Columns:
    """64 counters that take one word at a time, by carry-save adders."""

    def __init__(self):
        self.level, self.adders, self.reads = [], 0, 0

    def add(self, word):
        at = 0
        while True:
            if at == len(self.level):
                self.level.append([])
            held = self.level[at]
            held.append(word)
            if len(held) < 3:
                return
            a, b, c = held
            self.adders += 1
            self.level[at] = [a ^ b ^ c]
            word, at = a & b | b & c | a & c, at + 1

    def read(self, column):
        self.reads += sum(map(len, self.level))
        return sum((word >> column & 1) << at for at, held in enumerate(self.level) for word in held)


def judge(ev, defect=None):
    """The structural errors a load keeps. One question for each target."""
    lamport, ids, asked = [], set(), 0
    for v, (oid, kind, parents, key, targets) in enumerate(ev):
        need(oid not in ids, "load: duplicate event")
        need(all(0 <= p < v for p in parents), "load: missing parent")
        ids.add(oid)
        lamport.append(1 + max((lamport[p] for p in parents), default=0))
        if kind == "R":
            names = [ev[t][0] for t in targets if t < v]
            need(targets and len(names) == len(targets), "revert: target not applied")
            need(names == sorted(set(names)), "revert: targets not ascending")
            need(all(ev[t][1] in "UR" for t in targets), "revert: target not a control op")
            for t in targets:
                need(lamport[t] < lamport[v], "revert: target not older")
                asked += 1
                if defect != "no question":
                    need(t in L.closure(ev, parents), "revert: target outside past")
    return lamport, asked


def restore(ev, limit, defect=None):
    """Stored covers and counts of a tree, and the units spent.

    A unit is an event, a parent link, a listed target, a word cleared or
    read, or an adder. Not counted: sorting, map lookups, the stored lists.
    """
    lamport, asked = judge(ev, defect)
    n, units = len(ev), len(ev)
    counts, effective = [0]*n, [False]*n
    for v in reversed(range(n)):  # listers first
        if ev[v][1] in "UR":
            effective[v] = counts[v] == 0
            if ev[v][1] == "R":
                units += len(ev[v][4])
                for t in ev[v][4] if effective[v] else ():
                    if defect != "one key" or ev[t][3] == ev[ev[v][4][0]][3]:
                        counts[t] += 1
    ops, kept = {}, {}
    for v in sorted((v for v in range(n) if ev[v][1] in "ID"), key=lambda o: (lamport[o], ev[o][0])):
        ops.setdefault(ev[v][3], []).append(v)
    undos = [v for v in range(n) if ev[v][1] == "U"]
    for at in range(0, len(undos), 64):
        batch = undos[at:at+64]
        need(all(ev[u][3] in ops for u in batch), "undo: empty cover")
        masks, live = {}, 0
        for j, u in enumerate(batch):
            masks[ev[u][3]] = masks.get(ev[u][3], 0) | 1 << j
            live |= effective[u] << j
        start = min(min(ops[key]) for key in masks)  # the window
        if defect == "short window":
            start += 1
        word = dict.fromkeys(range(start, batch[-1]+1), 0)
        units += len(word)
        for j, u in enumerate(batch):
            word[u] = 1 << j
        for v in range(batch[-1], start-1, -1):
            units += 1 + len(ev[v][2])
            for p in ev[v][2]:
                if p >= start:
                    word[p] |= word[v]
        size, first, last = Columns(), {}, {}
        for key, mask in masks.items():
            seen = 0
            for o in reversed(ops[key]):
                w = word.get(o, 0) & mask
                size.add(w)
                counts[o] += (w & live).bit_count() if defect != "bit for count" else w & live != 0
                last.update(dict.fromkeys(bits(w & ~seen), o))
                seen |= w
            need(seen == mask, "undo: empty cover")
            seen = 0
            for o in ops[key]:
                w = word.get(o, 0) & mask
                first.update(dict.fromkeys(bits(w & ~seen), o))
                seen |= w
            units += 2*len(ops[key])
        length = [size.read(j) for j in range(len(batch))]
        units += size.adders + size.reads
        lists = {j: [] for j, c in enumerate(length) if c <= limit}
        short = sum(1 << j for j in lists)
        for key, mask in masks.items() if short else ():
            for o in ops[key]:
                units += 1
                for j in bits(word.get(o, 0) & mask & short):
                    lists[j].append(o)
        for j, u in enumerate(batch):
            kept[u] = ("list", lists[j]) if j in lists else ("count", last[j], length[j], lamport[first[j]])
    return kept, counts, units, asked


def bits(word):
    while word:
        yield (word & -word).bit_length() - 1
        word &= word - 1


def same(ev, limits=(8, 0, 3), defect=None):
    n, links = len(ev), sum(len(e[2]) for e in ev)
    listed, undos = sum(len(e[4]) for e in ev), sum(e[1] == "U" for e in ev)
    for limit in limits:
        t = L.Tree(ev, limit)
        kept, counts, units, asked = restore(ev, limit, defect)
        primary = [v for v, e in enumerate(ev) if e[1] in "ID"]
        need(kept == t.kept, "restore: stored covers")
        need([counts[o] for o in primary] == [t.times[o] for o in primary], "restore: undone_by")
        need(asked == listed, "bound: one question for each target")
        # The order of Theorem 12 with a constant that has no other meaning.
        order = (n + links)*-(-undos//64) + n + listed + undos*log2(2*n)
        need(units <= 6*order, "bound: order of restore")


def crossover():
    """Neither the pass nor today's questions is always the cheaper one."""
    def keys(m):
        h, p = H.History(), ()
        for kind in "IU":
            for i in range(m):
                p = (h.put(kind, p, i),)
        return h

    for name, shape in (("fork, one intent", lambda m: H.line(m, m, True)),
                        ("line, one intent", lambda m: H.line(m, m, False)),
                        ("line, m intents", keys)):
        rows = []
        for m in (64, 128, 256):
            ev = L.plain(shape(m))
            rows.append((m, L.Tree(ev, 8).n["questions"], restore(ev, 8)[2]))
        print(f"{name}, m ops and m undos:", *(f"m={m}: {q} questions, {u} units;" for m, q, u in rows))


# Histories that no ledger admits. Each must stay an error.

def concurrent_target():
    h = H.History()
    a = h.put(key=0)
    u = h.put("U", [a], 0)
    b = h.put()
    c = h.put(parents=[b])
    h.put("R", [c], targets=[u])
    return L.plain(h)


def nothing_undone():
    h = H.History()
    h.put(key=0)
    b = h.put()
    h.put("U", [b], 0)
    return L.plain(h)


def primary_target():
    h = H.History()
    a = h.put(key=0)
    h.put("R", [a], targets=[a])
    return L.plain(h)


def twice_undone():
    """Two undos of x, one reverted. A bit cannot tell one from two."""
    h = H.History()
    a = h.put(key=0)
    h.put("U", [a], 0)
    h.put("U", [a], 0)
    return L.plain(h)


def two_keys():
    """One Revert cancels undos of two intents, and a later one brings them back."""
    h = H.History()
    a = h.put(key=0)
    b = h.put(parents=[a], key=1)
    u = h.put("U", [b], 0)
    v = h.put("U", [u], 1)
    r = h.put("R", [v], targets=[u, v])
    yield L.plain(h)
    h.put("R", [r], targets=[r])
    yield L.plain(h)


def refused(check, ev, defect=None):
    try:
        restore(ev, 8, defect)
    except Broken as error:
        need(str(error) == check, f"wrong error: {error}")
    else:
        raise Broken("structure: " + check)


def controls():
    table = [
        ("the pass alone takes a Revert of a concurrent undo", "structure: revert: target outside past",
         lambda d: refused("revert: target outside past", concurrent_target(), d), "no question"),
        ("a bit is taken for the count of undos", "restore: undone_by",
         lambda d: same(twice_undone(), defect=d), "bit for count"),
        ("a Revert acts on the undos of one key only", "restore: undone_by",
         lambda d: [same(ev, defect=d) for ev in two_keys()], "one key"),
        ("the window starts one op late", "restore: stored covers",
         lambda d: same(L.plain(H.line(5, 3, False)), defect=d), "short window"),
    ]
    refused("undo: empty cover", nothing_undone())
    refused("revert: target not a control op", primary_target())
    for name, check, run, defect in table:
        run(None)
        try:
            run(defect)
        except Broken as error:
            need(str(error) == check, f"control {name}: {error}")
        else:
            raise SystemExit(f"control not caught: {name}")
        run(None)
        print(f"control caught: {name} -> {check}")


if __name__ == "__main__":
    rng, loads = random.Random(114), 0
    for history in cases(rng):
        for delivered in (history, history.shuffled(rng), history.shuffled(rng)):
            same(L.plain(delivered))
            loads += 3
    same(L.plain(H.line(70, 130, True)))   # three words, long covers
    same(L.plain(H.nested(12, 65, 2)))
    print(f"{loads} loads: stored covers and counts as the tree keeps them")
    crossover()
    controls()
    print("OK")
