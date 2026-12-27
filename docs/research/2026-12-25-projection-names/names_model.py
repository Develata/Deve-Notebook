"""Which file is which document? The rule of docs/work/3-names.md, against renames, swaps, saves and kills.

The folder has two or three documents and one directory. Between any two steps of the host, programs outside may
rename, swap, copy, save in place or by a new file, as Vim does or as a sync tool does; the app may rename, move, swap,
edit or delete; and the host may be killed. A text is the set of the edits in it. The model of a publish
(../2026-12-24-projection-publish) shows how one file is replaced; here that is three steps: the transaction that names
the staged file, the exchange, and the transaction after it.

What is checked
  LOST     A save that nobody outside has overwritten or removed is in a file or in the ledger, after every step.
  MIXED    At the end each file that the host had recorded for a document, and that lies under a document's path,
           is still the file of that document, and it is in no other one.
  END      If all others stop, the host comes to rest: every document that is not in the trash has one file with its
           text, every document's file belongs to one, and no document whose file is there is in the trash.
  NEW      No document is made for a file that a document had, and none for the host's own file.
  MARK     If a rename of the host was interrupted, and a file is taken for the document's that has nothing of it, and
           not the text of its record either, the document has a mark.
  DELETED  A document that was deleted in the app is in the trash in the end.
  ASKED    The user is asked once for what one scan found, however many transactions it takes, also across a kill.

In a folder without identity (`identity=False`) a file is known by its text and its path alone. MIXED and NEW cannot hold
there for a file that was renamed and changed. What is checked instead:
  OWN      A file that has, whole, the text that the host wrote or was writing for a document without a file, as the only
           one, is not taken for another document's. And a document whose file lies at its path with its text keeps it.

Run: python3 -I names_model.py [random walks]. Exit 0: all runs hold and all controls are caught.
"""
import multiprocessing
import random
import sys
import time
from collections import deque, namedtuple

# A document or directory in the ledger: its directory (None: the root), its name, its text; in the trash or not
Node = namedtuple("Node", "dir name text trash")
# What the host last saw of its file: directory, name in the folder, which file, its text; the place in the
# ledger for which that name was chosen, None if somebody else chose it; how often it was missing; and the rename that
# the host has begun: the new directory and name, and the place in the ledger that they are for; and the file that it has
# staged for a publish that is open, with its text; and the size and the times that the file had when its text was read, for
# which the text itself stands here, since each change shows in them. None: the text is still to be read. `gone`: a scan
# has put the document into the trash because the file was missing, and nobody in the app has
Rec = namedtuple("Rec", "dir name file text wanted missed to staged due stat gone", defaults=(None, None, None, None, False))
IDLE = "nothing to do"


def is_document(name):
    return not name.endswith("~") and not name.startswith(".")


class Broken(Exception):
    pass


class State:
    """`dirs` {directory: {name: file}}, None is the root; a directory's number is its file. `text` {file: text}."""
    __slots__ = "dirs text turns nodes recs old pc seen owner live budget next marks yes asked deleted".split()

    def copy(self):
        s = State.__new__(State)
        for f in State.__slots__:
            v = getattr(self, f)
            setattr(s, f, v.copy() if type(v) in (dict, set) else v)
        s.dirs = {d: dict(e) for d, e in self.dirs.items()}
        return s

    def key(self):
        number = {None: None}

        def n(i):
            return number.setdefault(i, len(number))
        nodes = tuple((k, v) for k, v in sorted(self.nodes.items()))
        recs = tuple((k, *r[:2], n(r.file), *r[3:7], n(r.staged), r.due, r.stat, r.gone) for k, r in sorted(self.recs.items()))
        dirs = tuple((n(d), tuple((x, n(i)) for x, i in sorted(e.items()))) for d, e in sorted(self.dirs.items(), key=lambda x: (x[0] is not None, x[0])))
        old = tuple(sorted((x, k, n(i)) for x, (k, i) in self.old.items()))
        seen = self.seen and tuple(tuple(sorted(((n(d), turn - self.turns, tuple(sorted((x, n(i), t) for x, i, t in e))) for d, turn, e in one), key=repr)) for one in self.seen)
        files = tuple((j, self.text.get(i), self.owner.get(i)) for i, j in number.items())
        return hash((nodes, recs, dirs, old, seen, files, self.pc, frozenset(self.live), self.budget, frozenset(self.marks), self.yes, self.asked, self.deleted))

    # the folder, for anybody

    def new(self, text, owner=None):
        self.next += 1
        self.text[self.next] = text
        self.owner[self.next] = owner
        return self.next

    def put(self, d, name, i):
        self.dirs[d][name] = i
        self.turns += 1

    def take(self, d, name):
        self.turns += 1
        return self.dirs[d].pop(name)

    def files(self):
        return [(d, x, i) for d, e in self.dirs.items() for x, i in e.items() if i not in self.dirs]

    def sweep(self):
        used = {i for e in self.dirs.values() for i in e.values()} | {i for _, i in self.old.values()} | {i for r in self.recs.values() for i in (r.file, r.staged)}
        used |= {i for one in self.seen or () for _, _, e in one for _, i, _ in e}
        self.text = {i: t for i, t in self.text.items() if i in used}
        self.owner = {i: t for i, t in self.owner.items() if i in used}


