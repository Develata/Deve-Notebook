"""A second, literal model of a load. It shares no code with model.py.

Each function follows one function of crates/deve-crdt step by step and
counts as it goes: no bit masks, no cached costs, no closed form. The Rust
name stands in each docstring. Covers and effectiveness come once more from
the definition in docs/work/1b-undo.md, sections 1 and 2.

An event is a tuple (id, kind, parents, key, targets) in order of arrival.
Kinds are I, D (primary), U (undo of `key`) and R (revert of `targets`).
Parents and targets are arrival indices. As in histories.py every delete
hides a character of event 0, so its `low` is 0. Characters are not modelled.
"""
from bisect import bisect_left, bisect_right, insort
from collections import Counter
from heapq import heappop, heappush


class Broken(Exception):
    """A check of the simulator or of a rule of the kernels failed."""


def need(ok, what):
    if not ok:
        raise Broken(what)


def plain(history):
    return [(e.oid, e.kind, tuple(e.parents), e.key, tuple(e.targets)) for e in history]


# ---------------------------------------------------------------- definition

def closure(events, start):
    """replay_past: everything reached from `start` along parents."""
    seen, stack = set(), list(start)
    while stack:
        v = stack.pop()
        if v not in seen:
            seen.add(v)
            stack.extend(events[v][2])
    return seen


def sweep(events, inside, defect=None):
    """Candidate, not a function of the kernels: who is undone, without covers.

    `inside` is a version in ascending order. Effective controls first, listers
    before targets. Then one pass per 64 keys of effective undos, children
    before parents: a mark on v says that an effective undo of that key has v
    in its past. Returns both sets and the units spent: one for each event of
    the first scan, target and key, and in each pass for each event and link.
    The key of an op or undo is a number at hand, and so is each target list.
    """
    effective, off, undone, units = set(), set(), set(), len(inside)
    for v in reversed(inside):
        if events[v][1] in "UR" and v not in off:
            effective.add(v)
            if events[v][1] == "R":
                off.update(events[v][4])
                units += len(events[v][4])
    undos = [v for v in inside if events[v][1] == "U"
             and (v in effective or defect == "every undo counts")]
    keys = list(dict.fromkeys(events[u][3] for u in undos))
    undos = set(undos)
    units += len(keys)
    for at in range(0, len(keys), 64):
        bit = {key: 1 << j for j, key in enumerate(keys[at:at+64])}
        mark = dict.fromkeys(inside, 0)
        for v in reversed(inside):
            _, kind, parents, key, _ = events[v]
            mine = bit.get(key, 0)
            if kind in "ID" and mark[v] & mine:
                undone.add(v)
            if v in undos:
                mark[v] |= mine
            for p in parents[:1] if defect == "first parent only" else parents:
                mark[p] |= mark[v]
            units += 1 + len(parents)
    return effective, undone, units


def definition(events, version=None):
    """Covers, effective controls and how many effective undos cover each op."""
    inside = set(range(len(events))) if version is None else version
    covers, listers = {}, {v: [] for v in inside}
    for u in inside:
        _, kind, parents, key, targets = events[u]
        if kind == "U":
            covers[u] = {o for o in closure(events, parents)
                         if events[o][1] in "ID" and events[o][3] == key}
        elif kind == "R":
            for t in targets:
                listers[t].append(u)
    effective, times = {}, Counter()
    for c in sorted((v for v in inside if events[v][1] in "UR"), reverse=True):
        effective[c] = not any(effective[r] for r in listers[c])
        if effective[c] and c in covers:
            times.update(covers[c])
    return covers, effective, times


# ---------------------------------------------------------------------- tree

