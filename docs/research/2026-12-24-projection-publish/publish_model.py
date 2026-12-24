"""One document, its file, the host and the programs outside, in every order.

The host publishes confirmed edits to the file P and takes in what others save there, by the steps of
docs/work/3-publish.md. Between any two steps another program may act, the host may be killed, or the
power may fail. All reachable states are visited; each rule can be broken on purpose (MUTANTS), and
then a check has to fail.

A text is a set of tokens: `b` at first, `x1`, `x2` typed in the app, `u0`, `u1` typed outside. An edit
adds and removes tokens, so a wrong base shows: a token that is entered although it is there already is
text that stands twice. CUT is a file that is empty or half written, as the host sees it.

What is checked
  1  NOTHING LOST. A text that a program outside has saved whole is the text of a version in the ledger,
     or lies in a file under P or an old file's name, or a program outside has overwritten it itself.
     And an edit confirmed in the app leaves the main version only through an outside writer that had
     seen it, or through a save that is exactly an older text that MAIN had. The spec marks that one, and
     `strict` drops the exception, which shows that it is needed.
  2  NOTHING TWICE. A save gives at most one op, on whatever branch. So the host's own output, which nobody
     saved, gives none. And no op from a file adds to the main version a token that it has already.
  3  AS SAVED. If one program alone writes, the main version ends as the text it saved last.
  4  THE END. If everyone else stops, the host ends with P equal to the main version, no publish open,
     and no old file left (where the system can say whether a file is open).

Run: python3 -I publish_model.py [part of a name ... | mutants]. Exit 0: every run holds, every mutant is caught.
"""
import sys
import time
from collections import deque
from itertools import product

CUT = "cut"
B = frozenset("b")


class Broken(Exception):
    pass


class State:
    __slots__ = ("ino", "dur", "names", "dnames", "pend", "ops", "rec", "rows", "intent", "pc", "trash",
                 "writers", "edits", "kills", "cuts", "live", "saw", "kept", "snap", "restored", "last")

    def copy(self):
        s = State.__new__(State)
        for f in State.__slots__:
            v = getattr(self, f)
            setattr(s, f, v.copy() if isinstance(v, (dict, set)) else v)
        return s

    def key(self):
        order = {}
        def number(i):
            return None if i is None else order.setdefault(i, len(order))
        names = tuple((n, number(i)) for n, i in sorted(self.names.items()))
        writers = tuple((w[0], w[1], w[2], w[3], number(w[4]), w[5]) for w in self.writers)
        intent = self.intent and (self.intent[0], number(self.intent[1]))
        dnames = tuple((n, number(i)) for n, i in sorted(self.dnames.items()))
        pend = tuple((ours, tuple((n, number(i)) for n, i in sorted(p.items()))) for ours, p in self.pend)
        ino = tuple((n, self.ino[i], self.dur.get(i)) for i, n in order.items())
        return (names, writers, intent, dnames, pend, ino, self.ops, self.rec, tuple(sorted(self.rows.items())),
                self.pc, self.trash, self.edits, self.kills, self.cuts, frozenset(self.live),
                frozenset((x, self.saw.count(x)) for x in self.saw), self.kept, self.snap, self.restored, self.last)


def text(ops, version):
    """The tokens of a version: a set of ops, each (candidate?, version before, adds, removes,
    from the app?, the text it was taken from)."""
    out = B
    for i in sorted(version):  # an op stands after all it knew, so what was removed can be typed once more
        out = out - ops[i][3] | ops[i][2]
    return out


def main_version(ops):
    return frozenset(i for i, op in enumerate(ops) if not op[0])