class Model:
    def __init__(self, docs="ab", folder=False, outside=2, app=0, kills=0, acts=None, broken=None, identity=True, portion=None):
        self.docs, self.folder, self.budgets, self.acts, self.broken = docs, folder, (outside, app, kills), acts, broken
        self.identity, self.portion = identity, portion  # `portion`: how many names one transaction may change

    def start(self):
        s = State()
        s.dirs, s.text, s.turns, s.nodes, s.recs, s.old, s.pc, s.seen, s.owner, s.live, s.next, s.marks = {None: {}}, {}, 0, {}, {}, {}, "rest", None, {}, set(), 0, set()
        s.budget, s.yes, s.asked, s.deleted = self.budgets, False, False, frozenset()
        for k in self.docs:
            i = s.new(frozenset({k.upper()}), k)
            s.put(None, k, i)
            s.nodes[k] = Node(None, k, s.text[i], False)
            s.recs[k] = Rec(None, k, i, s.text[i], (None, k), 0, stat=s.text[i])
        if self.folder:
            d = s.new(None)
            s.put(None, "d", d)
            s.dirs[d] = {}
            i = s.new(frozenset({"C"}), "c")
            s.put(d, "c", i)
            s.nodes |= {"D": Node(None, "d", None, False), "c": Node("D", "c", s.text[i], False)}
            s.recs |= {"D": Rec(None, "d", d, None, (None, "d"), 0), "c": Rec("D", "c", i, s.text[i], ("D", "c"), 0, stat=s.text[i])}
        return s

    # --- the host

    def listing(self, s):
        return tuple((d, s.turns if self.broken != "one listing is enough" else 0, tuple((x, i, s.text.get(i)) for x, i in sorted(e.items())))
                     for d, e in s.dirs.items())

    def host(self, s):
        n = s.copy()
        if s.pc == "rest":
            for x, (k, i) in s.old.items():  # on its way under a name in old/
                return self.arrive(n, x, k, i)
            n.pc, n.seen = "listed", (self.listing(s)[:1],)
            return "lists the root", n
        if s.pc == "listed":
            rest = [e for e in self.listing(s) if e[0] is not None and any(e[0] == i for _, i, _ in s.seen[-1][0][2])]
            one = (*s.seen[-1], *rest)
            n.seen = (*s.seen[:-1], one)
            if len(n.seen) == 2 or self.broken == "one listing is enough":
                n.pc = "decide" if len(set(n.seen)) == 1 else "rest"
                n.seen = n.seen[:1] if n.pc == "decide" else None
                return "lists the directories" + ("" if n.pc == "decide" else "; the two listings differ"), n
            n.pc = "again"
            return "lists the directories", n
        if s.pc == "again":
            n.pc, n.seen = "listed", (*s.seen, self.listing(s)[:1])
            return "lists the root once more", n
        if s.pc != "decide":
            return self.read(n)
        n.pc, n.seen = "rest", None
        if self.portion:
            many = self.decide(s.copy(), s.seen[0], None)[2]
            if many > self.portion and not s.yes:
                if s.asked:
                    raise Broken("the user is asked again for what was answered")
                n.yes = n.asked = True
                return "the folder is halted; the user says that the files are right", n
        done, texts, _ = self.decide(n, s.seen[0], self.portion)
        if self.portion:  # the answer goes with the scan that leaves nothing for a later one
            n.yes = s.yes and (many > self.portion or "is missing" in done and self.broken != "the answer goes when a file is missing once") and (
                self.broken != "the answer goes with the first portion")
        if not self.identity:
            home = {}  # what the documents outside the trash have at the paths of their records, unless two have the same
            root = {x: i for x, i, _ in s.seen[0][0][2]}
            for d, _, e in s.seen[0]:
                for x, i, t in e:
                    here = [k for k, r in s.recs.items() if not r.gone and r.name == x and t is not None and t in (r.text, r.due)
                            and d == (None if r.dir is None else root.get(s.recs[r.dir].name, "?"))]
                    home |= {here[0]: i} if len(here) == 1 and not s.nodes[here[0]].trash else {}
            if any(n.recs[k].file != i or n.recs[k].missed for k, i in home.items()):
                raise Broken("a file that lies where it was, with the text that it had, is taken for another document's")
        for k, r in s.recs.items():
            if k not in n.recs:
                continue
            i = n.recs[k].file
            if r.to and i not in (r.file, r.staged) and k.upper() not in n.text.get(i, k.upper()) and n.text.get(i) != r.text and k not in n.marks:
                raise Broken("a stranger's file is taken for the document's, and nothing says so")
            for o, q in n.recs.items() if self.identity else ():
                if o != k and q.file in (r.file, r.staged) and (o not in s.recs or q.file != s.recs[o].file):
                    raise Broken(f"the file of {k} is taken for the one of {o}")
            if not self.identity and s.nodes[k].text is not None and n.recs[k].missed and not s.nodes[k].trash:
                saw = {i: t for _, _, e in s.seen[0] for x, i, t in e if is_document(x)}
                mine = [i for i, t in saw.items() if t in (r.text, r.due)]
                others = [(q, s.recs[o]) for o, q in n.recs.items() if o != k and o in s.recs]
                shared = any({r.text, r.due} & {q.text, q.due} - {None} for o, q in s.recs.items() if o != k)
                if len(mine) == 1 and not shared and any(q.file == mine[0] != was.file and saw[mine[0]] not in (was.text, was.due) for q, was in others):
                    raise Broken(f"what the host wrote for {k} is taken for an edit of another document")
        if texts:
            n.pc = ("texts", texts)
        if done:
            return f"tx: {done}", n
        return self.read(n) if texts else self.project(n) or (IDLE, n)

    def read(self, s):
        """The text of one file, if its document's record has another one: a transaction of its own."""
        k, *rest = s.pc[1]
        s.pc = ("texts", tuple(rest)) if rest else "rest"
        r = s.recs[k]
        home = None if r.dir is None else s.recs[r.dir].file
        if s.dirs.get(home, {}).get(r.name) != r.file:
            return f"the file of {k} is not there any more", s
        t = s.text[r.file]
        s.nodes[k], s.recs[k] = s.nodes[k]._replace(text=s.nodes[k].text | t), r._replace(text=t, stat=t)
        return f"tx: {k} is edited", s

    def decide(self, s, listing, portion):
        """The whole set of files against the whole set of records, in one transaction: names, and which file is whose.
        What changed, the documents whose text is to be read, and how many names of nodes that were there have changed.
        With a `portion` no more than that go into it, and the next scan finds the rest."""
        said, texts, many, room = [], [], 0, portion or 99
        names = {None: None}  # directory's file -> node
        at = {}  # node -> (file's directory, name, file, text)
        entries = {(d, x): (i, t) for d, _, e in listing for x, i, t in e if is_document(x)}
        isdir = {d for d, _, _ in listing}
        free = {k: v for k, v in entries.items() if v[0] not in isdir}
        # directories: by which one it is, then by the path
        kinds = [k for k in s.recs if s.nodes[k].text is None]
        for k in kinds:
            r = s.recs[k]
            here = [(p, i) for p, (i, _) in entries.items() if i in isdir and (i == r.file) and self.identity] or [
                (p, i) for p, (i, _) in entries.items() if i in isdir and p == (None, r.name) and (not self.identity or all(q.file != i for q in s.recs.values()))]
            if here:
                (d, x), i = here[0]
                names[i] = k
                if x != r.name:
                    many, room = many + 1, room - 1
                    if room < 0:
                        continue
                    said.append(f"directory {k} is now {x}")
                    if s.nodes[k][:2] == r.wanted:
                        s.nodes[k] = s.nodes[k]._replace(name=x)
                    r = r._replace(wanted=(None, x) if s.nodes[k].name == x else None)
                elif i != r.file:
                    said.append(f"directory {k} is another one")
                s.recs[k] = r._replace(name=x, file=i, missed=0)
        for (d, x), (i, _) in entries.items():
            if i in isdir and i not in names:
                room -= 1
                if room < 0:
                    continue
                k = f"D{len(s.nodes)}"
                names[i] = k
                s.nodes[k], s.recs[k] = Node(None, x, None, False), Rec(None, x, i, None, (None, x), 0)
                said.append(f"a new directory {x}")
        where = {k: i for i, k in names.items()}
        docs = [k for k in s.recs if s.nodes[k].text is not None]

        def match(k, p):
            i, t = free.pop(p)
            at[k] = (p[0], p[1], i, t)

        def by_own_text():
            """In place of `by_file` where a file has no identity: the text of the record, or of the staged file. First at
            the path of the record, then anywhere if this is the only pair. Documents in the trash come last."""
            last = [] if self.broken == "the trash does not come last" else [k for k in docs if s.recs[k].gone]
            order = [k for k in docs if k not in last] + last
            own = {k: {s.recs[k].text} | ({s.recs[k].due} if self.broken != "the text of the staged file does not count" else set()) for k in docs}
            for k in order:
                home = (where.get(s.recs[k].dir, "?"), s.recs[k].name)
                if home in free and free[home][1] in own[k]:
                    match(k, home)
            for k in order:
                mine = [p for p, (_, t) in free.items() if t in own[k]]
                if k not in at and len(mine) == 1 and not any(free[mine[0]][1] in own[o] for o in docs if o != k and o not in at and (o not in last or k in last)):
                    match(k, mine[0])

        def by_file():
            for at_home in (True, False) if self.broken != "a hard link's home is not kept for it" else (False,):
                for k in docs:
                    ours = {s.recs[k].file, s.recs[k].staged if self.broken != "the row does not name the staged file" else None}
                    mine = [p for p, (i, _) in free.items() if i in ours]
                    home = (where.get(s.recs[k].dir, "?"), s.recs[k].name)
                    if k not in at and (home in mine or mine and not at_home):
                        match(k, home if home in mine else min(mine, key=repr))

        def by_path():
            for k in docs:
                r, node = s.recs[k], s.nodes[k]
                paths = [(where.get(r.dir, "?"), r.name)]
                if r.to and self.broken != "only the path in the record":
                    paths.append((where.get(r.to[0], "?"), r.to[1]))
                for p in paths:
                    taken = any(o != k and (where.get(q.dir, "?"), q.name) == p for o, q in s.recs.items()) and p != (where.get(r.dir, "?"), r.name)
                    if k not in at and p in free and not r.gone and not taken:
                        match(k, p)
                        if r.to and self.broken != "no mark after an interrupted rename":
                            s.marks.add(k)

        def by_text():
            for k in docs:
                same = [p for p, (_, t) in free.items() if t == s.recs[k].text]
                if k not in at and len(same) == 1 and sum(1 for o in docs if o not in at and s.recs[o].text == s.recs[k].text) == 1:
                    match(k, same[0])
        for rule in (by_own_text, by_path) if not self.identity else {"the path comes first": (by_path, by_file, by_text), "no rule for the file": (by_path, by_text)}.get(self.broken, (by_file, by_path, by_text)):
            rule()
        for k, (d, x, i, t) in at.items():
            if d not in names:
                continue  # its directory waits for the next portion
            r, node, home = s.recs[k], s.nodes[k], names[d]
            if node.trash and not r.gone and self.broken != "whatever has a file leaves the trash":
                # deleted in the app, and the file is still there: it goes to old/ next, wherever it is by now
                s.recs[k] = r._replace(dir=home, name=x, file=i, missed=0, to=None, staged=None, due=None)
                continue
            if node.trash or (home, x) != (r.dir, r.name) and not (r.to and (home, x) == r.to[:2]):
                many, room = many + 1, room - 1
                if room < 0:
                    continue
            if node.trash:
                said.append(f"{k} leaves the trash")
                node = node._replace(trash=False)
            if r.to and (home, x) == r.to[:2] and self.broken != "only the path in the record":
                said.append(f"the host had renamed {k}")
                r = r._replace(dir=home, name=x, wanted=r.to[2])
            if (home, x) != (r.dir, r.name):
                if node[:2] == r.wanted:  # else the ledger renamed it too, and wins
                    node = node._replace(dir=home, name=x)
                said.append(f"{k} is now {x}")
                r = r._replace(dir=home, name=x, wanted=(home, x) if node[:2] == (home, x) else r.wanted if self.broken == "a file name without a place" else None)
            elif i != r.file:
                said.append(f"{k} has a new file")
            stat = r.stat
            if t != stat:
                texts.append(k)
                stat = t if self.broken == "nothing says that a text is to be read" else None
            if r.staged:
                said.append(f"the open publish of {k} ends")
            s.nodes[k], s.recs[k] = node, r._replace(file=i, missed=0, to=None, staged=None, due=None, stat=stat, gone=False)
        for k in docs:
            node, r = s.nodes[k], s.recs[k]
            if k in at or r.gone:
                continue
            if r.missed < 1:
                s.recs[k] = r._replace(missed=r.missed + 1)
                said.append(f"{k} is missing")
            elif node.trash:
                del s.recs[k]
                said.append(f"{k} was deleted in the app, and its file is not there: its record goes")
            elif node.text != r.text:
                said.append(f"{k} is written again")
                self.write(s, k)
            else:
                many, room = many + 1, room - 1
                if room < 0:
                    continue
                said.append(f"{k} goes to the trash")
                s.nodes[k], s.recs[k] = node._replace(trash=True), r._replace(gone=True)
        for (d, x), (i, t) in free.items():
            k = f"n{len(s.nodes)}"
            room -= 1
            if room < 0 or d not in names:
                continue
            if self.identity and s.owner.get(i) and any(r.file == i for r in s.recs.values()):
                raise Broken("a document is made for a file that another one has")
            s.nodes[k], s.recs[k] = Node(names[d], x, frozenset(), False), Rec(names[d], x, i, frozenset(), (names[d], x), 0, stat=t if self.broken == "nothing says that a text is to be read" else None)
            s.owner[i] = k
            texts.append(k)
            said.append(f"a new document {x}")
        for k, r in s.recs.items():
            if r.file in s.owner:
                s.owner[r.file] = s.owner[r.file] or k
        return "; ".join(said), tuple(texts), many

    def place(self, s, k):
        """The directory and the name that the file of k has to get, and who has them now."""
        node, r = s.nodes[k], s.recs[k]
        d = None if node.dir is None else s.recs[node.dir].file
        if d is not None and d not in s.dirs:
            return None, None, None
        return d, node.name, s.dirs[d].get(node.name)

    def other(self, s, d, x, k, file):
        """A changed name that is free, or the file's own."""
        names = [f"{x} ({k * m})" for m in range(1, 9)]
        return next(y for y in names if s.dirs[d].get(y) in (None, file))

    def write(self, s, k):
        """A publish. What lay there is an old file, which is read: the model of a publish shows how."""
        d, x, there = self.place(s, k)
        if d is None and x is None:
            return
        r = s.recs[k]
        own = r.file if self.identity or self.broken == "a number counts without identity" else None
        if there is not None and there != own:  # the document has no file, so without identity this is another one's
            x = self.other(s, d, x, k, own)
        i = s.new(s.nodes[k].text, k)
        s.put(d, x, i)
        s.recs[k] = Rec(s.nodes[k].dir, x, i, s.text[i], s.nodes[k][:2], 0, stat=s.text[i])

    def project(self, s):
        """What the ledger has and the folder has not: one name, or one text."""
        for k, r in list(s.recs.items()):
            node = s.nodes[k]
            home = None if r.dir is None else s.recs[r.dir].file
            here = s.dirs.get(home, {}).get(r.name)
            if here != r.file:
                continue  # it is not where it was: the next scan says why
            if node.trash:
                s.take(home, r.name)
                del s.recs[k]
                node_text = s.text[r.file]
                s.nodes[k] = node._replace(text=node.text | node_text)
                return f"{k} is in the trash: its file goes to old/, and what it has is read", s
            if node[:2] != r.wanted:
                d, x, there = self.place(s, k)
                if d is None and x is None:
                    continue
                if there is not None and there != r.file:
                    other = [o for o, q in s.recs.items() if q.file == there]
                    leaves = other and s.nodes[other[0]][:2] != s.recs[other[0]].wanted
                    if leaves and self.broken != "the target is replaced":
                        s.old["way"] = (k, r.file)
                        s.take(home, r.name)
                        return f"tx, and {k} makes way, by a name in old/", s
                    if self.broken == "the target is replaced":
                        s.take(home, r.name)
                        s.put(d, x, r.file)
                        return f"the file of {k} is renamed over {x}", s
                    x = self.other(s, d, x, k, r.file)
                s.recs[k] = r._replace(to=(node.dir, x, node[:2]))
                s.pc = ("begun", k)
                return f"tx: {k} is to be renamed to {x}", s
            if node.text is not None and node.text != r.text:
                shown = s.text[r.file]
                if shown != r.text:
                    continue
                s.recs[k], s.pc = r._replace(staged=s.new(node.text, k), due=node.text), ("staged", k, node.text)
                return f"tx: the publish of {k} is open, and names the staged file", s
        return None

    def named(self, s):
        """The host's rename, which replaces nothing, and the transaction after it."""
        n = s.copy()
        how, k = s.pc[:2]
        if how in ("staged", "swapped"):
            return self.publish(n, *s.pc)
        r = n.recs[k]
        to, x, place = r.to
        if how == "begun":
            home, there = (d if d is None else n.recs[d].file for d in (r.dir, to))
            if n.dirs.get(home, {}).get(r.name) != r.file or there not in n.dirs or n.dirs[there].get(x, r.file) != r.file:
                n.pc, n.recs[k] = "rest", r._replace(to=None)
                return f"tx: {k} cannot be renamed", n
            n.take(home, r.name)
            n.put(there, x, r.file)
            n.pc = ("named", k)
            return f"the file of {k} is renamed to {x}", n
        if self.broken == "the transaction asks the ledger again":
            place = n.nodes[k][:2]
        n.pc = "rest"
        n.recs[k] = r._replace(dir=to, name=x, wanted=place, to=None)
        return f"tx: the record of {k} has the new name", n

    def publish(self, s, how, k, text):
        r = s.recs[k]
        home = None if r.dir is None else s.recs[r.dir].file
        if how == "swapped":
            s.pc, s.recs[k] = "rest", r._replace(file=r.staged, text=text, staged=None, due=None, stat=text)
            return f"tx: {k} is published", s
        if s.dirs.get(home, {}).get(r.name) != r.file or s.text[r.file] != r.text:
            s.pc, s.recs[k] = "rest", r._replace(staged=None, due=None)
            return f"tx: {k} is not published", s
        s.take(home, r.name)
        s.put(home, r.name, r.staged)
        s.pc = ("swapped", k, text)
        return f"the staged file of {k} is at {r.name}", s

    def arrive(self, s, way, k, i):
        d, x, there = self.place(s, k)
        if there is not None:
            other = [o for o, q in s.recs.items() if q.file == there]
            if other and s.nodes[other[0]][:2] != s.recs[other[0]].wanted:
                o = other[0]
                e, y, taken = self.place(s, o)
                home = None if s.recs[o].dir is None else s.recs[s.recs[o].dir].file
                if taken is None and s.dirs.get(home, {}).get(s.recs[o].name) == there:
                    s.take(home, s.recs[o].name)
                    s.put(e, y, there)
                    s.recs[o] = s.recs[o]._replace(dir=s.nodes[o].dir, name=y, wanted=s.nodes[o][:2])
                    return f"the file of {o} is renamed to {y}; tx", s
            x = self.other(s, d, x, k, i)
        del s.old[way]
        s.put(d, x, i)
        s.recs[k] = s.recs[k]._replace(dir=s.nodes[k].dir, name=x, wanted=s.nodes[k][:2])
        return f"the file of {k} comes from old/ to {x}; tx", s

    def step(self, s):
        return self.named(s) if type(s.pc) is tuple and s.pc[0] != "texts" else self.host(s)

    # --- everyone else

    def others(self, s):
        out, (ext, app, kills) = [], s.budget

        def act(label, f, budget):
            if self.acts and not any(label.startswith(a) for a in self.acts):
                return
            n = s.copy()
            f(n)
            n.budget, n.asked = budget, s.asked and label == "the host is killed"
            n.live = {e for e in n.live if self.found(n, e)}
            out.append((label, n))
        if ext:
            left = (ext - 1, app, kills)
            files = [f for f in s.files() if is_document(f[1])]
            inside = [d for d in s.dirs]
            for d, x, i in files:
                def save(n, i=i):
                    e = f"s{ext}"
                    n.text[i] |= {e}
                    n.live.add(e)
                    n.turns += 1
                path = f"{'' if d is None else 'dir/'}{x}"
                act(f"saves {path} in place", save, left)

                def anew(n, d=d, x=x, i=i):
                    e = f"s{ext}"
                    n.live.add(e)
                    n.put(d, x, n.new(n.text[i] | {e}))
                act(f"saves {path} as a new file", anew, left)

                def vim(n, d=d, x=x, i=i):
                    e = f"s{ext}"
                    n.live.add(e)
                    n.put(d, x + "~", n.take(d, x))
                    n.put(d, x, n.new(n.text[i] | {e}))
                act(f"vim saves {path}, and leaves {x}~", vim, left)
                act(f"deletes {path}", lambda n, d=d, x=x: n.take(d, x), left)
                for e in inside:
                    for y in [f[1] for f in files if f[0] == e] + ["e"]:
                        if (e, y) == (d, x):
                            continue
                        to = f"{'' if e is None else 'dir/'}{y}"
                        act(f"renames {path} to {to}", lambda n, d=d, x=x, e=e, y=y: n.put(e, y, n.take(d, x)), left)
                        act(f"a sync tool renames {path} to {to}", lambda n, d=d, x=x, e=e, y=y: (n.put(e, y, n.new(n.text[n.take(d, x)]))), left)
                        act(f"copies {path} to {to}", lambda n, d=d, x=x, e=e, y=y: n.put(e, y, n.new(n.text[n.dirs[d][x]])), left)
                        if y in s.dirs[e] and x < y:
                            act(f"swaps {path} and {to}", lambda n, d=d, x=x, e=e, y=y: (n.dirs[d].update({x: n.dirs[e][y]}), n.dirs[e].update({y: i}), n.put(d, x, n.dirs[d][x])), left)
            for x, i in s.dirs[None].items():
                if i in s.dirs:
                    act(f"renames the directory {x}", lambda n, x=x: n.put(None, x + "x", n.take(None, x)), left)
        if app:
            left = (ext, app - 1, kills)
            docs = [k for k, v in s.nodes.items() if v.text is not None and not v.trash]
            held = {(v.dir, v.name) for v in s.nodes.values() if not v.trash}
            for k in docs:
                node = s.nodes[k]
                if (node.dir, "e") not in held:
                    act(f"the app renames {k} to e", lambda n, k=k: n.nodes.update({k: n.nodes[k]._replace(name="e")}), left)
                for d in [None, *(q for q, v in s.nodes.items() if v.text is None)]:
                    if d != node.dir and (d, node.name) not in held:
                        act(f"the app moves {k}", lambda n, k=k, d=d: n.nodes.update({k: n.nodes[k]._replace(dir=d)}), left)

                def edit(n, k=k):
                    e = f"app{app}"
                    n.live.add(e)
                    n.nodes[k] = n.nodes[k]._replace(text=n.nodes[k].text | {e})
                act(f"the app edits {k}", edit, left)

                def delete(n, k=k):
                    n.nodes[k], n.deleted = n.nodes[k]._replace(trash=True), n.deleted | {k}
                act(f"the app deletes {k}", delete, left)
                for o in docs:
                    if k < o:
                        a, b = s.nodes[k], s.nodes[o]
                        act(f"the app swaps {k} and {o}", lambda n, k=k, o=o, a=a, b=b: n.nodes.update({k: a._replace(dir=b.dir, name=b.name), o: b._replace(dir=a.dir, name=a.name)}), left)
            for k, v in s.nodes.items():
                if v.text is None:
                    act(f"the app renames the directory {k}", lambda n, k=k: n.nodes.update({k: n.nodes[k]._replace(name="y")}), left)
        if kills and s.pc != "rest":
            def kill(n):
                n.pc, n.seen = "rest", None
                n.recs = {k: r._replace(missed=0) for k, r in n.recs.items()}
            act("the host is killed", kill, (ext, app, kills - 1))
        return out

    # --- the checks

    def found(self, s, e):
        return any(e in s.text[i] for _, _, i in s.files()) or any(v.text and e in v.text for v in s.nodes.values()) or any(e in s.text[i] for _, i in s.old.values())

    def check(self, s):
        for e in s.live:
            if not self.found(s, e):
                raise Broken(f"the edit {e} is gone")

    def finishes(self, s, done):
        s = s.copy()
        s.budget, seen, idle = (0, 0, 0), [], 0
        for _ in range(300):
            k = s.key()
            if k in done:
                done.update(seen)
                return
            seen.append(k)
            label, s = self.step(s)
            idle += label == IDLE
            if idle == 2:  # the second scan began when nobody else did anything any more
                break
            s.sweep()
            self.check(s)
        else:
            raise Broken("the host does not come to rest")
        if self.acts and any(v.trash for v in s.nodes.values()):
            raise Broken("nobody deleted or moved a file, and a document is in the trash")
        if any(not s.nodes[k].trash for k in s.deleted):
            raise Broken("a document that was deleted in the app is back")
        have = {}
        for k, r in s.recs.items():
            node = s.nodes[k]
            if node.text is None:
                continue
            home = None if r.dir is None else s.recs[r.dir].file
            here = s.dirs.get(home, {}).get(r.name)
            if node.trash:
                if self.identity and any(i == r.file and is_document(x) for _, x, i in s.files()):
                    raise Broken(f"{k} is in the trash, and its file is there")
                continue
            if here != r.file or s.text[here] != node.text:
                raise Broken(f"{k} has no file with its text")
            if here in have:
                raise Broken(f"{k} and {have[here]} have one file")
            have[here] = k
            if (r.dir, r.name) != (node.dir, node.name) and not r.name.startswith(f"{node.name} ("):
                raise Broken(f"{k} is {node.name} in the ledger and {r.name} in the folder")
        for d, x, i in s.files():
            if is_document(x):
                if i not in have:
                    raise Broken(f"{x} belongs to no document")
                if self.identity and s.owner[i] != have[i]:
                    raise Broken(f"the file of {s.owner[i]} is now the document {have[i]}")
        done.update(seen)

    def run(self, limit=3_000_000):
        first = self.start()
        todo, seen, done = deque([first]), {first.key(): None}, set()
        while todo:
            s = todo.popleft()
            k = s.key()
            try:
                self.finishes(s, done)
                moves = [self.step(s), *self.others(s)]
                for label, n in moves:
                    self.check(n)
                    n.sweep()
                    nk = n.key()
                    if nk not in seen:
                        seen[nk] = (k, label)
                        todo.append(n)
            except Broken as e:
                path = []
                while seen[k]:
                    k, label = seen[k]
                    path.append(label)
                return len(seen), str(e), path[::-1]
            if len(seen) > limit:
                return len(seen), "TOO LARGE", []
        return len(seen), None, []

    def walk(self, seed):
        r, s, path = random.Random(seed), self.start(), []
        try:
            while any(s.budget[:2]) and len(path) < 400:
                others = self.others(s)
                own = self.step(s)
                label, s = r.choice(others) if others and r.random() < 0.35 else own
                path.append(label)
                s.sweep()
                self.check(s)
            self.finishes(s, set())
        except Broken as e:
            return str(e), path
        return None, path