class Tree:
    """TreeLoad: `record` for each event, then `settle`."""

    def __init__(self, events, limit=8, defect=None):
        self.ev, self.limit, self.defect = events, limit, defect
        self.n = Counter()
        self.lamport, self.moves, self.newest, self.kept = [], {}, {}, {}
        self.listed_by = [[] for _ in events]
        for v, (oid, kind, parents, key, targets) in enumerate(events):
            self.lamport.append(1 + max((self.lamport[p] for p in parents), default=0))
            if kind in "ID":
                at = self.moves.setdefault(key, [])
                spot = bisect_left(at, self.ts(v), key=self.ts)
                at.insert(spot, v)
            elif kind == "U":
                self.undo(v, key)
            else:
                for t in targets:  # check_revert, then record_revert
                    self.ask(v, t)
                for t in targets:
                    ids = self.listed_by[t]
                    spot = bisect_left(ids, oid, key=lambda r: events[r][0])
                    self.n["lister_shifts"] += len(ids) - spot
                    ids.insert(spot, v)
        self.settle()

    def ts(self, v):
        return self.lamport[v], self.ev[v][0]

    def ask(self, v, candidate):
        self.n["questions"] += 1
        return candidate in closure(self.ev, self.ev[v][2])

    def undo(self, v, key):
        """ask_cover, keep and record_undo."""
        moves = self.moves.get(key, [])
        taken, listed = 0, []
        last = self.newest.get(key)
        if last is not None and (last in self.ev[v][2] or self.ask(v, last)):
            form = self.kept[last]
            if form[0] == "list":
                listed = list(form[1])
            else:
                taken = form[2] if self.complete(key, form) else 0
        asked = []
        for o in moves[taken:]:
            if listed and listed[0] == o:
                listed.pop(0)
            elif not self.ask(v, o):
                continue
            asked.append(o)
        found = moves[:taken] + asked
        need(found, "tree cover: empty")
        need(set(found) == {o for o in closure(self.ev, self.ev[v][2])
                            if self.ev[o][1] in "ID" and self.ev[o][3] == key},
             "tree cover: not the definition")
        if len(found) <= self.limit:
            self.kept[v] = ("list", found)
        else:
            self.kept[v] = ("count", found[-1], len(found), self.lamport[found[0]])
        if last is None or self.ts(last) < self.ts(v):
            self.newest[key] = v

    def complete(self, key, form):
        _, newest, size, _ = form
        moves = self.moves[key]
        return size <= len(moves) and moves[size-1] == newest

    def covered(self, u):
        """covered_exactly, for a cover that is no complete prefix."""
        form = self.kept[u]
        if form[0] == "list":
            return form[1]
        _, newest, size, low = form
        found, stack = set(), list(self.ev[u][2])
        while stack:  # past_from
            p = stack.pop()
            self.n["visits"] += 1
            if self.lamport[p] >= low and p not in found:
                found.add(p)
                if self.lamport[p] > low:
                    stack.extend(self.ev[p][2])
        moves = self.moves[self.ev[u][3]]
        upto = moves[:bisect_right(moves, self.ts(newest), key=self.ts)]
        self.n["filtered"] += len(upto)
        cover = [o for o in upto if o in found]
        need(self.defect == "hole" or len(cover) == size, "tree cover: length of a stored cover")
        return cover

    def settle(self):
        effective, times, ends = {}, Counter(), {}
        controls = [v for v, e in enumerate(self.ev) if e[1] in "UR"]
        for c in sorted(controls, key=self.ts, reverse=True):
            effective[c] = True
            for r in self.listed_by[c]:
                self.n["lister_reads"] += 1
                if effective[r]:
                    effective[c] = False
                    break
            if not effective[c] or self.ev[c][1] == "R":
                continue
            key, form = self.ev[c][3], self.kept[c]
            if form[0] == "count" and (self.defect == "hole" or self.complete(key, form)):
                ends.setdefault(key, [0]*len(self.moves[key]))[form[2]-1] += 1
            else:
                times.update(self.covered(c))
        for key, end in ends.items():
            running = 0
            for at in range(len(end)-1, -1, -1):
                running += end[at]
                self.n["swept"] += 1
                if running:
                    times[self.moves[key][at]] += running
        _, want, undone = definition(self.ev)
        need(effective == want, "tree settle: effective")
        need(+times == undone, "tree settle: undone_by")
        self.effective, self.times = effective, times


# ---------------------------------------------------------------------- text

class Walker:
    def __init__(self, base):
        self.base, self.prepare, self.pc = base, [], []


