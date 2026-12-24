"""A publish of one document, step by step as in docs/work/3-publish.md, against everything around it.

This model is about files: which one goes, when, and what a start makes of what it finds. A text is
opaque here. ("h", events) is a text that the host wrote, from the edits and saves in `events`;
("e", k) is the save number k of a program outside, and each save is a text of its own. Two kinds of saves
have the bytes of something else: an empty one, and one that is exactly the beginning of what the host stages.
The host sees bytes (`eye`), the checks see whose they are. Which version a save is an edit of is the matter of
bases.py. What joins the two: this model shows that every save is handed over once, or lies in a file, or was
overwritten outside, and that the list of versions has none that was never in the file; that one starts from there.

Every step of the text is an action of its own. Between any two of them the others may act: programs that
save in place, by a rename, or as Vim does; one that holds the file open; one that goes through a second
name; a kill, which is also what a failed call does; a loss of power; a restore of the store, alone or with
the folder, copied or written in place, or of the folder alone; a second host with a restored copy of the store.
After a restore that was noticed the user says which side is right, the files or the notebook. Both are tried.

What is checked after every step
  LOST     A save that was whole, and that no program outside has overwritten or removed, is in a ledger or in a file.
  TWICE    No save enters a ledger twice, and no text that the host wrote enters the ledger that knows it.
  LIST     A version joins the list when a publish ends only if it was in the file. And if it was, unless a loss of
           power took it out of the file again. (Not after a restore.)
  SIDE     Once the user has said that the notebook is right, no text that lay in the folder then enters MAIN.
  NAMES    No rename into .deve/old/ finds its name taken, and no file that nobody knows gets a row.
  END      If all others stop, the host comes to rest: the file has the text of MAIN, no publish is open, no row is
           left, nothing is in .deve/new/, and in .deve/old/ exactly the files that had no row after a restore.

Run: python3 -I publish_model.py [part of a name ... | controls] [-v: show the way to each control]. Exit 0: all runs hold, all controls are caught.
"""
import multiprocessing
import sys
import time
from collections import deque, namedtuple
from itertools import product

EMPTY, PART = "empty", "part"  # a file just made or truncated, and one that a program has half written
HALF = "the first half of S"  # by the host itself, and only ever in .deve/new/
BASE = ("h", frozenset())

# Names: P, L (a second name of P), n1 (staged, in .deve/new/), o1 (in .deve/old/).
# One store: `main` the events in MAIN, `text` its text, `known` all texts it ever had or took, `taken` the saves it
# entered, `rec` the text that the record says is in P, `held` the texts that P held, oldest first, `open` the open
# publish (the numbers of S and of the old file, the text; for the controls also which files S and P are), `old` {name: texts expected}, `runs` the
# numbers that .deve/run may have, `strange` what holds since it had another one, until the old files that have rows and
# P have been judged: "halted", "files" or "notebook", by what the user said; `pc` where its host is, `mem` what only its memory has.
Store = namedtuple("Store", "main text known taken rec held open old runs strange pc mem")


class Broken(Exception):
    pass


class State:
    __slots__ = ("ino", "dur", "names", "dnames", "pend", "st", "writers", "edits", "kills", "cuts", "live", "snap", "copies", "forked", "mark", "dmark",
                 "shown", "lost", "by", "made", "said")

    def copy(self):
        s = State.__new__(State)
        for f in State.__slots__:
            v = getattr(self, f)
            setattr(s, f, v.copy() if type(v) in (dict, set, list) else v)
        return s

    def key(self):
        """A number for the state. Files, names in old/ and runs are numbered as they come: only which is which counts."""
        files, olds, marks = {None: None}, {}, {}

        def file(i):
            return files.setdefault(i, len(files))

        def old(n):
            return n if n in ("P", "L", None) else n[0] + str(olds.setdefault(n[1:], len(olds)))

        def mark(r):
            return marks.setdefault(r, len(marks))

        def store(t):
            o = t.open and (old("o" + t.open[0]), old("o" + t.open[1]), t.open[2], *map(file, t.open[3:]))
            mem = t.mem and (old(t.mem[0]), *(file(x) if type(x) is int else x for x in t.mem[1:]))
            rows = tuple(sorted((old(n), hash(e)) for n, e in sorted(t.old.items(), key=lambda x: (hash(x[1]), x[0]))))
            return (*t[:6], o, rows, tuple(map(mark, t.runs)), t.strange, t.pc, mem)

        def folder(names, content=None):
            return tuple(sorted(((old(n), i if content else file(i)) for n, i in sorted(names.items())), key=repr))
        st = tuple(map(store, self.st))
        names = folder(self.names)
        writers = tuple((w[0], w[1], file(w[2]), w[3]) for w in self.writers)
        rest = (folder(self.dnames), tuple((ours, folder(p)) for ours, p in self.pend),
                self.snap and (store(self.snap[0]), folder(self.snap[1], True), mark(self.snap[2])))
        ino = tuple((n, self.ino.get(i), self.dur.get(i)) for i, n in files.items() if i is not None)
        return hash((st, names, writers, rest, ino, self.edits, self.kills, self.cuts, frozenset(self.live), self.copies,
                     self.forked, mark(self.mark), mark(self.dmark), self.shown, frozenset(map(old, self.lost)), self.by, self.made, self.said))