class Model:
    def __init__(self, way="exchange", writers=(("place", "add"),), edits=1, kills=0, cuts=0, ask=True, same_place=False,
                 impatient=False, restore=False, ordered=True, careful=False, bound=9, mutant=None, check_end=True, strict=False):
        self.way, self.writers, self.n_edits, self.n_kills, self.n_cuts = way, writers, edits, kills, cuts
        self.ask, self.same_place, self.impatient, self.restore = ask, same_place, impatient, restore
        self.ordered, self.careful, self.bound = ordered, careful, bound
        self.mutant, self.check_end, self.strict = mutant, check_end, strict

    # --- the start

    def start(self):
        s = State()
        s.ino, s.dur, s.names, s.dnames, s.pend = {0: B}, {0: B}, {"P": 0}, {"P": 0}, ()
        s.ops, s.rows, s.intent, s.pc, s.trash = (), {}, None, "run", False
        v = frozenset()
        s.rec = (v, B, (v,))  # the version last seen on disk, the bytes expected there, versions an editor may hold
        s.writers = tuple((kind, mode, "idle", None, None, None) for kind, mode in self.writers)
        s.edits, s.kills, s.cuts = self.n_edits, self.n_kills, self.n_cuts
        s.live, s.saw, s.kept, s.snap, s.restored = set(), (), (), None, False
        s.last = None
        return s

    # --- files

    def new(self, s, content):
        i = max([*s.ino, -1]) + 1
        s.ino[i], s.dur[i] = content, None
        return i

    def put(self, s, ours=True, **change):
        """One step in the names: they change together, and are durable after the next fsync of the folder."""
        for n, i in change.items():
            if i is None:
                s.names.pop(n, None)
            else:
                s.names[n] = i
        s.pend += ((ours, dict(change)),)

    def sync_names(self, s):
        for _, p in s.pend:
            for n, i in p.items():
                if i is None:
                    s.dnames.pop(n, None)
                else:
                    s.dnames[n] = i
        s.pend = ()

    def clean(self, s):
        """Forgets inodes that nothing can reach, and durability where no power fails."""
        if not s.cuts:
            s.pend, s.dnames, s.dur = (), {}, {}
        held = {*s.names.values(), *s.dnames.values(), *(w[4] for w in s.writers), *(i for _, p in s.pend for i in p.values())}
        if s.intent:
            held.add(s.intent[1])
        s.ino = {i: c for i, c in s.ino.items() if i in held}
        s.dur = {i: c for i, c in s.dur.items() if i in held}
        for i in held - {None}:
            s.ino.setdefault(i, None)
        return s

    def relabel(self, s, old, new):
        """The old file keeps its name; only what the model calls it changes."""
        swap = lambda d: {(new if n == old else n): i for n, i in d.items()}
        s.names, s.dnames, s.pend = swap(s.names), swap(s.dnames), tuple((ours, swap(p)) for ours, p in s.pend)

    def held_open(self, s, inode):
        return any(w[4] == inode for w in s.writers)

    # --- the ledger

    def commit(self, s, candidate, base, adds, removes, saved):
        """One op from a file, with the checks 1 (second half) and 2."""
        main = text(s.ops, main_version(s.ops))
        saves = sum(1 for t, _ in s.saw if t == saved)
        if not s.restored and sum(1 for op in s.ops if op[5] == saved) >= saves:
            raise Broken(f"one save gives two ops: {sorted(saved)}" if saves else
                         f"the host takes its own output for an outside edit: {sorted(saved)}")
        if not candidate:
            if adds & main:
                raise Broken(f"entered twice: {sorted(adds & main)}")
            seen = [l for t, l in s.saw if t == saved != CUT]
            older = saved in {text(s.ops, v) for v in s.rec[2] if v is not None and not self.asked(s, v)}
            typed = {x for op in s.ops if op[4] for x in op[2]} | B  # after a restored store some x came by the file
            for x in removes:
                if x in typed and not any(x in l for l in seen) and not (older and seen and not self.strict):
                    raise Broken(f"a confirmed edit is gone, and its writer never saw it: {x}")
        s.ops += ((candidate, base, frozenset(adds), frozenset(removes), False, saved),)
        self.count[candidate] += self.counting
        return base | {len(s.ops) - 1}

    def take_in(self, s, c, version, known):
        """The intake of the text c found where `version` was expected. Returns the version it gives, and
        what that is: "ask" for a candidate, "same" if the notebook has the text already, else "edit"."""
        main, gap = main_version(s.ops), None in known
        texts = {v: text(s.ops, v) for v in {main, version, *known} - {None}}
        newer = {t for v, t in texts.items() if v > version} | {texts[main]}
        if c in newer and self.mutant != "no-adopt":
            return (main if texts[main] == c else version), "same"
        there = [v for v, t in texts.items() if t == c]
        if there and all(self.asked(s, v) for v in there) and self.mutant != "a-candidate-is-a-return":
            return min(there, key=sorted), "ask"  # that candidate is there already: no op, and P is published again
        base, ask = version, False
        saved = c
        if c == CUT:
            c, ask = frozenset(), self.mutant != "cut-is-an-edit"
        elif self.mutant == "base-is-last":
            pass
        elif c not in texts.values():
            least = min(len(t ^ c) for t in texts.values())
            near = {v for v, t in texts.items() if len(t ^ c) == least}
            if self.mutant != "own-saves-are-news":  # what only this file's own saves brought, its writer knows
                near = {version if v < version and all(not s.ops[i][4] for i in version - v) else v for v in near}
            if len({texts[v] for v in near}) > 1:
                ask = True
                base = version if version in near else min(near, key=sorted)
            elif version not in near:
                base = min(near, key=lambda v: (any(s.ops[i][0] for i in v), sorted(v)))
                t = texts[base]
                brought = texts[main] - t
                clash = (c - t) & texts[main] or (t - c) - texts[main] or (self.same_place and brought and c - t)
                if clash and brought and brought <= c:  # all that the host brought shows in it
                    base = version
                elif clash:
                    ask = True
        shown = frozenset().union(*(op[5] for op in s.ops if op[5] not in (None, CUT)))
        if gap and self.mutant != "silent-when-cut" and any(op[4] and op[2] & texts[base] - c - shown for op in s.ops):
            ask = True  # it lacks what the host brought and no save has shown, and the list does not go back that far
        if self.asked(s, base):
            ask = True  # it goes on from a candidate, so it stays there
        t = text(s.ops, base)
        if (c - t) & texts[main] and self.mutant != "enter-what-is-there":
            ask = True  # at the same place the main version has gained the same text meanwhile (S2's overlap)
        return self.commit(s, ask, base, c - t, t - c, saved), "ask" if ask else "edit"

    def asked(self, s, version):
        return any(s.ops[i][0] for i in version)

    def seen(self, version, known, c, v, how):
        """The new record. A save from outside clears nothing: another program may hold an older version."""
        if how == "edit" and self.mutant == "a-save-clears-the-list":
            return v, c, (v,)
        known = known if v in known else (*known, v)
        return version if how == "ask" else v, c, self.cut(known)

    def cut(self, known):
        """The list has a bound. None in front says that it has been cut."""
        whole = tuple(v for v in known if v is not None)
        return known if len(whole) <= self.bound else (None, *whole[-self.bound:])

    # --- the host, one step at a time

    def host(self, s):
        out = []

        def step(label, f, *args):
            n = s.copy()
            n = f(n, *args) or n
            out.append((label, self.clean(n)))

        if s.pc == "down":
            step("the host starts", self.recover)
        elif s.pc == "run":
            old = [n for n in s.rows if n != "open"]
            first = [n for n in old if n in s.names and s.ino[s.names[n]] not in (s.rows[n][1], CUT)]
            if first and self.mutant not in ("old-files-later", "old-file-not-read"):
                return [m for n in first for m in self.old_file(s, n, step) or ()] or out
            for name in old:
                if name not in s.names:
                    step(f"fsync the folder, forget {name}", self.forget, name)
                else:
                    self.old_file(s, name, step)
            self.path(s, step)
        elif s.pc == "create":
            step("stage: write, fsync", self.stage)
        elif s.pc == "staged":
            step("tx: the publish is open", self.open_publish)
        elif s.pc == "open":
            if self.way == "exchange" and "P" in s.names:
                step("exchange", self.exchange)
            elif "P" in s.names:
                step("move P away", self.move_away)
            else:
                step("P is missing: move in", self.move_in)
        elif s.pc == "away":
            step("fsync the folder", self.sync_half)
        elif s.pc == "half":
            step("move in", self.move_in)
        elif s.pc == "in":
            step("fsync the folder", self.sync_in)
        elif s.pc == "synced":
            step("tx: published", self.close_publish)
        elif s.pc == "taken":
            step("tx: the record", self.second_transaction)
        return out

    def writing(self, s, inode):
        """Is a program in the middle of writing this file? The host waits for a quiet time instead."""
        return any(w[2] == "open" and w[4] == inode for w in s.writers)

    def old_file(self, s, name, step):
        inode = s.names[name]
        c, (version, expected, known) = s.ino[inode], s.rows[name]
        if self.mutant == "reads-then-asks" and (s.snap == name or c == expected):
            if s.snap != name:
                step(f"read {name}: as expected", lambda n: setattr(n, "snap", name))
            elif not self.held_open(s, inode):
                step(f"nobody has it open: delete {name}", lambda n: (setattr(n, "snap", None), self.put(n, **{name: None}))[1])
        elif c == expected or self.mutant == "old-file-not-read":
            if not self.held_open(s, inode) or not self.ask or self.mutant == "deleted-while-open":
                step(f"delete {name}", lambda n: self.put(n, **{name: None}))
        elif c != CUT or not self.writing(s, inode) or self.impatient:
            def take(n):
                n.dur[inode] = c
                base = n.rec[0] if self.mutant == "old-file-at-new-version" else version
                v, how = self.take_in(n, c, base, (base,) if base != version else known)
                n.rows[name] = self.seen(version, known, c, v, how)
                if n.rec and v not in n.rec[2]:
                    n.rec = (*n.rec[:2], self.cut((*n.rec[2], v)))
            step(f"take in {name}", take)

    def path(self, s, step):
        main = main_version(s.ops)
        if s.trash:
            if "P" in s.names:
                step("P is back: out of the trash", lambda n: setattr(n, "trash", False))
            return
        version, expected, known = s.rec
        if "P" not in s.names:
            between = any(w[2] == "away" for w in s.writers)
            if between and not self.impatient:
                return
            if text(s.ops, main) == text(s.ops, version) and expected != CUT or self.mutant == "missing-is-deleted":
                step("P is gone: to the trash", self.to_trash)
            else:
                step("P is gone: publish", self.begin)
            return
        inode = s.names["P"]
        c = s.ino[inode]
        if c != expected:
            if c == CUT and self.writing(s, inode) and not self.impatient:
                return

            def take(n):
                if self.mutant != "no-fsync-before-intake":
                    n.dur[inode] = c
                    self.sync_names(n)
                v, how = self.take_in(n, c, version, known)
                rec = self.seen(version, known, c, v, how)
                if self.mutant == "two-transactions":
                    n.pc, n.snap = "taken", rec
                else:
                    n.rec = rec
            step("take in P", take)
        elif text(s.ops, main) != c:
            step("stage: create", self.begin)

    def forget(self, s, name):
        if self.mutant != "forgotten-before-fsync":
            self.sync_names(s)
        s.rows.pop(name)

    def drop_staged(self, s, version):
        """The staged file goes, unless it was under P, was written to there, and a power failure took the
        names back but not the bytes."""
        i = s.names["G"]
        if s.ino[i] == text(s.ops, version) or self.mutant == "staged-not-read":
            self.put(s, G=None)
        else:
            self.to_old(s, "G", (version, text(s.ops, version), (*s.rec[2], version)))

    def to_trash(self, s):
        if text(s.ops, main_version(s.ops)) != text(s.ops, s.rec[0]):
            raise Broken("an edit was confirmed, was never in the file, and its document goes to the trash")
        s.trash = True

    def second_transaction(self, s):
        s.rec, s.snap, s.pc = s.snap, None, "run"

    def begin(self, s):
        self.put(s, G=self.new(s, CUT))
        s.pc = "create"

    def stage(self, s):
        i = s.names["G"]
        s.ino[i] = s.dur[i] = text(s.ops, main_version(s.ops))
        self.sync_names(s)
        s.pc, s.intent = "staged", (main_version(s.ops), i)  # kept in memory until the next step
        return s

    def open_publish(self, s):
        s.rows["open"] = s.rec
        s.pc = "open"
        if self.mutant == "no-intent":
            s.rows.pop("open")

    def exchange(self, s):
        self.put(s, P=s.names["G"], G=s.names["P"])
        s.pc = "in"
        if self.mutant == "record-before-fsync":
            self.close_publish(s)

    def move_away(self, s):
        self.put(s, O=s.names["P"], **({} if self.mutant == "hard-link" else {"P": None}))
        s.pc = "half" if self.mutant == "no-fsync-between" else "away"

    def sync_half(self, s):
        self.sync_names(s)
        s.pc = "half"

    def move_in(self, s):
        if "P" in s.names and self.mutant not in ("second-rename-replaces", "hard-link"):  # EEXIST: someone made a new P
            version, s.intent, s.pc = s.intent[0], None, "run"
            row = s.rows.pop("open")
            row = (*row[:2], (*row[2], version))
            if "O" in s.names:
                self.to_old(s, "O", row)
            self.drop_staged(s, version)
            return
        self.put(s, P=s.names["G"], G=None)
        s.pc = "in"

    def to_old(self, s, name, row):
        free = next(f"old{i}" for i in range(9) if f"old{i}" not in s.names and f"old{i}" not in s.rows)
        self.relabel(s, name, free)
        s.rows[free] = row

    def sync_in(self, s):
        self.sync_names(s)
        s.pc = "synced"

    def close_publish(self, s):
        version = s.intent[0]
        row = s.rows.pop("open", s.rec)
        if version not in row[2] and self.mutant != "the-row-does-not-know-N":
            row = (*row[:2], (*row[2], version))
        for name in ("G", "O"):
            if name in s.names:
                self.to_old(s, name, row)
        s.rec = (version, text(s.ops, version), self.cut((*s.rec[2], version)))
        s.intent, s.pc = None, "run"

    def recover(self, s):
        """What the durable rows and the names say, and nothing else."""
        s.pc = "run"
        if "open" not in s.rows:  # no publish was open
            s.intent = None
            for name in [n for n in ("G", "O") if n in s.names]:
                if s.restored:  # the rows are older than the folder: nothing here is known to be ours
                    s.kept += (name,)
                    self.relabel(s, name, f"kept{len(s.kept)}")
                else:
                    self.put(s, **{name: None})
            return
        version, staged = s.intent
        if self.way == "exchange" and "G" in s.names:
            moved = s.names["G"] != staged
            if self.mutant == "bytes-decide":
                moved = s.ino[s.names["G"]] != text(s.ops, version)
            if moved:
                s.pc = "in"
                return
        elif "O" in s.names:
            s.pc = "away" if "G" in s.names else "in"
            return
        elif "G" not in s.names:
            s.pc = "in"
            return
        s.intent = None
        s.rows.pop("open")
        self.drop_staged(s, version)

    # --- everyone else

    def outside(self, s):
        out = []
        for i, (kind, mode, at, loaded, fd, want) in enumerate(s.writers):
            def step(label, f, i=i):
                n = s.copy()
                new = f(n)
                n.writers = (*n.writers[:i], new, *n.writers[i + 1:])
                out.append((f"writer {i} ({kind}): {label}", self.clean(n)))

            def over(n, inode):
                """A program outside overwrites or removes this file's text itself."""
                if inode is not None and sum(1 for x in n.names.values() if x == inode) <= 1:
                    n.live.discard(n.ino[inode])

            def removed(n, inode):
                """The file went by a program outside: what others still write into it is not ours to keep."""
                if inode not in n.names.values():
                    n.writers = tuple((*w[:2], "done", None, None, None) if w[4] == inode and w[4] is not None else w
                                      for w in n.writers)

            def saved(n, t, inode):
                if self.careful:  # this program calls fsync itself
                    n.dur[inode] = t
                    self.sync_names(n)
                n.live.add(t)
                n.saw += ((t, loaded),)
                n.last = t

            def again(t):
                """Done, or once more from what it has on the screen: its own text goes, another comes."""
                if mode == "same":
                    return (kind, "add", "loaded", loaded, None, t)
                if mode != "twice":
                    return (kind, mode, "done", None, None, None)
                return (kind, "add", "loaded", t, None, (t - {f"u{i}"}) | {f"w{i}"})

            here = s.names.get("P")
            if at == "idle" and here is not None and s.ino[here] != CUT:
                t = s.ino[here]
                want_ = {"add": t | {f"u{i}"}, "twice": t | {f"u{i}"}, "same": t | {f"u{i}"},
                         "none": t, "del": t - {x for x in t if x[0] == "x"},
                         "both": (t | {f"u{i}"}) - {x for x in t if x[0] == "x"},
                         "main": text(s.ops, main_version(s.ops)), "rm": None}[mode]
                if want_ != t or mode == "none":
                    step("loads", lambda n: (kind, mode, "loaded", t, here if kind == "late" else None, want_))
            elif at == "loaded" and mode == "rm":
                def remove(n):
                    was = n.names.get("P")
                    over(n, was)
                    if "P" in n.names:
                        self.put(n, False, P=None)
                    removed(n, was)
                    return (kind, mode, "done", None, None, None)
                step("deletes P", remove)
            elif at == "loaded" and kind == "rename":
                def replace(n):
                    was = n.names.get("P")
                    over(n, was)
                    self.put(n, False, P=self.new(n, want))
                    saved(n, want, n.names["P"])
                    removed(n, was)
                    return again(want)
                step("renames its file over P", replace)
            elif at == "loaded" and kind == "vim":
                def away(n):
                    was = n.names.get("P")
                    over(n, was)
                    if "P" in n.names:
                        self.put(n, False, P=None)
                    removed(n, was)
                    return (kind, mode, "away", loaded, None, want)
                step("moves P to its backup", away)
            elif at in ("loaded", "away"):
                def truncate(n):
                    f = fd if kind == "late" else n.names.get("P")
                    if f is None:
                        f = self.new(n, CUT)
                        self.put(n, False, P=f)
                    else:
                        over(n, f)
                    n.ino[f] = CUT
                    n.saw += ((CUT, loaded),)
                    n.last = None
                    return (kind, mode, "open", loaded, f, want)
                step("opens and truncates", truncate)
            elif at == "open":
                def write(n):
                    over(n, fd)
                    n.ino[fd] = want
                    saved(n, want, fd)
                    return again(want)
                step("writes all", write)
                step("dies half way", lambda n: (kind, mode, "done", None, None, None))
        if s.edits and not s.trash:
            n = s.copy()
            n.edits -= 1
            n.ops += ((False, main_version(n.ops), frozenset({f"x{self.n_edits - n.edits}"}), frozenset(), True, None),)
            out.append(("an edit is confirmed in the app", n))
        return out

    def faults(self, s):
        out = []
        if s.kills and s.pc != "down":
            n = s.copy()
            n.kills -= 1
            self.stop(n)
            out.append(("the host is killed", self.clean(n)))
        if self.restore and s.snap is None and not s.restored and s.pc == "run":
            n = s.copy()
            n.snap = (n.ops, n.rec, tuple(sorted(n.rows.items())))
            out.append(("a backup of the store", n))
        if self.restore and s.snap and not s.restored:
            n = s.copy()
            self.stop(n)
            n.ops, n.rec, rows = n.snap
            n.rows, n.snap, n.restored, n.trash, n.intent = dict(rows), None, True, False, None
            for name in [x for x in n.names if x.startswith("old") and x not in n.rows]:
                n.kept += (name,)
                self.relabel(n, name, f"kept{len(n.kept)}")
            n.live = {t for t in n.live if self.found(n, t)}
            out.append(("the store is restored from it", self.clean(n)))
        if s.cuts:
            sets = [range(len(s.pend) + 1)] if self.ordered else [(0, 1)] * len(s.pend)
            for pick in product(*sets):
                if not self.ordered and any(pick[j] and not pick[i] and not s.pend[j][0]
                                            and s.pend[i][1].keys() & s.pend[j][1].keys()
                                            for j in range(len(pick)) for i in range(j)):
                    continue  # assumed: a program's change of a name does not overtake what happened to the name before
                chosen = s.pend[:pick[0]] if self.ordered else [p for p, x in zip(s.pend, pick) if x]
                base = s.copy()
                base.names, base.pend = dict(s.dnames), tuple(chosen)
                self.sync_names(base)
                base.names = dict(base.dnames)
                loose = [i for i in set(base.names.values()) if s.ino[i] != s.dur[i]]
                for contents in product(*[{s.dur[i] if s.dur[i] is not None else CUT, s.ino[i], CUT} for i in loose]):
                    n = base.copy()
                    n.ino.update(zip(loose, contents))
                    n.saw += tuple((CUT, None) for c in contents if c == CUT)
                    n.dur = dict(n.ino)
                    n.cuts -= 1
                    n.last = None
                    self.stop(n)
                    n.writers = tuple((*w[:2], "done", None, None, None) if w[2] != "idle" else w for w in n.writers)
                    durable = {s.dur[i] for i in s.dnames.values()}
                    n.live = {t for t in n.live if self.found(n, t) or t in durable}
                    out.append(("the power fails", self.clean(n)))
        return out

    def stop(self, s):
        if "open" not in s.rows and self.mutant != "no-intent":
            s.intent = None
        s.pc = "down"
        if self.mutant == "two-transactions":
            s.snap = None

    # --- the checks

    def found(self, s, t):
        if any(s.ino[i] == t for i in s.names.values()):
            return True
        return any(text(s.ops, frozenset(op[1] | {i})) == t for i, op in enumerate(s.ops)) or t == B \
            or text(s.ops, main_version(s.ops)) == t or any(text(s.ops, v) == t for v in s.rec[2] if v is not None)

    def check(self, s):
        for t in s.live:
            if not self.found(s, t):
                raise Broken(f"a saved text is gone: {sorted(t)}")

    def finishes(self, s):
        """Checks 3 and 4: the others stop where they are, and the host goes on alone."""
        s = s.copy()
        s.writers = tuple((*w[:2], "done", None, None, None) for w in s.writers)
        s.edits = s.kills = s.cuts = 0
        s = self.clean(s)
        for _ in range(90):
            moves = self.host(s)
            if not moves:
                break
            s = moves[0][1]
            self.check(s)
        else:
            raise Broken("the host does not come to an end")
        main = text(s.ops, main_version(s.ops))
        if s.last and not any(op[4] for op in s.ops) and len(s.writers) == 1 and main != s.last:
            raise Broken(f"nobody else wrote, and the notebook has not what was saved last: {sorted(main)}")
        if s.trash:
            pass
        elif "P" not in s.names or s.ino[s.names["P"]] != main:
            raise Broken(f"P is not the main version in the end")
        if s.intent or [n for n in s.names if n != "P" and not n.startswith("kept")]:
            raise Broken(f"left over: {sorted(s.names)}")

    def run(self, limit=3_000_000):
        first, self.count, self.counting = self.clean(self.start()), [0, 0], 0
        todo, seen = deque([first]), {first.key(): None}
        while todo:
            s = todo.popleft()
            k = s.key()
            try:
                self.check(s)
                self.counting = 0
                if self.check_end:
                    self.finishes(s)
                self.counting = 1
                moves = self.host(s) + self.outside(s) + self.faults(s)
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


