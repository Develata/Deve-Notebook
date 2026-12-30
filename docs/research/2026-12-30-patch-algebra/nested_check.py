"""Finite checks on signed inputs. Run with python3 -B nested_check.py."""
from collections import Counter
from dataclasses import dataclass
from itertools import permutations, product

MAIN, NONE, ANY = 0, None, "*"


def join(a, b):
    if a is NONE:
        return b
    if b is NONE or a == b:
        return a
    return ANY


def requirement(tag, actor):
    if tag is NONE:
        return 0
    return 1 if tag == actor else 2


def summary():
    # Actors A, B, C. Each input is a crossing control (author, level),
    # not a key. An unrelated fourth actor can also sign the promotion.
    choices = list(product("ABC", (1, 2)))
    counts = Counter()
    for n in range(7):
        for cs in product(choices, repeat=n):
            tag = NONE
            for author, level in cs:
                tag = join(tag, author if level == 1 else ANY)
            for signer in "ABCD":
                expected = max((k if a == signer else 2 for a, k in cs), default=0)
                assert requirement(tag, signer) == expected
                counts["comparisons"] += 1
    forms = (NONE, "A", "B", "C", ANY)
    for x, y, z in product(forms, repeat=3):
        assert join(x, x) == x and join(x, y) == join(y, x)
        assert join(join(x, y), z) == join(x, join(y, z))
    # Each form answers differently for some possible approving actor.
    assert len({tuple(requirement(x, a) for a in "ABC") for x in forms}) == len(forms)
    print("rights", dict(counts))


def members(mask):
    while mask:
        bit = mask & -mask
        yield bit.bit_length() - 1
        mask ^= bit


def union(sets):
    result = 0
    for s in sets:
        result |= s
    return result


def closures(parents, origin):
    """Keep original inputs. Complete the selected original line even across MAIN."""
    full, carried = [], []
    for i, p in enumerate(parents):
        past = union(full[j] for j in members(p))
        full.append(past | (1 << i))
        same = sum(1 << j for j in members(past) if origin[j] == origin[i])
        carried.append(0 if origin[i] == MAIN else
                       (1 << i) | union(carried[j] for j in members(p | same)))
    return full, carried


def check_graphs():
    counts = Counter()
    # A single source root, the last vertex. All earlier vertices can also
    # be roots by taking prefixes. Abstract DAGs, not generated legal commands.
    for n in range(1, 6):
        for parents in product(*(range(1 << i) for i in range(n))):
            for lines in product(range(3), repeat=n - 1):
                origin = lines + (1,)
                full, carried = closures(parents, origin)
                base = union(full[j] for j in members(full[-1]) if origin[j] == MAIN)
                # Independent traversal, including direct and same-origin inputs.
                todo, seen = [n - 1], 0
                while todo:
                    i = todo.pop()
                    if origin[i] == MAIN or (seen >> i) & 1:
                        continue
                    seen |= 1 << i
                    todo.extend(members(parents[i]))
                    stack = list(members(parents[i]))
                    while stack:
                        j = stack.pop()
                        if origin[i] == origin[j]:
                            todo.append(j)
                        stack.extend(members(parents[j]))
                assert seen == carried[-1]
                assert full[-1] == seen | base
                counts["graphs"] += 1
                # Drop edges implied by longer paths. Never recompute a signed
                # input set this way. The change can affect *old* charges only.
                minimal = [p & ~union(full[j] ^ (1 << j) for j in members(p)) for p in parents]
                after, loss = closures(minimal, origin)
                assert after == full
                if loss[-1] != seen:
                    assert (loss[-1] ^ seen) & ~base == 0
                    counts["changed"] += 1
                    counts["first"] = min(counts.get("first", n), n)
    assert counts["first"] == 3
    print("graphs", dict(counts))


def charges():
    # m on MAIN, u on A undoes m, MAIN r adopts A, B explicitly takes u
    # and r. The direct role of u survives even though r already contains it.
    graph, origin = (0, 1, 2, 6), (MAIN, 1, MAIN, 2)
    full, carried = closures(graph, origin)
    reduced, lost = closures((0, 1, 2, 4), origin)
    assert full == reduced and carried[-1] == 10 and lost[-1] == 8
    # A continuation of the *same* original line must keep its old control.
    assert closures((0, 1, 2, 4), (MAIN, 1, MAIN, 1))[1][-1] == 10
    # Never discount u because it is inactive, already included or imported
    # twice through a diamond. All intermediate approvals are non-transferable.
    parents = [0, 1, 2, 2, 12, 16]  # u, two forks, join, cancellation
    line = [MAIN, 1, 2, 3, 4, 4]
    for _ in range(48):
        parents.append(1 << (len(parents) - 1))
        line.append(len(line))
    full, carried = closures(parents, line)
    assert carried[-1] == full[-1] ^ 1
    # Alice owns m, u and the cancelling Revert. Both controls cross.
    for signer in "AB":
        marks = {1: "A", 5: "A"}
        tag = NONE
        for j in members(carried[-1]):
            tag = join(tag, marks.get(j))
        assert requirement(tag, signer) == (1 if signer == "A" else 2)
    # Omitting m from the target makes stopping at MAIN unsound.
    assert (full[-1] & ~carried[-1]) == 1
    print("chains", len(line), "vertices; raw roles, same origin, diamond and missing base")