class Model:
    def __init__(self, way="exchange", writers=("place",), edits=1, kills=0, cuts=0, restores=(), stores=1, lock=True,
                 ask=True, ordered=True, careful=False, broken=None, end=True, only=""):
        self.way, self.writers, self.n = way, writers, (edits, kills, cuts)
        self.restores, self.stores, self.lock, self.ask = restores, stores, lock, ask
        self.ordered, self.careful, self.broken, self.end = ordered, careful, broken, end
        self.only = only  # for a control: the failure that it has to show, whatever else goes wrong before

    def start(self):
        s = State()
        s.ino, s.dur, s.names, s.dnames, s.pend = {0: BASE}, {0: BASE}, {"P": 0}, {"P": 0}, ()
        one = Store(frozenset(), BASE, frozenset({BASE}), (), BASE, (BASE,), None, {}, (0, 0), False, "run", None)
        s.mark = s.dmark = 0
        s.shown, s.lost, s.by, s.said = frozenset(), frozenset(), None, frozenset()
        s.made = not self.n[2]  # .deve/ and what is in it survive a loss of power; without one it does not matter
        if not s.made:
            one = one._replace(pc="attached")
        s.st = [one] + [one._replace(pc="down")] * (self.stores - 1)
        s.writers = tuple((kind, "idle", None, 0) for kind in self.writers)
        s.edits, s.kills, s.cuts = self.n
        s.live, s.snap, s.copies, s.forked = set(), None, bool(self.restores), self.stores > 1
        return s

    # --- files

    def new(self, s, content):
        i = max([*s.ino, *(o[k] for t in (*s.st, *(s.snap or ())[:1]) if (o := t.open) for k in (3, 4) if o[k] is not None),
                 *(x for t in s.st if t.mem for x in t.mem if type(x) is int), -1]) + 1
        s.ino[i], s.dur[i] = content, None
        return i

    def put(self, s, ours=True, **change):
        """One step in the names. It is durable after an fsync of the directories, as a whole."""
        for n, i in change.items():
            s.names.pop(n, None) if i is None else s.names.__setitem__(n, i)
        s.pend += ((ours, change),)

    def sync_names(self, s, ours_only=False):
        """fsync of the directories: all, or only new/ and old/."""
        rest = ()
        for ours, p in s.pend:
            if ours_only and any(n in ("P", "L") for n in p):
                rest += ((ours, p),)
                continue
            for n, i in p.items():
                s.dnames.pop(n, None) if i is None else s.dnames.__setitem__(n, i)
        s.pend = rest

    def clean(self, s):
        if not s.cuts:
            s.pend, s.dnames, s.dur, s.dmark = (), {}, {}, s.mark
        held = {*s.names.values(), *s.dnames.values(), *(w[2] for w in s.writers), *(i for _, p in s.pend for i in p.values())}
        s.ino = {i: c for i, c in s.ino.items() if i in held}
        s.dur = {i: c for i, c in s.dur.items() if i in held}
        open_texts = {t.open[2] for t in s.st if t.open}
        s.shown = frozenset(open_texts & (s.shown | ({s.ino[s.names["P"]]} if "P" in s.names else set())))
        return s

    def free(self, s):
        """A random number that was never used: here, one that nothing knows any more."""
        used = {n[1:] for n in (*s.names, *s.dnames, *(n for _, p in s.pend for n in p), *(n for t in s.st for n in t.old), *s.lost)}
        used |= {x for t in s.st if t.open for x in t.open[:2]} | {t.mem[0][1:] for t in s.st if t.mem}
        if s.snap:
            used |= {n[1:] for n in (*s.snap[1], *s.snap[0].old)} | {*(s.snap[0].open or ())[:2]}
        return (str(i) for i in range(99) if str(i) not in used)

    def draws(self, s, t):
        """What a random number can be: one that nothing knows, or one that a file in old/ or new/ has. That one is
        drawn again, and one that a row names too."""
        there = {n[1:] for n in s.names if n[0] in "no"}
        if self.broken in ("a taken name is replaced", "a taken name is found by the rename alone"):
            return [next(self.free(s)), *sorted(n[1:] for n in s.lost)]
        return [x for x in (next(self.free(s)), *sorted(there)) if x not in there and "o" + x not in t.old]

    def eye(self, s, i):
        """The bytes of a file, as the host sees them."""
        c = s.ino.get(i)
        return {"empties": EMPTY, "begins": HALF}.get(self.writers[c[1]], c) if type(c) is tuple and c[0] == "e" else c

    def alone(self, s, i):
        return sum(1 for x in s.names.values() if x == i) == 1

    def is_open(self, s, i):
        return any(w[2] == i for w in s.writers)

    def writing(self, s, i):
        return any(w[2] == i and w[1] == "open" for w in s.writers)

    # --- the ledger

    def take(self, s, t, c, seen, merged):
        """The save c becomes an edit. `merged`: MAIN had something that was not in the file."""
        if c == HALF:
            raise Broken("the host takes its own half-written text for an outside edit")
        if c[0] == "h":
            if c in t.known and s.forked:  # MAIN has it, and something else since: it would stand twice, so it is asked
                return self.aside(t, c, seen)
            if c in t.known:
                raise Broken("the host takes its own text for an outside edit")
            if not s.forked:
                raise Broken("a text of the host that its ledger does not know")
        if c in t.taken:
            raise Broken("one save enters the ledger twice")
        if c in s.said:
            raise Broken("the user said that the notebook is right, and a text of the folder enters MAIN")
        main = t.main | (c[1] if c[0] == "h" else {c[1]})
        text = ("h", main) if merged or seen != c else c
        return t._replace(main=main, text=text, taken=(*t.taken, c), known=t.known | {seen, text})

    def aside(self, t, c, seen):
        """The text goes to a branch of its own: MAIN stays."""
        return t if type(c) is not tuple or c in t.taken else t._replace(taken=(*t.taken, c), known=t.known | {seen})

    # --- the host x, one step at a time

    def host(self, s, x):
        t, out = s.st[x], []

        def step(label, f):
            n = s.copy()
            r = f(n, n.st[x])
            if isinstance(r, Store):
                n.st[x] = r
            out.append((label if x == 0 else f"[second host] {label}", self.clean(n)))

        def go(pc, mem=None):
            return lambda n, t: t._replace(pc=pc, mem=mem)

        if t.pc == "attached":
            step("fsync of each directory that it has made, up to the folder", lambda n, t: (
                setattr(n, "made", self.broken != "the directories are not made durable"), t._replace(pc="run"))[1])
        elif t.pc == "down":
            if not self.lock or all(o.pc == "down" for o in s.st):
                def begin(n, t):
                    used = {n.mark, n.dmark, *(r for o in (*n.st, *(n.snap or ())[:1]) for r in o.runs), *(n.snap or ())[2:]}
                    strange = "halted" if n.mark not in t.runs and self.broken != "nothing is noticed" else (
                        t.strange if self.broken != "the answer is not stored" else False)
                    if n.by not in (None, x) and not strange and self.broken != "nothing is noticed":
                        raise Broken("another store has worked in the folder, and nobody notices")
                    return t._replace(runs=(max(used) + 1, n.mark), strange=strange, pc="number")
                step("starts, with the lock; tx: the number of this run, beside the one it found", begin)
        elif t.pc == "number":
            step("writes the number into .deve/run", lambda n, t: (setattr(n, "mark", t.runs[0]), t._replace(pc="written down"))[1])
        elif t.pc == "written down":
            step("fsync .deve/run and the directories up to the folder", lambda n, t: (
                setattr(n, "dmark", n.mark if self.broken != "the number is not made durable" else n.dmark),
                setattr(n, "made", n.made or self.broken != "the directories are not made durable"), t._replace(pc="numbered"))[2])
        elif t.pc == "numbered":
            runs = t.runs if self.broken == "the former number stays right" else t.runs[:1] * 2
            step("tx: only this number is right from now on", lambda n, t: (setattr(n, "by", x if self.stores > 1 else None),
                                                                            t._replace(runs=runs, pc="halted" if t.strange == "halted" else "start"))[1])
        elif t.pc == "halted":
            for side in ("files", "notebook"):
                def says(n, t, side=side):
                    if side == "notebook":
                        n.said = frozenset(c for c in (n.ino[i] for i in n.names.values()) if type(c) is tuple and c not in t.known and c not in t.taken)
                    return t._replace(strange=side, pc="start")
                step(f"the user says: the {side} is right", says)
        elif t.pc == "start":
            self.settle(s, t, step)
        elif t.pc == "ending":
            step("tx: the publish ends", self.end_open)
        elif t.pc == "tidy":
            step("empties new/", lambda n, t: (self.put(n, **{x: None for x in n.names if x[0] == "n"}), t._replace(pc="run"))[1])
        elif t.pc == "run":
            self.rest(s, t, step)
        elif t.pc == "half written":
            name = t.mem[0]
            if name not in s.names:
                step("S is not there: the call fails", go("start"))
            else:
                def finish(n, t):
                    i = n.names[name]
                    n.ino[i] = n.dur[i] = t.mem[1]
                    if self.broken != "the name in new/ is not made durable":
                        self.sync_names(n, ours_only=True)
                    return t._replace(pc="written")
                step("writes the rest of S; fsync S and new/", finish)
        elif t.pc == "written":
            def begin(n, t, Y):
                X, text = t.mem[0][1:], t.mem[1]
                ids = (n.names.get("o" + X, n.names.get("n" + X)), n.names.get("P")) if self.broken in (
                    "another file at S means that the swap happened", "the identity decides alone") else (None, None)
                return t._replace(open=(X, Y or X, text, *ids), pc="opened", mem=None)
            for Y in [None] if self.way == "exchange" else self.draws(s, t):
                step("tx: the publish is open", lambda n, t, Y=Y: begin(n, t, Y))
        elif t.pc in ("opened", "moved", "ready", "half") and self.staged(t) not in s.names:
            step("S is not there: the call fails", go("start"))
        elif t.pc == "opened":
            n, o = self.staged(t), "o" + t.open[0]
            if n == o or self.broken == "S goes from new/ to P":
                step("goes on", go("ready"))
            elif self.taken(s, o):
                step("the name in old/ is taken: the call fails", go("start"))
            else:
                step("moves S from new/ to old/", lambda m, t: (self.put(m, **{o: m.names[n], n: None}), t._replace(pc="moved"))[1])
        elif t.pc == "moved":
            step("fsync new/ and old/", lambda n, t: (self.sync_names(n, ours_only=True), t._replace(pc="ready"))[1])
        elif t.pc == "ready":
            self.swap(s, t, step)
        elif t.pc == "away":
            step("fsync both directories", lambda n, t: (self.sync_names(n), t._replace(pc="half"))[1])
        elif t.pc == "half":
            self.move_in(s, t, step)
        elif t.pc == "swapped":
            step("fsync both directories", lambda n, t: (self.sync_names(n), t._replace(pc="durable"))[1])
        elif t.pc == "durable":
            step("tx: published", self.close)
        elif t.pc == "took":  # P or an old file was read, and is made durable before the transaction
            def sync(n, t):
                if t.mem[1] in n.ino:
                    n.dur[t.mem[1]] = n.ino[t.mem[1]]
                self.sync_names(n)
                return t._replace(pc="sure")
            step("fsync what was read", sync if self.broken != "no fsync before the intake" else go("sure", t.mem))
        elif t.pc == "sure":
            step(f"tx: the text of {t.mem[0]} is taken in", self.entered)
        elif t.pc == "alone":  # an old file on its way out: one name, then nobody has it open, then its bytes
            name, i = t.mem
            if s.names.get(name) != i or self.ask and self.is_open(s, i) and self.broken != "deleted while open":
                step(f"{name} is open: it stays", go("run"))
            else:
                step(f"nobody has {name} open", go("closed" if self.broken != "read before asked" else "expected", t.mem))
        elif t.pc == "closed":
            name, i = t.mem
            if s.names.get(name) == i and self.eye(s, i) in t.old.get(name, ()) or self.broken == "deleted unread":
                step(f"{name} has the bytes that its row expects", go("expected" if self.broken != "read before asked" else "alone", t.mem))
            else:
                step(f"{name} has other bytes: it stays", go("run"))
        elif t.pc == "expected":
            step(f"unlinks {t.mem[0]}", lambda n, t: (self.put(n, **{t.mem[0]: None}), t._replace(pc="gone"))[1])
        elif t.pc == "gone":
            step("fsync old/", lambda n, t: (self.sync_names(n, ours_only=True), t._replace(pc="forget"))[1])
        elif t.pc == "forget":
            step(f"tx: the row of {t.mem[0]} goes", self.forget)
        return out

    def forget(self, s, t):
        old = {n: e for n, e in t.old.items() if n != t.mem[0]}
        return t._replace(old=old, pc="run", mem=None)

    def rest(self, s, t, step):
        """Nothing is under way: whatever may come next, in any order, except that old files are read first."""
        first = False
        for name in t.old:
            i = s.names.get(name)
            seen = self.eye(s, i)
            if i is None:
                if self.broken != "no rule for a row whose file is missing":
                    step(f"{name} is not there", lambda n, t, m=(name, None): t._replace(pc="gone", mem=m))
            elif seen not in t.old[name] and not (seen in (EMPTY, PART) and self.writing(s, i)) and self.broken != "deleted unread":
                first = True
                step(f"reads {name}", lambda n, t, m=(name, i, s.ino[i], seen): t._replace(pc="took", mem=m))
        if first:
            return
        for name in t.old:
            i = s.names.get(name)
            if i is not None and (self.eye(s, i) in t.old[name] or self.broken == "deleted unread") and (
                    not self.ask or not self.is_open(s, i) or self.broken in ("deleted while open", "read before asked")):
                if self.alone(s, i) or self.broken == "second name ignored":
                    step(f"{name} has one name", lambda n, t, m=(name, i): t._replace(pc="alone" if self.broken != "read before asked" else "closed", mem=m))
        for name, i in s.names.items():  # a file without a row stays
            if name[0] == "o" and name not in t.old and (self.broken == "a file without a row goes"
                                                         or self.broken == "an empty file without a row goes" and self.eye(s, i) == EMPTY and not self.is_open(s, i)
                                                         or self.broken == "a file without a row goes, but not after a restore" and s.forked != "noticed"):
                step(f"{name} has no row: unlinks it", lambda n, t, m=name: self.put(n, **{m: None}))
        i = s.names.get("P")
        seen = self.eye(s, i)
        if i is not None and seen != t.rec:
            if not (seen in (EMPTY, PART) and self.writing(s, i)):
                step("reads P", lambda n, t: t._replace(pc="took", mem=("P", i, s.ino[i], seen)))
        elif t.strange and i is not None:
            step("P is as the record says", lambda n, t: t._replace(strange=False))
        elif t.text != t.rec or i is None:
            if i is None or self.alone(s, i):  # a file with a second name is not published over
                def stage(n, t, x):
                    name = ("o" if self.broken == "staged in old/" else "n") + x
                    self.put(n, **{name: self.new(n, HALF)})
                    return t._replace(pc="half written", mem=(name, t.text))
                for x in self.draws(s, t):
                    step("creates S in new/, writes half", lambda n, t, x=x: stage(n, t, x))

    def entered(self, s, t):
        name, i, c, seen = t.mem
        strange, t = t.strange, t._replace(pc="run", mem=None, strange=t.strange if name != "P" else False)
        cut = seen in (EMPTY, PART)
        if name != "P":
            if cut:
                t = self.aside(t, c, seen)
            elif seen not in t.known:
                t = self.aside(t, c, seen) if strange == "notebook" and self.broken != "the answer is for P alone" else self.take(s, t, c, seen, merged=True)
            elif c[0] != "h" and c in t.taken:
                raise Broken("one save enters the ledger twice")
            return t._replace(old=t.old | {name: frozenset({seen})})
        at = t.held.index(t.rec) if t.rec in t.held else -1
        held = t.held if seen in t.held else (*t.held, seen)
        if cut:  # short: a candidate has it, and P is published again
            return self.aside(t, c, seen)._replace(rec=seen)
        if seen == t.text or seen in t.held[at + 1:]:
            return t._replace(rec=seen, held=held)
        if strange == "notebook":  # what the notebook has is right; what it has not goes to a candidate
            return t._replace(rec=seen, held=held) if seen in t.known else self.aside(t, c, seen)._replace(rec=seen)
        if c in t.taken and seen not in t.held:  # the same save, by way of another file
            return t._replace(rec=seen, held=held)
        if seen in t.known and seen in t.held:
            if strange != "files":
                raise Broken("an older text of the notebook is back, and nobody wrote it")
            return t._replace(rec=seen, text=seen)  # the user said that the files are right
        t = self.take(s, t, c, seen, merged=t.text != t.rec)
        return t._replace(rec=seen, held=held)

    def staged(self, t):
        return ("n" if (t.pc == "opened" or self.broken == "S goes from new/ to P") and self.broken != "staged in old/" else "o") + t.open[0]

    def taken(self, s, name):
        """No rename into old/ replaces. It never finds the name taken, since it was free when it was drawn."""
        if name in s.names and self.broken not in ("a taken name is replaced", "a taken name is found by the rename alone"):
            raise Broken("a rename into old/ finds its name taken")
        return name in s.names and self.broken != "a taken name is replaced"

    def swap(self, s, t, step):
        X, Y = t.open[:2]
        if "P" not in s.names:
            self.move_in(s, t, step)
        elif self.way == "exchange":
            o = "o" + X
            step("exchanges S and P", lambda n, t: (self.put(n, P=n.names[o], **{o: n.names["P"]}), t._replace(pc="swapped"))[1])
        elif self.broken == "a hard link, and a rename that replaces":
            step("links P to old/", lambda n, t: (self.put(n, **{"o" + Y: n.names["P"]}), t._replace(pc="half"))[1])
        elif self.taken(s, "o" + Y):
            step("the name in old/ is taken: the call fails", lambda n, t: t._replace(pc="start"))
        else:
            step("moves P to old/", lambda n, t: (self.put(n, P=None, **{"o" + Y: n.names["P"]}),
                                                  t._replace(pc="away" if self.broken != "no fsync between the renames" else "half"))[1])

    def move_in(self, s, t, step):
        go = lambda pc: lambda n, t: t._replace(pc=pc)
        S = self.staged(t)
        if "P" in s.names and self.broken not in ("a hard link, and a rename that replaces", "the second rename replaces"):
            step("somebody made a new P: the call fails", go("start"))
        else:
            step("moves S to P", lambda n, t: (self.put(n, P=n.names[S], **{S: None}), t._replace(pc="swapped"))[1])

    def close(self, s, t):
        """The swap happened. The record names the new text; what lay at P has a row that expects the old one."""
        X, Y, text = t.open[:3]
        return t._replace(rec=text, held=(*(h for h in t.held if h != text), text), known=t.known | {text},
                          old=t.old | {"o" + Y: frozenset({t.rec})}, open=None, pc="run")

    def end_open(self, s, t):
        """The publish did not get to its last transaction. What lies under its names in old/ gets a row, which expects
        either text, whole. Its version was in P if P has it, or if S is neither in new/ nor in old/ as it was staged."""
        X, Y, text = t.open[:3]
        row = frozenset({text, t.rec} | ({HALF} if self.broken == "a beginning of the staged text is expected" else set()))
        old = t.old | {o: row for o in ("o" + X, "o" + Y) if o in s.names}
        if self.stores == 1 and s.lost & {"o" + X, "o" + Y}:
            raise Broken("a file that nobody knows gets a row, and is read as an edit of this document")
        whole = lambda name: name in s.names and self.eye(s, s.names[name]) == text
        shown = whole("P") or "n" + X not in s.names and not whole("o" + X) or self.broken == "the staged version always joins the list"
        if not s.forked and text not in t.held and shown != (text in s.shown):
            raise Broken("a version that was never in the file joins the list" if shown else "a version that was in the file is not on the list")
        if "o" + Y in s.names and self.broken == "the old file goes unread when a new P is there":
            del old["o" + Y]
            self.put(s, **{"o" + Y: None})
        tidy = any(x[0] == "n" for x in s.names)
        return t._replace(old=old, held=(*t.held, text) if shown and text not in t.held else t.held, open=None, pc="tidy" if tidy else "run")

    def settle(self, s, t, step):
        """What a start, or a failed call, makes of the open publish."""
        if t.open is None:
            tidy = any(x[0] == "n" for x in s.names)
            return step("nothing is open", lambda n, t: t._replace(pc="tidy" if tidy else "run"))
        X, _, text, i, j = t.open
        at, p = s.names.get("o" + X, s.names.get("n" + X)), s.names.get("P")
        if self.broken == "a staged file goes by its row alone" and at is not None:
            return step("unlinks S", lambda n, t: (self.put(n, **{x: None for x in ("o" + X, "n" + X) if x in n.names}), t._replace(open=None, pc="run"))[1])
        happened = {"the bytes decide": at is not None and self.eye(s, at) != text,
                    "another file at S means that the swap happened": at != i,
                    "the identity decides alone": p == i or at is not None and at == j}.get(self.broken)
        if happened:
            return step("the swap happened: goes on there", lambda n, t: t._replace(pc="swapped"))
        if self.broken == "a publish ends before its names are durable":
            return step("tx: the publish ends", self.end_open)
        step("fsync new/, old/ and the directory of P", lambda n, t: (self.sync_names(n), t._replace(pc="ending"))[1])

    # --- everyone else

    def outside(self, s):
        out = []
        for k, (kind, at, fd, many) in enumerate(s.writers):
            def step(label, f, k=k):
                n = s.copy()
                new = f(n)
                n.writers = (*n.writers[:k], new, *n.writers[k + 1:])
                out.append((f"program {k} ({kind}) {label}", self.clean(n)))

            def over(n, i):
                """A program outside overwrites this file, or removes its last name."""
                if i is not None and type(n.ino.get(i)) is tuple and n.ino[i][0] == "e":
                    n.live.discard(n.ino[i][1])

            def saved(n, i):
                n.ino[i] = ("e", k)
                if self.careful:
                    n.dur[i] = n.ino[i]
                    self.sync_names(n)
                if i in n.names.values():
                    n.live.add(k)

            def unlink(n, name):
                i = n.names.get(name)
                if i is None:
                    return
                if self.alone(n, i):
                    over(n, i)
                self.put(n, False, **{name: None})
            P = s.names.get("P")
            if at == "idle":
                if kind == "rename":
                    def replace(n):
                        unlink(n, "P")
                        n.pend = n.pend[:-1] if P is not None else n.pend  # one step: the new file replaces the old one
                        i = self.new(n, ("e", k))
                        self.put(n, False, P=i)
                        saved(n, i)
                        return kind, "done", None, 0
                    step("renames its file over P", replace)
                elif kind == "vim" and P is not None:
                    step("moves P to its backup", lambda n: (unlink(n, "P"), (kind, "away", None, 0))[1])
                elif kind == "late" and P is not None:
                    step("opens P, and holds it", lambda n: (kind, "holds", P, 0))
                elif kind == "link" and P is not None:
                    step("gives P a second name", lambda n: (self.put(n, False, L=P), (kind, "linked", None, 0))[1])
                elif kind == "remove" and P is not None:
                    step("deletes P", lambda n: (unlink(n, "P"), (kind, "done", None, 0))[1])
            if at == "linked" and "L" in s.names:
                step("opens the second name", lambda n: (kind, "through", n.names["L"], 0))
            if at == "through":
                def drop(n):
                    if "L" in n.names:
                        unlink(n, "L") if self.alone(n, n.names["L"]) else self.put(n, False, L=None)
                    return kind, "holds", fd, 0
                step("removes the second name", drop)
            if at == "idle" and kind in ("place", "empties", "begins") and P is not None or at in ("holds", "away"):
                def truncate(n):
                    i = fd if at == "holds" else n.names.get("P")
                    if i is None:
                        i = self.new(n, EMPTY)
                        self.put(n, False, P=i)
                    over(n, i)
                    n.ino[i] = EMPTY
                    return kind, "open", i, 0
                step("opens and truncates", truncate)
            if at == "open":
                step("writes all and closes", lambda n: (over(n, fd), saved(n, fd), (kind, "done", None, 0))[2])
                step("dies half way", lambda n: (over(n, fd), n.ino.__setitem__(fd, PART), (kind, "done", None, 0))[2])
        if s.edits:
            for x, t in enumerate(s.st):
                n = s.copy()
                n.edits -= 1
                main = t.main | {f"x{x}{s.edits}"}
                n.st[x] = t._replace(main=main, text=("h", main), known=t.known | {("h", main)})
                out.append((f"an edit is confirmed in the app{' of the second store' if x else ''}", n))
        return out

    def faults(self, s):
        out = []
        if s.kills:
            for x, t in enumerate(s.st):
                if t.pc != "down":
                    n = s.copy()
                    n.kills -= 1
                    n.st[x] = t._replace(pc="down", mem=None)
                    out.append((f"the {'second ' if x else ''}host is killed, or a call fails", self.clean(n)))
        if s.copies:
            n = s.copy()
            n.copies = False
            n.snap = (s.st[0]._replace(pc="down", mem=None), {name: s.ino[i] for name, i in s.names.items()}, s.mark)
            out.append(("a copy is made of the store and the folder", n))
        elif s.snap:
            # The folder alone comes back only where its number does not fit. It fits, and nobody can notice, if the copy
            # is from this run (the limit below), or from the run before while both numbers are right: a kill between the
            # new number and the transaction that forgets the old one.
            out += [(f"it is restored: {how}", self.clean(self.restore(s.copy(), how))) for how in self.restores
                    if how != FOLDER or s.snap[2] != s.mark == s.st[0].runs[0] and (self.broken or s.snap[2] not in s.st[0].runs)]
        if s.cuts:
            out += self.power(s)
        return out

    def restore(self, s, how):
        store, files, mark = s.snap
        s.shown = s.said = frozenset()  # an answer from before does not hold for this
        if FOLDER in how:
            store = s.st[0]._replace(pc="down", mem=None)
        s.st[0], s.snap, s.forked = store, None, True
        if how != "the store alone":
            s.mark = s.dmark = mark
            before = {s.ino[i] for i in s.names.values()}
            if how == "both, and what is newer is removed":
                for name in [n for n in s.names if n not in files]:
                    del s.names[name]
            for name, c in files.items():
                if how == "both, written in place" and name in s.names:
                    s.ino[s.names[name]] = c
                else:
                    s.names[name] = self.new(s, c)
            s.live -= {c[1] for c in before - {s.ino[i] for i in s.names.values()} if type(c) is tuple and c[0] == "e"}  # overwritten by the user
            s.dnames, s.pend = dict(s.names), ()
            s.dur = {i: s.ino[i] for i in s.names.values()}
        s.live = {k for k in s.live if self.found(s, k)}  # what only the lost ledger had
        s.lost = self.unknown(s)
        return s

    def unknown(self, s):
        """The files in old/ that no row and no open publish names."""
        t = s.st[0]
        return frozenset(n for n in s.names if n[0] == "o" and n not in t.old and n[1:] not in (t.open or ())[:2])

    def power(self, s):
        out, outcomes = [], []
        sets = [range(len(s.pend) + 1)] if self.ordered else [(0, 1)] * len(s.pend)
        for pick in product(*sets):
            if not self.ordered and any(pick[b] and not pick[a] and not s.pend[b][0] and s.pend[a][1].keys() & s.pend[b][1].keys()
                                        for b in range(len(pick)) for a in range(b)):
                continue  # assumed: a program's change of a name does not overtake what happened to the name before
            base = s.copy()
            base.pend = tuple(s.pend[:pick[0]] if self.ordered else (p for p, x in zip(s.pend, pick) if x))
            self.sync_names(base)
            base.names = dict(base.dnames)
            outcomes.append((base, sorted({s.mark, s.dmark})))
            if not s.made:  # .deve/ is not there any more, nor the number in it
                bare = base.copy()
                bare.names = {n: i for n, i in base.names.items() if n[0] not in "no"}
                bare.dnames, bare.dmark = dict(bare.names), -1
                outcomes.append((bare, [-1]))
        for base, marks in outcomes:
            loose = [i for i in set(base.names.values()) if s.ino[i] != s.dur.get(i)]
            left = lambda i: {s.dur.get(i) or EMPTY, s.ino[i], EMPTY} | ({HALF if s.ino[i] == HALF or s.ino[i][0] == "h" else PART} if s.ino[i] != EMPTY else set())
            for *contents, base.mark in product(*[sorted(left(i), key=str) for i in loose], marks):
                n = base.copy()
                n.ino.update(zip(loose, contents))
                n.dur, n.dmark = dict(n.ino), n.mark
                n.cuts -= 1
                n.st = [t._replace(pc="down", mem=None) for t in n.st]
                n.writers = tuple((w[0], "done", None, 0) if w[1] != "idle" else w for w in n.writers)
                if self.broken != "the list has what a loss of power took back":
                    back = lambda X, text: any(n.ino.get(n.names.get(d + X)) == text for d in "no") and n.ino.get(n.names.get("P")) != text
                    n.shown -= {t.open[2] for t in n.st if t.open and back(t.open[0], t.open[2])}
                durable = {s.dur.get(i) for i in s.dnames.values()}
                n.live = {k for k in n.live if self.found(n, k) or ("e", k) in durable}
                n.lost = self.unknown(n) if s.forked and not s.copies and s.snap is None else n.lost  # a name can be back, or not there yet
                out.append(("the power fails", self.clean(n)))
        return out

    # --- the checks

    def found(self, s, k):
        return any(s.ino[i] == ("e", k) for i in s.names.values()) or any(("e", k) in t.taken for t in s.st)

    def check(self, s):
        for k in s.live:
            if not self.found(s, k):
                raise Broken(f"the save of program {k} is gone")

    def finishes(self, s, done):
        s = s.copy()
        s.writers = tuple((w[0], "done", None, 0) for w in s.writers)
        s.edits = s.kills = s.cuts = 0
        s.snap, s.copies, seen = None, False, []
        s = self.clean(s)
        for _ in range(200):
            k = s.key()
            if k in done:
                done.update(seen)
                return
            seen.append(k)
            moves = self.host(s, 0)
            if not moves:
                break
            s = moves[0][1]
            self.check(s)
        else:
            raise Broken("the host does not come to rest")
        t, P = s.st[0], s.names.get("P")
        if (P is None or s.ino[P] != t.text) and not (P is not None and not self.alone(s, P)):
            raise Broken("in the end the file does not have the text of MAIN")
        rows = [n for n in t.old if n not in s.names or self.alone(s, s.names[n])]
        left = {n for n in s.names if n[0] == "n" or n[0] == "o" and n not in t.old}
        if t.open or rows or left != s.lost:
            raise Broken(f"left over: {'an open publish' if t.open else ''} {len(rows)} rows, {len(left)} files without one, and {len(s.lost)} should be")
        done.update(seen)

    def run(self, limit=6_000_000):
        first = self.clean(self.start())
        todo, seen, done = deque([first]), {first.key(): None}, set()
        while todo:
            s = todo.popleft()
            k = s.key()
            try:
                self.check(s)
                if self.end:
                    self.finishes(s, done)
                moves = [m for x in range(len(s.st)) for m in self.host(s, x)] + self.outside(s) + self.faults(s)
            except Broken as e:
                if self.only not in str(e):
                    continue
                path, at = [], k
                while seen[at]:
                    at, label = seen[at]
                    path.append(label)
                return len(seen), str(e), path[::-1]
            for label, n in moves:
                nk = n.key()
                if nk not in seen:
                    seen[nk] = (k, label)
                    todo.append(n)
            if len(seen) > limit:
                return len(seen), "TOO LARGE", []
        return len(seen), None, []