place, rename, vim, late = (("place", "add"),), (("rename", "add"),), (("vim", "add"),), (("late", "add"),)
RUNS = {}
for w in ("exchange", "two renames"):
    RUNS |= {
        f"{w}: saves in place twice, 2 edits": dict(way=w, writers=place * 2, edits=2),
        f"{w}: an editor saves twice, alone": dict(way=w, writers=(("place", "twice"),), edits=0, kills=1),
        f"{w}: an editor saves the same text twice, 2 edits": dict(way=w, writers=(("place", "same"),), edits=2),
        f"{w}: the same, in the same place of the text": dict(way=w, writers=(("place", "same"),), edits=2, same_place=True),
        f"{w}: an editor saves what it loaded, and one more, 2 edits": dict(way=w, writers=(("place", "none"), ("rename", "add")), edits=2),
        f"{w}: an editor saves twice, 2 edits": dict(way=w, writers=(("place", "twice"),), edits=2),
        f"{w}: saves in place, 3 edits, a list of one version": dict(way=w, writers=place, edits=3, bound=1),
        f"{w}: saves in place, 2 edits, 2 kills": dict(way=w, writers=place, edits=2, kills=2),
        f"{w}: one renames, one saves in place, 1 kill": dict(way=w, writers=rename + place, edits=1, kills=1),
        f"{w}: Vim's way, 2 edits, 1 kill": dict(way=w, writers=vim, edits=2, kills=1),
        f"{w}: holds the old file and writes late, 2 edits, 1 kill": dict(way=w, writers=late, edits=2, kills=1),
        f"{w}: late and in place": dict(way=w, writers=late + place, edits=1),
        f"{w}: deletes the app's text, stale or not, 1 kill": dict(way=w, writers=(("rename", "del"),), edits=2, kills=1),
        f"{w}: deletes and adds, and one more": dict(way=w, writers=(("place", "both"), ("rename", "add")), edits=2),
        f"{w}: writes the main version's text, and one more": dict(way=w, writers=(("rename", "main"), ("place", "add")), edits=2, kills=1),
        f"{w}: the same place in the text": dict(way=w, writers=place + rename, edits=2, same_place=True),
        f"{w}: a host that does not wait for the end of a write": dict(way=w, writers=place + vim, edits=1, impatient=True),
        f"{w}: deletes the file, and one saves": dict(way=w, writers=(("place", "rm"), ("place", "add")), edits=1, kills=1),
        f"{w}: the power fails, in place": dict(way=w, writers=place, edits=2, cuts=1),
        f"{w}: the power fails, renames": dict(way=w, writers=rename, edits=2, cuts=1, ordered=False),
        f"{w}: the power fails, writers that fsync": dict(way=w, writers=rename + place, edits=1, cuts=1, ordered=False, careful=True),
        f"{w}: a restored store": dict(way=w, writers=place, edits=2, restore=True, check_end=False),
    }