def maxima(cut, past):
    return cut & ~union(past[i] for i in members(cut))


def assess(keep, refuse, acts, cut, past):
    top = maxima(cut & (keep | refuse), past)
    return bool((top & keep and top & refuse) or (acts and not top & keep))


def check_reviews():
    # K keeps x, R adopts a live refusal of x, A imports y on top of K.
    # A has R only in its evidence. If allowed, it keeps x without seeing R.
    data, known = [0, 0, 1], [0, 0, 3]
    assert not assess(5, 2, False, 7, known) and assess(5, 2, False, 7, data)
    assert known[2] & ~data[2] == 2  # stale approval must not be signed
    # Once rebased, y by itself cannot remove a live refusal. An authorized
    # cancellation can. A non-deciding point does not dominate either side.
    assert not assess(1, 6, False, 7, known)
    assert not assess(9, 6, True, 15, known + [7])
    assert assess(1, 2, False, 7, known)
    # Recompute when a release needs joint attribution. Two concurrent
    # original receipts keep x under two authors. Neither overwrites the other.
    assert maxima(3, known) == 3
    counts = Counter()
    for n in range(1, 5):
        for edges in product(*(range(1 << i) for i in range(n))):
            full, _ = closures(edges, (MAIN,) * n)
            past = [s ^ (1 << i) for i, s in enumerate(full)]
            for order in permutations(range(n)):
                if any(past[i] & ~sum(1 << j for j in order[:k]) for k, i in enumerate(order)):
                    continue
                for decisions in product(range(3), repeat=n):  # neutral, keep, refuse
                    keep = sum(1 << i for i, v in enumerate(decisions) if v == 1)
                    refuse = sum(1 << i for i, v in enumerate(decisions) if v == 2)
                    cut = frontier = 0
                    for i in order:
                        cut |= 1 << i
                        if decisions[i]:
                            frontier = (frontier & ~past[i]) | (1 << i)
                        for acts in (False, True):
                            live = {decisions[j] for j in members(frontier)}
                            disputed = live == {1, 2} or (acts and 1 not in live)
                            assert disputed == assess(keep, refuse, acts, cut, past)
                            counts["observations"] += 1
    print("disputes", dict(counts))


@dataclass(frozen=True)
class Event:
    line: int
    kind: str
    author: str
    inputs: tuple = ()
    evidence: tuple = ()
    target: int | None = None


class History:
    """One proposal character. Each event is one whole decision. Only approval
    gates are under test. Original admissions and local fork rights are inputs."""
    def __init__(self):
        self.events, self.parents, self.known, self.crossing, self.level = [], [], [], [], []
        self.full, self.carried = [], []

    def add(self, e, grant=None):
        i = len(self.events)
        direct = union(1 << j for j in e.inputs)
        known = union(self.known[j] | (1 << j) for j in e.inputs + e.evidence)
        full, carried = closures(self.parents + [direct], [x.line for x in self.events] + [e.line])
        level, crosses = 0, False
        if e.target is not None:
            j = e.target
            assert full[i] & (1 << j)
            t = self.events[j]
            if e.kind == "decline":
                assert e.line == t.line != MAIN and t.kind == "insert"
                level = 2
            elif e.kind == "undo":
                assert t.kind == "insert"
                level = 1 if e.author == t.author else 2
                crosses = e.line != t.line
            else:
                assert e.kind == "revert" and t.kind in ("decline", "undo", "revert")
                level = self.level[j] if e.author == t.author else 2
                crosses = e.line != t.line or self.crossing[j]
        if e.line == MAIN:
            assert e.kind == "receipt" and e.inputs
            source, *bases = e.inputs
            assert self.events[source].line != MAIN
            assert all(self.events[j].line == MAIN for j in bases)
            base = union(full[j] for j in bases)
            if any(self.events[j].line == MAIN for j in members(known & ~base)):
                return "review-again"
            tag = NONE
            for j in members(carried[source]):
                if self.crossing[j]:
                    tag = join(tag, self.events[j].author if self.level[j] == 1 else ANY)
            # One already authenticated grant, (ADOPT, undo level). No pooling.
            if not grant or not grant[0] or grant[1] < requirement(tag, e.author):
                return "rights"
        self.events.append(e)
        self.parents.append(direct)
        self.known.append(known)
        self.crossing.append(crosses)
        self.level.append(level)
        self.full, self.carried = full, carried
        return i

    def review(self, p, *heads):
        def state(cut):
            off = 0
            for j in reversed(list(members(cut))):
                t = self.events[j].target
                if t is not None and not (off >> j) & 1:
                    off |= 1 << t
            active = cut & ~off
            refused = any(self.events[j].kind == "decline" and self.events[j].target == p
                          for j in members(active))
            return bool(active & (1 << p)), refused

        cut = union(self.full[j] for j in heads)
        acts, refused = state(cut)
        keep = refuse = releases = hide = show = 0
        for j in members(cut):
            v = self.events[j]
            bit = 1 << j
            if v.target == p or (v.kind == "revert" and show & (1 << v.target)):
                hide |= bit
            if v.kind == "revert" and hide & (1 << v.target):
                show |= bit
            if v.kind != "receipt":
                continue
            post = self.full[j]
            new = post & ~union(self.full[k] for k in v.inputs[1:])
            if new & (show | (1 << p)):
                releases |= bit
            k, r = state(post)
            keep |= bit if k else 0
            refuse |= bit if r else 0
        disputed = assess(keep, refuse, acts, cut, self.known)
        prior = union(self.known[j] for j in members(refuse))
        solo = releases & keep & ~prior
        authors = tuple(members(solo or releases)) if acts else ()
        return acts, refused, disputed, not solo and acts, authors


