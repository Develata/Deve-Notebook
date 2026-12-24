"""A publish of one document, step by step as in docs/work/3-publish.md, against everything around it.

This model is about files: which one goes, when, and what a start makes of what it finds. A text is
opaque here. ("h", events) is a text that the host wrote, from the edits and saves in `events`;
("e", k) is the save number k of a program outside, and each save is a text of its own. Which version a
save is an edit of is the matter of bases.py. What joins the two: this model shows that every
save is handed over once, or lies in a file, or was overwritten outside; that one starts from there.

Every step of the text is an action of its own. Between any two of them the others may act: programs that
save in place, by a rename, or as Vim does; one that holds the file open; one that goes through a second
name; a kill, which is also what a failed call does; a loss of power; a restore of the store, alone or with
the folder, copied or written in place, or of the folder alone; a second host with a restored copy of the store.

What is checked after every step
  LOST     A save that was whole, and that no program outside has overwritten or removed, is in a ledger or in a file.
  TWICE    No save enters a ledger twice, and no text that the host wrote enters the ledger that knows it.
  END      If all others stop, the host comes to rest: the file has the text of MAIN, no publish is open, and
           nothing is left in .deve/old/, except what the spec says stays.

Run: python3 -I publish_model.py [part of a name ... | controls] [-v: show the way to each control]. Exit 0: all runs hold, all controls are caught.
"""
import multiprocessing
import sys
import time
from collections import deque, namedtuple
from itertools import product

EMPTY, PART = "empty", "part"  # a file just made or truncated, and one that a program has half written
HALF = "the first half of S"
BASE = ("h", frozenset())

# One store: `main` the events in MAIN, `text` its text, `known` all texts it ever had or took, `taken` the saves it
# entered, `rec` the text that the record says is in P, `held` the texts that P held, oldest first, `open` the open
# publish (name of S, name of O, text of S; for the controls also which files S and P are), `old` {name: texts expected},
# `runs` the numbers that .deve/run may have, `strange` whether it had another one and P has not been judged since,
# `pc` where its host is, `mem` what only its memory has.
Store = namedtuple("Store", "main text known taken rec held open old runs strange pc mem")


class Broken(Exception):
    pass


class State:
    __slots__ = ("ino", "dur", "names", "dnames", "pend", "st", "writers", "edits", "kills", "cuts", "live", "snap", "copies", "forked", "mark")

    def copy(self):
        s = State.__new__(State)
        for f in State.__slots__:
            v = getattr(self, f)
            setattr(s, f, v.copy() if type(v) in (dict, set, list) else v)
        return s

    def key(self):
        """A number for the state. Files, names in old/ and runs are numbered as they come: only which is which counts."""
        files, olds, marks = {None: None}, {None: None, "P": "P", "L": "L"}, {}

        def file(i):
            return files.setdefault(i, len(files))

        def old(n):
            return olds.setdefault(n, len(olds))

        def mark(r):
            return marks.setdefault(r, len(marks))

        def store(t):
            o = t.open and (old(t.open[0]), old(t.open[1]), t.open[2], *map(file, t.open[3:]))
            mem = t.mem and (old(t.mem[0]), *(file(x) if type(x) is int else x for x in t.mem[1:]))
            rows = tuple(sorted((old(n), hash(e)) for n, e in sorted(t.old.items(), key=lambda x: (hash(x[1]), x[0]))))
            return (*t[:6], o, rows, tuple(map(mark, t.runs)), t.strange, t.pc, mem)

        def folder(names, content=None):
            return tuple(sorted(((str(old(n)), i if content else file(i)) for n, i in sorted(names.items())), key=repr))
        st = tuple(map(store, self.st))
        names = folder(self.names)
        writers = tuple((w[0], w[1], file(w[2]), w[3]) for w in self.writers)
        rest = (folder(self.dnames), tuple((ours, folder(p)) for ours, p in self.pend),
                self.snap and (store(self.snap[0]), folder(self.snap[1], True), mark(self.snap[2])))
        ino = tuple((n, self.ino.get(i), self.dur.get(i)) for i, n in files.items() if i is not None)
        return hash((st, names, writers, rest, ino, self.edits, self.kills, self.cuts, frozenset(self.live), self.copies,
                     self.forked, mark(self.mark)))