E, T = "exchange", "two renames"
MUTANTS = {
    "the base is always the last version": dict(mutant="base-is-last", writers=place, edits=1),
    "an old file is deleted unread": dict(mutant="old-file-not-read", writers=place, edits=1),
    "an old file is deleted while it is open": dict(mutant="deleted-while-open", writers=late, edits=1),
    "a candidate's text, saved again, counts as an older text": dict(mutant="a-candidate-is-a-return", writers=(("place", "same"),), edits=2, same_place=True),
    "an old file is read first, and then the host asks": dict(mutant="reads-then-asks", writers=late, edits=1),
    "an old file's text is an edit of the new version": dict(mutant="old-file-at-new-version", writers=place, edits=1),
    "no durable note before the exchange": dict(mutant="no-intent", writers=(), edits=2, kills=1),
    "after a power failure the bytes decide, not the inode": dict(mutant="bytes-decide", writers=place, edits=1, cuts=1),
    "the record goes ahead before the fsync": dict(mutant="record-before-fsync", writers=(), edits=1, cuts=1),
    "taken in without an fsync of the file": dict(mutant="no-fsync-before-intake", writers=rename, edits=1, cuts=1),
    "op and record in two transactions": dict(mutant="two-transactions", writers=place, edits=2, kills=1),
    "text that is there already is entered": dict(mutant="enter-what-is-there", writers=(("rename", "main"),), edits=3),
    "what the file's own saves brought counts as news": dict(mutant="own-saves-are-news", writers=(("place", "twice"),), edits=0),
    "no fsync between the renames": dict(way=T, mutant="no-fsync-between", writers=rename, edits=1, cuts=1, ordered=False, careful=True),
    "the second rename replaces": dict(way=T, mutant="second-rename-replaces", writers=rename, edits=1),
    "a hard link and a rename over P": dict(way=T, mutant="hard-link", writers=rename, edits=1),
    "the staged file is dropped unread after a power failure": dict(mutant="staged-not-read", writers=place, edits=1, cuts=1),
    "an old file is forgotten before the fsync": dict(mutant="forgotten-before-fsync", writers=(), edits=1, cuts=1),
    "a save from outside clears the list of versions": dict(mutant="a-save-clears-the-list", writers=place * 2, edits=1),
    "a short file is an edit": dict(mutant="cut-is-an-edit", writers=place, edits=0),
    "a missing file is always a deletion": dict(mutant="missing-is-deleted", writers=(("place", "rm"),), edits=1),
    "the list was cut, and nobody is asked": dict(mutant="silent-when-cut", writers=place, edits=2, bound=1),
    "(limit) the list was cut, and another program's save showed the new text": dict(writers=place * 2, edits=2, bound=1),
    "(limit) a program saves an old buffer unchanged": dict(strict=True, writers=(("place", "none"),), edits=1),
    "(limit) a program saves its text once more after the host's edit": dict(strict=True, writers=(("place", "same"),), edits=1),
    "(limit) nobody can be asked, and a writer outlasts the time": dict(ask=False, writers=late, edits=1),
}