class Text:
    """EgWalkerText::apply_admitted, one event after the other."""

    def __init__(self, events, limit=64, once=False, audit=False, defect=None, keep=False):
        # keep: candidate. Once more events were replayed than have arrived,
        # rebuild from the empty version one last time and never clear again.
        self.ev, self.limit, self.once = events, limit, once
        self.keep, self.held = keep, False
        self.audit, self.defect = audit, defect
        self.n = Counter()
        self.trace = []  # cumulative (visits, entries) after each event
        self.kept, self.prev, self.newest_op, self.newest_undo = {}, {}, {}, {}
        self.low, self.e_count, self.frontier = [], [], []
        self.critical = [(0, [])]
        self.walker = self.retained = None
        for v in range(len(events)):
            self.apply(v)
            self.trace.append((self.n["visits"], self.n["entries"]))
        _, effective, times = definition(events)
        need(all((self.e_count[c] == 0) == on for c, on in effective.items()),
             "text: effective")
        need({o: k for o, k in enumerate(self.e_count) if k and events[o][1] in "ID"} == times,
             "text: undone counts")

    # -- cover.rs

    def chain(self, v):
        while v is not None:
            yield v
            v = self.prev[v]

    def complete(self, newest, size):
        out = []
        for v in self.chain(newest):
            if len(out) == size:
                return None
            out.append(v)
        need(len(out) >= size, "text cover: short chain")
        return out[::-1]

    def stored(self, u):
        """Store::covered for an undo, the target list for a revert."""
        if self.ev[u][1] == "R":
            return list(self.ev[u][4])
        self.n["reads"] += 1
        form = self.kept[u]
        if form[0] == "list":
            return list(form[1])
        _, oldest, newest, size = form
        whole = self.complete(newest, size)
        if whole is not None:
            return whole
        seen, stack = set(), [p for p in self.ev[u][2] if p >= oldest]
        while stack:  # walk_closure
            p = stack.pop()
            self.n["visits"] += 1
            if p not in seen:
                seen.add(p)
                stack.extend(q for q in self.ev[p][2] if q >= oldest)
        cover = [o for o in self.chain(newest) if o >= oldest and o in seen][::-1]
        need(len(cover) == size, "text cover: length of a stored cover")
        return cover

    def ask(self, v, floor, candidate):
        """Past::contains."""
        if candidate < floor:
            return True
        self.n["questions"] += 1
        return candidate in closure(self.ev, self.ev[v][2])

    def new_cover(self, v, floor):
        """Store::cover."""
        key, known = self.ev[v][3], []
        last = self.newest_undo.get(key)
        if last is not None and (last in self.ev[v][2] or self.ask(v, floor, last)):
            form = self.kept[last]
            known = list(form[1]) if form[0] == "list" else (
                self.complete(form[2], form[3]) or [])
        cover = []
        for o in self.chain(self.newest_op.get(key)):
            self.n["scanned"] += 1
            if known and known[-1] == o:
                known.pop()
            elif not self.ask(v, floor, o):
                continue
            cover.append(o)
        need(cover, "text cover: empty")
        return cover[::-1]

    # -- control.rs

    def propagate(self, kind, listed, on, counts, base=0):
        work, before, touched = [], {}, {}

        def contribute(kind, listed, on):
            for t in listed:
                self.n["entries"] += 1
                old = counts[t-base]
                counts[t-base] = new = old + (1 if on else -1)
                need(new >= 0, "control contribute: count underflow")
                if kind == "U":
                    if (old == 0) != (new == 0):
                        touched.setdefault(t, old > 0)
                else:
                    if not self.once or t not in before:
                        heappush(work, -t)
                        self.n["heap_pushes"] += 1
                        self.n["heap_peak"] = max(self.n["heap_peak"], len(work))
                    before.setdefault(t, old == 0)

        self.n["propagations"] += 1
        contribute(kind, listed, on)
        while work:
            t = -(work.pop() if self.defect == "stack" else heappop(work))
            while work and work[0] == -t:
                heappop(work)
            now = counts[t-base] == 0
            if now != before[t]:
                contribute(self.ev[t][1], self.stored(t), now)
        return [o for o, was in touched.items() if (counts[o-base] > 0) != was]

    # -- walker.rs

    def move(self, w, to):
        """move_to: diff, then the shifts."""
        heap, opened = [], 0
        for tips, side in ((w.prepare, 1), (to, 2)):
            for p in tips:
                if p >= w.base:
                    heappush(heap, (-p, side))
                    opened += 1
        retreat, advance = [], []
        while opened:
            i, sides = -heap[0][0], 0
            while heap and heap[0][0] == -i:
                side = heappop(heap)[1]
                self.n["diff_pops"] += 1
                opened -= side != 3
                sides |= side
            if sides == 1:
                retreat.append(i)
            elif sides == 2:
                advance.append(i)
            for p in self.ev[i][2]:
                if p >= w.base:
                    heappush(heap, (-p, sides))
                    opened += sides != 3
        for i in retreat:
            self.shift(w, i, False)
        for i in reversed(advance):
            self.shift(w, i, True)
        self.n["moves"] += 1
        self.n["retreats"] += len(retreat)
        self.n["advances"] += len(advance)
        self.n["deletes_moved"] += sum(self.ev[i][1] == "D" for i in retreat + advance)
        w.prepare = list(to)

    def shift(self, w, i, forward):
        need(w.pc[i-w.base] == 0, "walker shift: moving op is not free")
        if self.ev[i][1] in "UR":
            flips = self.propagate(self.ev[i][1], self.stored(i), forward, w.pc, w.base)
            self.n["prep_flips"] += len(flips)

    def rebuild(self, at):
        if self.keep and self.n["replayed"] > len(self.e_count):
            self.held, at = True, 0
        w = Walker(self.critical[at][0])
        end = len(self.e_count)
        for i in range(w.base, end):
            self.move(w, self.ev[i][2])
            w.pc.append(0)
            if self.ev[i][1] in "UR":
                flips = self.propagate(self.ev[i][1], self.stored(i), True, w.pc, w.base)
                self.n["prep_flips"] += len(flips)
            w.prepare = [i]
        self.n["rebuilds"] += 1
        self.n["replayed"] += end - w.base
        return w

    # -- egwalker.rs

    def admissible(self, at, low):
        for p in range(at, -1, -1):
            k = self.critical[p][0]
            floor = min([low] + [self.low[c] for c in range(k, len(self.e_count))
                                 if self.ev[c][1] in "UR"])
            if floor >= k:
                self.n["bases_rejected"] += at - p
                return p
        raise Broken("text admissible base: missing empty prefix")

    def apply(self, v):
        _, kind, parents, key, targets = self.ev[v]
        # latest_critical, as stated: the largest prefix inside the past.
        at = next(p for p in range(len(self.critical)-1, -1, -1)
                  if (parents and max(parents) >= self.critical[p][0])
                  or set(self.critical[p][1]) <= set(parents))
        k = self.critical[at][0]
        control = kind in "UR"
        if kind == "U":
            listed = self.new_cover(v, k)
        elif kind == "R":
            need(all(self.ask(v, k, t) for t in targets), "text revert: target outside past")
            listed = list(targets)
        if control:
            low = min(self.low[t] for t in listed)
            ok = lambda w: w is not None and w.base <= k and w.base <= low
            if not ok(self.walker):
                if self.walker is not None and self.walker.base > low:
                    self.n["bases_rejected"] += 1
                if ok(self.retained):
                    self.walker = self.retained
                else:
                    self.walker = self.rebuild(self.admissible(at, low))
                self.retained = None
            w = self.walker
            self.move(w, parents)
            flips = self.propagate(kind, listed, True, self.e_count)
            self.n["effect_flips"] += len(flips)
            w.pc.append(0)
            flips = self.propagate(kind, listed, True, w.pc, w.base)
            self.n["prep_flips"] += len(flips)
            w.prepare = [v]
            self.n["walked"] += 1
        else:
            low = v if kind == "I" else 0
            if k == v and not self.held:
                self.n["fast"] += 1
            else:
                if self.walker is None or self.walker.base > k:
                    self.walker = self.rebuild(self.admissible(at, len(self.ev)))
                w = self.walker
                self.move(w, parents)
                w.pc.append(0)
                w.prepare = [v]
                self.n["walked"] += 1
        # Commit.
        if kind == "U":
            want = {o for o in closure(self.ev, parents)
                    if self.ev[o][1] in "ID" and self.ev[o][3] == key}
            need(set(listed) == want, "text cover: not the definition")
            if len(listed) <= max(self.limit, 2):
                self.kept[v] = ("list", listed)
            else:
                self.kept[v] = ("ends", listed[0], listed[-1], len(listed))
            self.newest_undo[key] = v
        elif not control:
            self.prev[v] = self.newest_op.get(key)
            self.newest_op[key] = v
        self.low.append(low)
        self.frontier = [f for f in self.frontier if f not in parents] + [v]
        self.e_count.append(0)
        del self.critical[at+1:]
        self.critical.append((v+1, list(self.frontier)))
        self.retained = None
        if len(self.frontier) == 1 and self.walker is not None and not self.held:
            self.n["clears"] += 1
            if control:
                self.retained = self.walker
            self.walker = None
        if self.audit and self.walker is not None:
            self.check_prepare()

    def check_prepare(self):
        """W5: the counts of P are those of its closure, from the definition."""
        w = self.walker
        version = closure(self.ev, w.prepare) | set(range(w.base))
        _, effective, times = definition(self.ev, version)
        for i in range(w.base, len(self.e_count)):
            if i not in version:
                want = 0
            elif self.ev[i][1] in "ID":
                want = times[i]
            else:
                want = None  # a count of listers: compare the bit
                need((w.pc[i-w.base] == 0) == effective[i], "walker: prepare control")
            need(want is None or w.pc[i-w.base] == want, "walker: prepare count")