def journeys():
    promote, own, any_undo = (True, 0), (True, 1), (True, 2)
    h = History()
    p = h.add(Event(1, "insert", "A"))
    k = h.add(Event(MAIN, "receipt", "B", (p,)), promote)
    u = h.add(Event(1, "undo", "A", (p,), target=p))
    # Same original line. Prior publication does not turn this into a crossing.
    back = h.add(Event(MAIN, "receipt", "B", (u, k)), promote)
    assert h.review(p, back) == (False, False, False, False, ())
    d = h.add(Event(1, "decline", "B", (p,), target=p))
    r = h.add(Event(MAIN, "receipt", "B", (d,)), promote)
    y = h.add(Event(2, "insert", "C", (k,), (r,)))
    assert h.review(p, k, r) == (False, True, True, False, ())
    assert h.add(Event(MAIN, "receipt", "B", (y, k)), any_undo) == "review-again"
    informed = h.add(Event(MAIN, "receipt", "B", (y, k, r)), promote)
    assert h.review(p, informed) == (False, True, False, False, ())
    # A same-actor crossing Undo on another line. Both weak grants fail
    # even though their union would suffice.
    c = h.add(Event(3, "undo", "A", (p,), target=p))
    f = h.add(Event(4, "fork", "C", (c,)))
    enter = Event(MAIN, "receipt", "A", (f, k))
    for grant in (promote, (False, 1)):
        assert h.add(enter, grant) == "rights"
    past = h.add(enter, own)
    again = h.add(Event(5, "insert", "C", (past, f)))
    repeat = Event(MAIN, "receipt", "B", (again, past))
    assert h.add(repeat, own) == "rights"
    assert not h.review(p, h.add(repeat, any_undo))[0]

    # Two independent cancellations can release a character jointly.
    # Later informed approval settles the dispute but did not release it.
    h = History()
    p = h.add(Event(1, "insert", "A"))
    ds = [h.add(Event(1, "decline", b, (p,), target=p)) for b in "BC"]
    tip = h.add(Event(1, "join", "B", tuple(ds)))
    original = h.add(Event(MAIN, "receipt", "B", (tip,)), promote)
    heads = []
    for line, d in enumerate(ds, 2):
        undo = h.add(Event(line, "revert", "B", (tip,), target=d))
        nested = h.add(Event(line+2, "fork", "B", (undo,)))
        take = Event(MAIN, "receipt", "B", (nested, original))
        assert h.add(take, own) == "rights"
        heads.append(h.add(take, any_undo))
        assert h.review(p, heads[-1]) == (False, True, False, False, ())
    joint = (original, *heads)
    for order in permutations(heads):
        assert h.review(p, *order) == (True, False, True, True, joint)
    extra = h.add(Event(6, "insert", "D"))
    end = h.add(Event(MAIN, "receipt", "D", (extra, *heads)), promote)
    assert h.review(p, end) == (True, False, False, True, joint)
    print("nested receipts, stale approval, live refusal, repeated import, joint release", joint)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    summary()
    charges()
    check_graphs()
    check_reviews()
    journeys()