E, T = "exchange", "two renames"
FOLDER = "the folder alone, from an earlier run"
HOW = ("the store alone", "both, copied over", "both, written in place", "both, and what is newer is removed")
RUNS = {}
for w in (E, T):
    RUNS |= {f"{w}: {name}": dict(way=w, **args) for name, args in {
        "in place and by a rename, 1 kill": dict(writers=("place", "rename"), kills=1),
        "in place and Vim's way, 1 kill": dict(writers=("place", "vim"), kills=1),
        "one holds the file, one saves in place": dict(writers=("late", "place")),
        "one holds the file, 2 edits, 1 kill": dict(writers=("late",), edits=2, kills=1),
        "through a second name, 1 kill": dict(writers=("link",), kills=1),
        "through a second name, and one saves in place": dict(writers=("link", "place")),
        "in place, 2 edits, 2 kills": dict(writers=("place",), edits=2, kills=2),
        "one removes the file, one saves by a rename": dict(writers=("remove", "rename"), kills=1),
        "the power fails, in place and Vim's way": dict(writers=("place", "vim"), cuts=1),
        "the power fails in any order, renames": dict(writers=("rename", "rename"), cuts=1, ordered=False),
        "the power fails in any order, writers that fsync": dict(writers=("place", "rename"), cuts=1, ordered=False, careful=True),
        "a restore, in place": dict(writers=("place",), restores=HOW),
        "a restore, one holds the file": dict(writers=("late",), restores=HOW),
        "a restore from an earlier run, in place": dict(writers=("place",), restores=HOW, kills=1),
        "a restore, and the power fails": dict(writers=("place",), restores=HOW, cuts=1),
        "the folder alone, from an earlier run": dict(writers=("place",), kills=1, restores=(FOLDER,)),
        "it cannot be asked, renames, a restore, 1 kill": dict(writers=("rename",), kills=1, restores=HOW, ask=False),
        "a second store with a host of its own": dict(writers=("place",), stores=2, kills=2, end=False),
        "a second store, and the power fails": dict(writers=(), stores=2, kills=1, cuts=1, end=False),
        "a save that is a beginning of what is staged": dict(writers=("begins",), kills=1, cuts=1),
        "an empty save, a restore": dict(writers=("empties",), restores=HOW),
    }.items()}
