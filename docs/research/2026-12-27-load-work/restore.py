"""Fourth suite: today's whole undo state from the stored graph alone.

Run with gtimeout 55s python3 -B restore.py. `judge` keeps the structural
errors of docs/work/2-p2c.md. `restore` then finds every stored cover, count
and `low` with one backward pass per 64 undos, and asks the index nothing.
Both are compared with literal.py, which follows the kernels.
"""
import random

import histories as H
import literal as L
from literal import Broken, need
from verify import cases


class Columns:
    """64 counters that take one word at a time, by carry-save adders."""

    def __init__(self):
        self.level, self.words, self.adders = [], 0, 0

    def add(self, word):
        self.words += 1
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
        need(self.adders <= self.words, "columns: one adder for each word")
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


def restore(ev, text, limit, defect=None):
    """Stored covers, counts and `low`, and the units spent.

    A unit is an event, a parent link, a listed target, a word read or an adder.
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
    order = (lambda o: o) if text else (lambda o: (lamport[o], ev[o][0]))
    ops, low, kept = {}, [None]*n, {}
    for v in sorted((v for v in range(n) if ev[v][1] in "ID"), key=order):
        ops.setdefault(ev[v][3], []).append(v)
        low[v] = v if ev[v][1] == "I" else 0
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
        for j, u in enumerate(batch):
            word[u] = 1 << j
        for v in range(batch[-1], start-1, -1):
            units += 1 + len(ev[v][2])
            for p in ev[v][2]:
                if p >= start:
                    word[p] |= word[v]
        size, first, last, least, short = Columns(), {}, {}, {}, 0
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
            seen = 0
            for o in sorted(ops[key], key=low.__getitem__) if text else ():
                w = word.get(o, 0) & mask
                least.update(dict.fromkeys(bits(w & ~seen), low[o]))
                seen |= w
            units += (3 if text else 2)*len(ops[key])
        units += size.adders
        length = [size.read(j) for j in range(len(batch))]
        lists = {j: [] for j, c in enumerate(length) if c <= limit}
        short = sum(1 << j for j in lists)
        for key, mask in masks.items() if short else ():
            for o in ops[key]:
                units += 1
                for j in bits(word.get(o, 0) & mask & short):
                    lists[j].append(o)
        for j, u in enumerate(batch):
            if j in lists:
                kept[u] = ("list", lists[j])
            elif text:
                kept[u] = ("ends", first[j], last[j], length[j])
            else:
                kept[u] = ("count", last[j], length[j], lamport[first[j]])
            low[u] = least.get(j)
    if text:
        for v in range(n):
            if ev[v][1] == "R":
                low[v] = min(low[t] for t in ev[v][4])
                units += len(ev[v][4])
    return kept, counts, low, units, asked


def bits(word):
    while word:
        yield (word & -word).bit_length() - 1
        word &= word - 1


def sizes(ev):
    n, links = len(ev), sum(len(e[2]) for e in ev)
    undos = sum(e[1] == "U" for e in ev)
    return n, links, sum(len(e[4]) for e in ev), undos


def same(ev, limits=(None, 0, 3), defect=None):
    for limit in limits:
        t = L.Tree(ev, 8 if limit is None else limit)
        kept, counts, _, units, asked = restore(ev, False, 8 if limit is None else limit, defect)
        primary = [v for v, e in enumerate(ev) if e[1] in "ID"]
        need(kept == t.kept, "restore: stored covers")
        need([counts[o] for o in primary] == [t.times[o] for o in primary], "restore: undone_by")
        x = L.Text(ev, 64 if limit is None else limit)
        kept, counts, low, more, _ = restore(ev, True, max(64 if limit is None else limit, 2), defect)
        need(kept == x.kept, "restore: stored covers")
        need(counts == x.e_count, "restore: effect counts")
        need(low == x.low, "restore: low")
        n, links, listed, undos = sizes(ev)
        need(max(units, more) <= n + 2*listed + (6*n + links)*-(-undos//64), "bound: restore")
        need(asked == listed, "bound: one question for each target")


def line(n, every, size=8):
    """Typing in intents of `size` ops. Every `every`-th intent is undone at once."""
    h, p, key = H.History(), (), 0
    while len(h) < n:
        for _ in range(size):
            p = (h.put(parents=p, key=key),)
        if key % every == 0:
            p = (h.put("U", p, key),)
        key += 1
    return L.plain(h)


def growth():
    print("units of restore, tree, against questions of today's load:")
    for name, ev in (("line, one undo in 4 intents", line(20_000, 4)),
                     ("line, one undo in 40 intents", line(20_000, 40)),
                     ("fork, 2000 by 2000", L.plain(H.line(2000, 2000, True)))):
        n, links, _, undos = sizes(ev)
        units = restore(ev, False, 8)[3]
        ops = {}
        for e in ev:
            if e[1] in "ID":
                ops[e[3]] = ops.get(e[3], 0) + 1
        asked = sum(ops[e[3]] for e in ev if e[1] == "U")
        print(f"  {name}: n+E {n+links}, undos {undos}, units {units}, pairs {asked}")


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
        restore(ev, False, 8, defect)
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
    print(f"{loads} loads: stored covers, counts and low as the kernels keep them")
    growth()
    controls()
    print("OK")