class Model:
    def __init__(self, way="exchange", writers=("place",), edits=1, kills=0, cuts=0, restores=(), stores=1, lock=True,
                 ask=True, ordered=True, careful=False, broken=None, end=True):
        self.way, self.writers, self.n = way, writers, (edits, kills, cuts)
        self.restores, self.stores, self.lock, self.ask = restores, stores, lock, ask
        self.ordered, self.careful, self.broken, self.end = ordered, careful, broken, end

    def start(self):
        s = State()
        s.ino, s.dur, s.names, s.dnames, s.pend = {0: BASE}, {0: BASE}, {"P": 0}, {"P": 0}, ()
        one = Store(frozenset(), BASE, frozenset({BASE}), (), BASE, (BASE,), None, {}, (0, 0), False, "run", None)
        s.mark = 0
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

    def sync_names(self, s, old_only=False):
        rest = ()
        for ours, p in s.pend:
            if old_only and any(n in ("P", "L") for n in p):
                rest += ((ours, p),)
                continue
            for n, i in p.items():
                s.dnames.pop(n, None) if i is None else s.dnames.__setitem__(n, i)
        s.pend = rest

    def clean(self, s):
        if not s.cuts:
            s.pend, s.dnames, s.dur = (), {}, {}
        held = {*s.names.values(), *s.dnames.values(), *(w[2] for w in s.writers), *(i for _, p in s.pend for i in p.values())}
        s.ino = {i: c for i, c in s.ino.items() if i in held}
        s.dur = {i: c for i, c in s.dur.items() if i in held}
        return s

    def free(self, s):
        used = {*s.names, *s.dnames, *(n for _, p in s.pend for n in p), *(n for t in s.st for n in t.old),
                *(n for t in s.st for n in (t.open or ())[:2])}
        if s.snap:
            used |= {*s.snap[1], *s.snap[0].old, *(s.snap[0].open or ())[:2]}
        used |= {t.mem[0] for t in s.st if t.mem}
        return (f"x{i}" for i in range(99) if f"x{i}" not in used)

    def alone(self, s, i):
        return sum(1 for x in s.names.values() if x == i) == 1

    def is_open(self, s, i):
        return any(w[2] == i for w in s.writers)

    def writing(self, s, i):
        return any(w[2] == i and w[1] == "open" for w in s.writers)

    # --- the ledger

    def take(self, s, t, c, merged):
        """The save c becomes an edit. `merged`: MAIN had something that was not in the file."""
        if c[0] == "h":
            if c in t.known:
                raise Broken("the host takes its own text for an outside edit")
            if not s.forked:
                raise Broken("a text of the host that its ledger does not know")
        if c in t.taken:
            raise Broken("one save enters the ledger twice")
        main = t.main | (c[1] if c[0] == "h" else {c[1]})
        text = ("h", main) if merged else c
        return t._replace(main=main, text=text, taken=(*t.taken, c), known=t.known | {c, text})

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

        if t.pc == "down":
            if not self.lock or all(o.pc == "down" for o in s.st):
                def begin(n, t):
                    used = {n.mark, *(r for o in (*n.st, *(n.snap or ())[:1]) for r in o.runs), *(n.snap or ())[2:]}
                    strange = n.mark not in t.runs and self.broken != "nothing is noticed"
                    return t._replace(runs=(max(used) + 1, n.mark), strange=t.strange or strange, pc="number")
                step("starts, with the lock; tx: the number of this run, and whether the folder has a strange one", begin)
        elif t.pc == "number":
            step("writes the number into .deve/run", lambda n, t: (setattr(n, "mark", t.runs[0]), t._replace(pc="numbered"))[1])
        elif t.pc == "numbered":
            step("tx: only this number is right from now on", lambda n, t: t._replace(runs=t.runs if self.broken == "the former number stays right" else t.runs[:1] * 2, pc="start"))
        elif t.pc == "start":
            self.settle(s, t, step)
        elif t.pc == "run":
            self.rest(s, t, step)
        elif t.pc in ("empty", "half written", "written", "ready", "half") and t.open[0] not in s.names:
            step("S is not there: the call fails", go("start"))
        elif t.pc == "made":  # S is there, empty
            def begin(n, t):
                S, i, j = t.mem
                ids = (i, j) if self.broken in ("another file at S means that the swap happened", "the identity decides alone") else (None, None)
                O = next(x for x in self.free(n) if x != S) if self.way == "two renames" else None
                return t._replace(open=(S, O, t.text, *ids), pc="empty", mem=None)
            step("tx: the publish is open", begin)
        elif t.pc in ("empty", "half written"):
            i = s.names.get(t.open[0])
            step("writes S, half" if t.pc == "empty" else "writes the rest of S",
                 lambda n, t: (n.ino.__setitem__(i, HALF if t.pc == "empty" else t.open[2]),
                               t._replace(pc="half written" if t.pc == "empty" else "written"))[1])
        elif t.pc == "written":
            def sync(n, t):
                i = n.names[t.open[0]]
                n.dur[i] = n.ino[i]
                self.sync_names(n, old_only=True)
                return t._replace(pc="ready")
            step("fsync S and old/", sync)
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
            if s.names.get(name) == i and s.ino[i] in t.old.get(name, ()) or self.broken == "deleted unread":
                step(f"{name} has the bytes that its row expects", go("expected" if self.broken != "read before asked" else "alone", t.mem))
            else:
                step(f"{name} has other bytes: it stays", go("run"))
        elif t.pc == "expected":
            step(f"unlinks {t.mem[0]}", lambda n, t: (self.put(n, **{t.mem[0]: None}), t._replace(pc="gone"))[1])
        elif t.pc == "gone":
            step("fsync old/", lambda n, t: (self.sync_names(n, old_only=True), t._replace(pc="forget"))[1])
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
            c = s.ino.get(i)
            if i is None:
                step(f"{name} is gone: fsync, row", lambda n, t, m=(name, None): t._replace(pc="gone", mem=m))
            elif c not in t.old[name] and not (c in (EMPTY, PART) and self.writing(s, i)) and self.broken != "deleted unread":
                first = True
                step(f"reads {name}", lambda n, t, m=(name, i, c): t._replace(pc="took", mem=m))
        if first:
            return
        for name in t.old:
            i = s.names.get(name)
            if i is not None and (s.ino[i] in t.old[name] or self.broken == "deleted unread") and (
                    not self.ask or not self.is_open(s, i) or self.broken in ("deleted while open", "read before asked")):
                if self.alone(s, i) or self.broken == "second name ignored":
                    step(f"{name} has one name", lambda n, t, m=(name, i): t._replace(pc="alone" if self.broken != "read before asked" else "closed", mem=m))
        known = {*t.old, *(t.open or ())[:2]}
        for name, i in s.names.items():
            if name not in ("P", "L") and name not in known and (s.ino[i] == EMPTY and self.alone(s, i) and (not self.ask or not self.is_open(s, i))
                                                                or self.broken == "a file without a row goes" or (
                                                                    self.broken == "a file without a row goes, but not after a restore" and s.forked != "noticed")):
                step(f"{name} has no row and is empty: unlinks it", lambda n, t, m=name: self.put(n, **{m: None}))
        i = s.names.get("P")
        c = s.ino.get(i)
        if i is not None and c != t.rec:
            if not (c in (EMPTY, PART) and self.writing(s, i)):
                step("reads P", lambda n, t: t._replace(pc="took", mem=("P", i, c)))
        elif t.strange and i is not None:
            step("P is as the record says", lambda n, t: t._replace(strange=False))
        elif t.text != t.rec or i is None:
            if i is None or self.alone(s, i):  # a file with a second name is not published over
                def create(n, t):
                    name = next(self.free(n))
                    j = self.new(n, t.text if self.broken == "row after the text" else EMPTY)
                    self.put(n, **{name: j})
                    return t._replace(pc="made", mem=(name, j, i))
                step("creates S, empty", create)

    def entered(self, s, t):
        name, i, c = t.mem
        strange, t = t.strange, t._replace(pc="run", mem=None, strange=t.strange and name != "P")
        cut = c in (EMPTY, PART, HALF)
        if name != "P":
            if not cut and c not in t.known:
                t = self.take(s, t, c, merged=True)
            elif not cut and c[0] == "h":
                pass  # a text that the ledger has
            elif not cut and c in t.taken:
                raise Broken("one save enters the ledger twice")
            return t._replace(old=t.old | {name: frozenset({c})})
        at = t.held.index(t.rec) if t.rec in t.held else -1
        if cut or c == t.text or c in t.held[at + 1:]:  # short: a candidate has it, and P is published again
            return t._replace(rec=c, held=t.held if cut or c in t.held else (*t.held, c))
        if c in t.taken and c not in t.held:  # the same save, by way of another file
            return t._replace(rec=c, held=(*t.held, c))
        if strange and c in t.held:  # not an edit: the folder, or the store, was put back
            return t._replace(rec=c)
        if c in t.known and c in t.held:
            raise Broken("an older text of the notebook is back, and nobody wrote it")
        t = self.take(s, t, c, merged=t.text != t.rec)
        return t._replace(rec=c, held=(*t.held, c))

    def swap(self, s, t, step):
        S, O = t.open[:2]
        if "P" not in s.names:
            self.move_in(s, t, step)
        elif self.way == "exchange":
            step("exchanges S and P", lambda n, t: (self.put(n, P=n.names[S], **{S: n.names["P"]}), t._replace(pc="swapped"))[1])
        elif self.broken == "a hard link, and a rename that replaces":
            step("links P to O", lambda n, t: (self.put(n, **{O: n.names["P"]}), t._replace(pc="half"))[1])
        else:
            step("moves P to O", lambda n, t: (self.put(n, P=None, **{O: n.names["P"]}),
                                               t._replace(pc="away" if self.broken != "no fsync between the renames" else "half"))[1])

    def move_in(self, s, t, step):
        S = t.open[0]
        if "P" in s.names and self.broken not in ("a hard link, and a rename that replaces", "the second rename replaces"):
            step("somebody made a new P: tx, the publish ends", self.end_open)
        else:
            step("moves S to P", lambda n, t: (self.put(n, P=n.names[S], **{S: None}), t._replace(pc="swapped"))[1])

    def close(self, s, t):
        """The swap happened. The record names the new text; what lay at P has a row that expects the old one."""
        S, O, text = t.open[:3]
        old = t.old | {name: frozenset({t.rec}) for name in (S, O) if name in s.names}
        return t._replace(rec=text, held=(*(h for h in t.held if h != text), text), known=t.known | {text}, old=old, open=None, pc="run")

    def end_open(self, s, t):
        """Whether the swap happened is not decided. Nothing goes here: S and O get rows, like any old file, that
        expect either text; and P may have held the new one, unless both files are as they were before the swap."""
        S, O, text = t.open[:3]
        here = {n for n in (S, O) if n in s.names}
        old = t.old | {n: frozenset({text, t.rec} | ({EMPTY, HALF} if n == S else set())) for n in here}
        before = S in here and s.ino[s.names[S]] == text and "P" in s.names and s.ino[s.names["P"]] == t.rec
        if S in here and self.broken == "S goes unread when a new P is there":
            del old[S]
            self.put(s, **{S: None})
        return t._replace(old=old, held=t.held if before or text in t.held else (*t.held, text), open=None, pc="run")

    def settle(self, s, t, step):
        """What a start, or a failed call, makes of the open publish."""
        if t.open is None:
            return step("nothing is open", lambda n, t: t._replace(pc="run"))
        S, O, text, i, j = t.open
        at, p = s.names.get(S), s.names.get("P")
        if self.broken == "a staged file goes by its row alone" and at is not None:
            return step("unlinks S", lambda n, t: (self.put(n, **{S: None}), t._replace(open=None, pc="run"))[1])
        happened = {"the bytes decide": at is not None and s.ino[at] != text,
                    "another file at S means that the swap happened": at != i,
                    "the identity decides alone": p == i or at is not None and at == j}.get(self.broken)
        if happened:
            return step("the swap happened: goes on there", lambda n, t: t._replace(pc="swapped"))
        step("tx: the publish ends, and both files are judged by their bytes", self.end_open)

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
            if at == "idle" and kind == "place" and P is not None or at in ("holds", "away"):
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
        if FOLDER in how:
            store = s.st[0]._replace(pc="down", mem=None)
        s.st[0], s.snap, s.forked = store, None, True
        if how != "the store alone":
            s.mark = mark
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
        return s

    def power(self, s):
        out = []
        sets = [range(len(s.pend) + 1)] if self.ordered else [(0, 1)] * len(s.pend)
        for pick in product(*sets):
            if not self.ordered and any(pick[b] and not pick[a] and not s.pend[b][0] and s.pend[a][1].keys() & s.pend[b][1].keys()
                                        for b in range(len(pick)) for a in range(b)):
                continue  # assumed: a program's change of a name does not overtake what happened to the name before
            base = s.copy()
            base.pend = tuple(s.pend[:pick[0]] if self.ordered else (p for p, x in zip(s.pend, pick) if x))
            self.sync_names(base)
            base.names = dict(base.dnames)
            loose = [i for i in set(base.names.values()) if s.ino[i] != s.dur.get(i)]
            left = lambda i: {s.dur.get(i) or EMPTY, s.ino[i], EMPTY} | ({HALF if s.ino[i] == HALF or s.ino[i][0] == "h" else PART} if s.ino[i] != EMPTY else set())
            for contents in product(*[sorted(left(i), key=str) for i in loose]):
                n = base.copy()
                n.ino.update(zip(loose, contents))
                n.dur = dict(n.ino)
                n.cuts -= 1
                n.st = [t._replace(pc="down", mem=None) for t in n.st]
                n.writers = tuple((w[0], "done", None, 0) if w[1] != "idle" else w for w in n.writers)
                durable = {s.dur.get(i) for i in s.dnames.values()}
                n.live = {k for k in n.live if self.found(n, k) or ("e", k) in durable}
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
        left = [n for n, i in s.names.items() if n not in ("P", "L") and self.alone(s, i)]
        if t.open or left and not s.forked:
            raise Broken(f"left over: {left}, {t.open}")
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
        "a restore, and the power fails": dict(writers=("place",), restores=HOW, cuts=1),
        "the folder alone, from an earlier run": dict(writers=("place",), kills=1, restores=(FOLDER,)),
        "it cannot be asked, renames, a restore, 1 kill": dict(writers=("rename",), kills=1, restores=HOW, ask=False),
        "a second store with a host of its own": dict(writers=("place",), stores=2, kills=2, end=False),
    }.items()}
CONTROLS = {
    # the reviewer's sequences against the rule as it stood
    "B1: S goes unread when a new P is there": dict(way=T, broken="S goes unread when a new P is there", writers=("place", "vim"), cuts=1),
    "B2: a file without a row goes": dict(broken="a file without a row goes", writers=("late",), restores=HOW[1:2]),
    "B3: two hosts at once, and no lock": dict(broken="a file without a row goes, but not after a restore", writers=("late",), stores=2, lock=False, end=False),
    "B4: another file at S means that the swap happened": dict(broken="another file at S means that the swap happened", writers=(), restores=HOW[1:2]),
    "B6: a second name is ignored": dict(broken="second name ignored", writers=("link",)),
    # one rule broken each
    "a staged file has text before it has a row": dict(broken="row after the text", writers=(), kills=1),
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