# The user's answer survives a kill. With two renames it held once too, in 3.9 million states.
RUNS |= {f"{E}: a restore of the store from an earlier run, 2 kills": dict(writers=("place",), restores=HOW[:1], kills=2)}
CONTROLS = {
    # what the third review found, against the rule as it stood
    "3-B1: the directories that the host made are not made durable": dict(broken="the directories are not made durable", writers=("rename",), cuts=1, careful=True, only="is gone"),
    "3-B2: a name that is taken in old/ is replaced": dict(broken="a taken name is replaced", writers=("late",), restores=HOW[1:2], only="is gone"),
    "3-B2: only the rename finds that a name is taken": dict(broken="a taken name is found by the rename alone", writers=("late",), restores=HOW[1:2]),
    "3-B2: the same with two renames": dict(way=T, broken="a taken name is replaced", writers=("late",), restores=HOW[1:2], only="is gone"),
    "3-B3: the user's answer is for P alone": dict(broken="the answer is for P alone", writers=("place",), restores=HOW[:1], kills=1),
    "3-B3: the user's answer is not stored": dict(broken="the answer is not stored", writers=("place",), restores=HOW[:1], kills=2, only="enters MAIN"),
    # what the second review found, against the rule as it stood
    "F1: a row expects a beginning of the staged text too": dict(broken="a beginning of the staged text is expected", writers=("begins",), kills=1),
    "F2: no rule for a row whose file is missing": dict(broken="no rule for a row whose file is missing", writers=(), kills=1),
    "F2: a publish ends before its names are durable": dict(broken="a publish ends before its names are durable", writers=("remove",), cuts=1, kills=1),
    "F5: an empty file without a row goes": dict(broken="an empty file without a row goes", writers=("empties",), restores=HOW[1:2]),
    "F7: the number of the run is not made durable": dict(broken="the number is not made durable", writers=(), stores=2, kills=1, cuts=1, end=False),
    "F10: the staged version always joins the list": dict(broken="the staged version always joins the list", writers=("rename",), kills=1),
    "S goes from new/ to P at once": dict(way=T, broken="S goes from new/ to P", writers=("place", "vim"), cuts=1),
    "the name in new/ is not made durable": dict(broken="the name in new/ is not made durable", writers=(), cuts=1),
    # what the first one found
    "B1: the old file goes unread when a new P is there": dict(way=T, broken="the old file goes unread when a new P is there", writers=("place", "vim")),
    "B2: a file without a row goes": dict(broken="a file without a row goes", writers=("late",), restores=HOW[1:2]),
    "B3: two hosts at once, and no lock": dict(broken="a file without a row goes, but not after a restore", writers=("late",), stores=2, lock=False, end=False),
    "B4: another file at S means that the swap happened": dict(broken="another file at S means that the swap happened", writers=(), restores=HOW[1:2]),
    "B6: a second name is ignored": dict(broken="second name ignored", writers=("link",)),
    # one rule broken each
    "S is staged in old/": dict(broken="staged in old/", writers=(), kills=1),
    "a staged file goes by its row alone, whatever it has": dict(broken="a staged file goes by its row alone", writers=("place",), restores=HOW[:1], cuts=1),
    "an old file goes unread": dict(broken="deleted unread", writers=("place",)),
    "an old file goes while it is open": dict(broken="deleted while open", writers=("late",)),
    "it is read before anybody is asked": dict(broken="read before asked", writers=("late",)),
    "after a loss of power the bytes decide, not the file": dict(broken="the bytes decide", writers=("place",), cuts=1),
    "taken in without an fsync": dict(broken="no fsync before the intake", writers=("rename",), cuts=1),
    "no fsync between the renames": dict(way=T, broken="no fsync between the renames", writers=("rename",), cuts=1, ordered=False, careful=True),
    "the second rename replaces": dict(way=T, broken="the second rename replaces", writers=("vim",)),
    "a hard link, and a rename that replaces": dict(way=T, broken="a hard link, and a rename that replaces", writers=("rename",)),
    "after a restore the identity decides alone": dict(broken="the identity decides alone", writers=("place",), restores=HOW),
    "a folder that another store has used is not noticed": dict(broken="nothing is noticed", writers=("place",), stores=2, kills=2, end=False),
    "the number of the run before stays right": dict(broken="the former number stays right", writers=(), kills=1, restores=(FOLDER,)),
    # not rules but limits: the first is the one that D120 accepts
    "(limit) it cannot be asked, and a program writes after the fixed time": dict(ask=False, writers=("late",)),
    "(limit) a program has read the new text, and then a loss of power takes it out of the file": dict(
        broken="the list has what a loss of power took back", writers=(), cuts=1),
    "(limit) the folder alone is put back to a copy from the same run": dict(writers=(), restores=(FOLDER + ", or the same",)),
}