def hard_links(broken=None):
    """Two documents had two names of one file. The first name was changed outside: that is its document's rename."""
    m = Model(outside=0, broken=broken)
    s = m.start()
    a = s.recs["a"]
    s.recs["b"], s.nodes["b"] = s.recs["b"]._replace(file=a.file, text=a.text, stat=a.text), s.nodes["b"]._replace(text=a.text)
    s.dirs = {None: {"b": a.file, "e": a.file}}
    m.decide(s, m.listing(s), None)
    return {k: r.name for k, r in s.recs.items()} == {"a": "e", "b": "b"} and not any(r.missed for r in s.recs.values())


SAVES = ("saves", "vim", "the app renames", "the app moves", "the app swaps", "the app edits", "the host")
RUNS = {
    "two documents, 3 changes outside": dict(outside=3),
    "two documents, 2 outside, 1 in the app, 1 kill": dict(outside=2, app=1, kills=1),
    "two documents, 1 outside, 2 in the app, 1 kill": dict(outside=1, app=2, kills=1),
    "programs only save: nothing goes to the trash": dict(docs="a", folder=True, outside=2, app=2, kills=1, acts=SAVES),
    "a directory, 2 changes outside, 1 kill": dict(docs="a", folder=True, outside=2, kills=1),
    "a directory, 1 outside, 1 in the app, 1 kill": dict(docs="a", folder=True, outside=1, app=1, kills=1),
    "no identity, 2 outside, 1 in the app, 1 kill": dict(outside=2, app=1, kills=1, identity=False),
    "no identity, a directory, 2 outside, 1 kill": dict(docs="a", folder=True, outside=2, kills=1, identity=False),
    "one name in a transaction, 2 outside, 1 in the app, 1 kill": dict(outside=2, app=1, kills=1, portion=1),
    "one name in a transaction, a directory, 2 outside, 1 kill": dict(docs="a", folder=True, outside=2, kills=1, portion=1),
}
CONTROLS = {
    "without identity, a file at the target with the record's number counts as the document's own": dict(
        broken="a number counts without identity", identity=False, walks=2_000),
    "3-B9: without identity, and the text of the staged file does not count": dict(
        broken="the text of the staged file does not count", outside=1, app=1, kills=1, identity=False),
    "without identity, a document in the trash is served before one that is not": dict(
        broken="the trash does not come last", outside=2, app=1, kills=1, identity=False),
    "a document that was deleted in the app leaves the trash, since its file is still there": dict(
        broken="whatever has a file leaves the trash", outside=0, app=1),
    "3-B10: nothing says that a text is still to be read": dict(broken="nothing says that a text is to be read", outside=2, kills=1),
    "3-B13: the user's answer goes with the first portion": dict(broken="the answer goes with the first portion", outside=3, portion=1),
    "the user's answer goes when a scan finds a file missing for the first time": dict(
        broken="the answer goes when a file is missing once", outside=2, kills=1, portion=1),
    "F15: the row of a publish does not name the staged file": dict(broken="the row does not name the staged file", outside=1, app=1, kills=1),
    "F16: no mark after an interrupted rename": dict(broken="no mark after an interrupted rename", outside=2, app=1, kills=1),
    "B17: the path comes before the file": dict(broken="the path comes first"),
    "no rule for the file, only path and text": dict(broken="no rule for the file"),
    "only the path in the record, and a kill after the host's rename": dict(broken="only the path in the record", outside=1, app=1, kills=1, acts=SAVES),
    "one listing is enough": dict(broken="one listing is enough", docs="a", folder=True, outside=2),
    "the transaction after a rename asks the ledger again": dict(broken="the transaction asks the ledger again", outside=0, app=2),
    "a file name that somebody else chose counts as chosen for the ledger's place": dict(broken="a file name without a place", outside=1, app=2),
    "the target of a rename is replaced": dict(broken="the target is replaced", outside=1, app=1),
}