# Rules that keep nothing safe: without them the host only asks more often. Compared by what it asks.
SPARING = {
    "a text that the notebook has is no edit": ("no-adopt", dict(writers=(("rename", "main"),), edits=1)),
    "the old files are read before P": ("old-files-later", dict(writers=place * 2, edits=1)),
    "an old file's row knows what displaced it": ("the-row-does-not-know-N", dict(writers=(("rename", "main"),), edits=2)),
}


def main():
    wanted, bad = sys.argv[1:], 0
    pick = lambda d: {k: v for k, v in d.items() if not wanted or any(w in k for w in wanted)}
    if wanted != ["mutants"]:
        print("| | Run | States | Steps that enter an edit | Steps that ask | Time |\n|---|---|---|---|---|---|")
    for name, args in ({} if wanted == ["mutants"] else pick(RUNS)).items():
        t = time.time()
        model = Model(**args)
        n, broken, path = model.run()
        print(f"| {'**fails**' if broken else 'holds'} | {name} | {n:,} | {model.count[0]:,} | {model.count[1]:,} "
              f"| {time.time() - t:.0f} s |", flush=True)
        if broken:
            bad += 1
            print(f"       {broken}\n       " + "\n       ".join(path))
    print()
    for name, args in (MUTANTS if wanted == ["mutants"] else pick(MUTANTS)).items():
        n, broken, path = Model(**args).run()
        ok = broken and broken != "TOO LARGE"
        bad += not ok
        print(f"{'caught' if ok else 'MISSED'} {n:>9,}  {name}: {broken}; {len(path)} steps", flush=True)
    if not wanted or wanted == ["mutants"]:
        print()
        for name, (mutant, args) in SPARING.items():
            with_, without = Model(**args), Model(mutant=mutant, **args)
            ends = with_.run()[1], without.run()[1]
            bad += bool(ends[0] or ends[1] or with_.count[1] >= without.count[1])
            print(f"spares  {name}: {with_.count[1]} steps that ask with it, {without.count[1]} without; {ends}", flush=True)
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