def work(job):
    name, args = job
    t = time.time()
    n, broken, path = Model(**args).run()
    return name, n, broken, path, time.time() - t


def main():
    wanted, bad, show = [a for a in sys.argv[1:] if a != "-v"], 0, "-v" in sys.argv
    pick = lambda d: [(k, v) for k, v in d.items() if not wanted or any(w in k for w in wanted)]
    with multiprocessing.get_context("fork").Pool(4) as pool:
        print("| | Run | States | Time |\n|---|---|---|---|", flush=True)
        total = 0
        for name, n, broken, path, t in pool.imap(work, [] if wanted == ["controls"] else pick(RUNS)):
            total += n
            print(f"| {'**fails**' if broken else 'holds'} | {name} | {n:,} | {t:.0f} s |", flush=True)
            if broken:
                bad += 1
                print(f"       {broken}\n       " + "\n       ".join(path))
        print(f"{total:,} states\n")
        for name, n, broken, path, t in pool.imap(work, list(CONTROLS.items()) if wanted == ["controls"] else pick(CONTROLS)):
            ok = broken and broken != "TOO LARGE"
            bad += not ok
            print(f"{'caught' if ok else 'MISSED'} {n:>9,}  {name}: {broken}; {len(path)} steps", flush=True)
            if show:
                print("       " + "\n       ".join(path))
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