def work(job):
    name, args = job
    t = time.time()
    if "walks" in args:  # too deep for a walk through all orders
        for k in range(args["walks"]):
            broken, path = Model(outside=6, app=4, kills=2, broken=args["broken"], identity=args["identity"]).walk(k)
            if broken:
                return name, k + 1, broken, path, time.time() - t
        return name, args["walks"], None, [], time.time() - t
    n, broken, path = Model(**args).run()
    return name, n, broken, path, time.time() - t


def walks(seed):
    out = []
    for k in range(seed, seed + 500):
        broken, path = Model(docs="abc"[:2 + k % 2] if k % 3 else "ab", folder=k % 3 == 0, outside=6, app=4, kills=2,
                             identity=k // 3 % 2 == 0).walk(k)
        if broken:
            out.append((k, broken, path))
    return out


def main():
    n, bad = int(sys.argv[1]) if len(sys.argv) > 1 else 80_000, 0
    with multiprocessing.get_context("fork").Pool(4) as pool:
        print("| | Run | States | Time |\n|---|---|---|---|", flush=True)
        for name, count, broken, path, t in pool.imap(work, RUNS.items()):
            print(f"| {'**fails**' if broken else 'holds'} | {name} | {count:,} | {t:.0f} s |", flush=True)
            if broken:
                bad += 1
                print(f"       {broken}\n       " + "\n       ".join(path))
        fails = [x for out in pool.imap(walks, range(0, n, 500)) for x in out]
        print(f"\n{n:,} random walks, 6 changes outside, 4 in the app, 2 kills, half of them without identity: {len(fails)} fail")
        for k, broken, path in sorted(fails, key=lambda x: len(x[2]))[:2]:
            print(f"       {k}: {broken}\n       " + "\n       ".join(path))
        right, missed = hard_links(), hard_links("a hard link's home is not kept for it")
        bad += len(fails) + (not right) + missed
        print(f"two documents, two names of one file: {'holds' if right else 'fails'}; {'MISSED' if missed else 'caught'} if no home is kept")
        for name, count, broken, path, t in pool.imap(work, CONTROLS.items()):
            ok = broken and broken != "TOO LARGE"
            bad += not ok
            print(f"{'caught' if ok else 'MISSED'} {count:>8,}  {name}: {broken}\n       " + "\n       ".join(path), flush=True)
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
