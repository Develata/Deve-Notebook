"""Finite checks for atomic-undo.md. Only symbolic events and resolved text targets.

Run with Python 3.11+ and assertions enabled. No network, files or external packages.
The integer names in the examples form one fixed topological numbering, independent
of arrival order. They are never reallocated when switching to a smaller version.
"""

from collections import deque
from collections.abc import Iterator
from dataclasses import dataclass
from functools import cache
from itertools import permutations, product


def bits(x: int) -> Iterator[int]:
    while x:
        yield x & -x
        x &= x - 1


def subsets(x: int) -> Iterator[int]:
    s = x
    while True:
        yield s
        if not s:
            return
        s = (s - 1) & x


def partitions(x: int) -> Iterator[tuple[int, ...]]:
    if not x:
        yield ()
        return
    # The block containing the least label is unique.
    least = x & -x
    for more in subsets(x ^ least):
        block = least | more
        for rest in partitions(x ^ block):
            yield (block, *rest)


def check_slots() -> dict:
    """Query families are bit sets of bit sets. Check necessity and sufficiency
    against actual unions of slots, including the empty query family."""
    comparisons = families = 0
    for n in range(1, 5):
        all_items = (1 << n) - 1
        rows = []
        for part in partitions(all_items):
            unions = {0}
            for block in part:
                unions |= {q | block for q in unions}
            possible = sum(1 << q for q in unions)
            splits = sum(1 << q for q in range(1 << n)
                         if any(q & b not in (0, b) for b in part))
            rows.append((part, possible, splits))
        queries_for = [sum(1 << q for q in range(1 << n) if q & bit)
                       for bit in bits(all_items)]
        for family in range(1 << (1 << n)):
            families += 1
            minimum, count = n + 1, 0
            for part, possible, splits in rows:
                comparisons += 1
                works = family & ~possible == 0
                assert works == (family & splits == 0)
                if works and len(part) < minimum:
                    minimum, count = len(part), 1
                elif works and len(part) == minimum:
                    count += 1
            assert minimum == len({qs & family for qs in queries_for})
            assert count == 1
    return dict(families=families, partitions_checked=comparisons)


def control_graphs(left: int, rows=(0, 0)) -> Iterator[tuple[int, ...]]:
    """Two primaries. Every other cell can hide any nonempty set of primaries
    or cancel any nonempty set of earlier controls. No mixed type in one cell."""
    if not left:
        yield rows
        return
    for target in range(1, 1 << len(rows)):
        if target < 4 or target & 3 == 0:
            yield from control_graphs(left - 1, (*rows, target))


def backward(rows, seed=0):
    """One reverse pass. The caller supplies every independent incoming mark."""
    blocked = seed
    for i in reversed(range(len(rows))):
        if not blocked & (1 << i):
            blocked |= rows[i]
    return ((1 << len(rows)) - 1) & ~blocked


def incoming(rows):
    """Independent oracle using only immediate incoming edges."""
    @cache
    def live(i):
        return not any(live(j) for j, targets in enumerate(rows)
                       if targets & (1 << i))
    return sum(1 << i for i in range(len(rows)) if live(i))


def check_graphs() -> dict:
    graphs = replays = full = 0
    for rows in control_graphs(4):
        graphs += 1
        old = (1 << len(rows)) - 1
        start = incoming(rows)
        assert backward(rows) == start
        for chosen in range(1, old + 1):
            # One event with an address for each selected old cell, then one
            # optional redo. The indices here are not separately delivered.
            cells = tuple(bits(chosen))
            group = rows + cells
            addresses = ((1 << len(group)) - 1) ^ old
            for redo in subsets(addresses):
                extended = (*group, redo) if redo else group
                mask = sum(b for i, b in enumerate(cells, len(rows))
                           if not redo & (1 << i))
                answer = incoming(extended) & old
                assert answer == backward(rows, mask)
                replays += 1
                if redo == addresses:
                    assert answer == start
                    full += 1
    return dict(graphs=graphs, old_projections=replays, full_restores=full)


# Normalized confirmed session. Each integer is a mask of stable step ranks.
# A tuple stores nonempty open groups in order of the local undo requests.
# Fixed opening, no other writers, failures, fresh edits or branch switches here.
Tickets = tuple[int, ...]


def latest(mask: int) -> int:
    return 1 << (mask.bit_length() - 1) if mask else 0


def redone(f: Tickets, scope: int) -> tuple[Tickets, int]:
    for i in reversed(range(len(f))):
        take = f[i] & scope
        if take:
            rest = f[i] ^ take
            return f[:i] + ((rest,) if rest else ()) + f[i + 1:], take
    return f, 0


def check_sessions() -> dict:
    states = transitions = round_trips = opposite = 0
    for n in range(1, 6):
        all_steps = (1 << n) - 1
        for agent in range(all_steps + 1):
            seen = {()}
            queue = deque([()])
            while queue:
                f = queue.popleft()
                states += 1
                # Compare a chronological ticket list with a per-step table.
                owner = {bit: k for k, group in enumerate(f) for bit in bits(group)}
                assert len(owner) == sum(g.bit_count() for g in f)
                p = all_steps ^ sum(owner)
                assert 0 not in f and p & ~all_steps == 0
                choices = []
                for scope in (all_steps, agent):
                    u = latest(p & scope)
                    assert u == max((b for b in bits(scope) if b not in owner), default=0)
                    if u:
                        assert redone((*f, u), scope) == (f, u)
                    after, r = redone(f, scope)
                    top = max((owner[b] for b in owner if b & scope), default=-1)
                    assert r == sum(b for b, k in owner.items() if b & scope and k == top)
                    if r:
                        choices.append(after)
                        if scope == agent and r.bit_count() == 1 and latest((p | r) & scope) == r:
                            opposite += ((*after, r) != f)
                for picked in subsets(p):
                    if picked:
                        added = (*f, picked)
                        assert redone(added, all_steps) == (f, picked)
                        round_trips += 1
                        choices.append(added)
                for state in choices:
                    transitions += 1
                    if state not in seen:
                        seen.add(state)
                        queue.append(state)
    assert opposite
    return dict(sessions=states, transitions=transitions, undo_redo=round_trips,
                reversed_ticket_differences=opposite)


# A small end-to-end oracle. An ID is (event, slot). Parent edges import data.
# Evidence must be present at admission but contributes no replay data.
Ref = tuple[int, int]


@dataclass(frozen=True)
class Cell:
    kind: str
    label: str = ""
    targets: tuple[Ref, ...] = ()
    doc: int = 0


@dataclass(frozen=True)
class Event:
    line: str | int  # "main" or the founding event's ID
    parents: tuple[int, ...]
    cells: tuple[Cell, ...]
    proof: tuple[int, ...] = ()
    join: bool = False


def cut(log: dict[int, Event], roots) -> set[int]:
    todo, found = list(roots), set()
    while todo:
        k = todo.pop()
        if k not in found:
            found.add(k)
            todo.extend(log[k].parents)
    return found


def flatten(log, version):
    return {(k, i): cell for k in sorted(version) for i, cell in enumerate(log[k].cells)}


def read(log, version):
    """Identity-preserving output in a fixed order, never bare string equality."""
    entries = flatten(log, version)
    blocked, deleted = set(), set()
    for ref, row in reversed(entries.items()):
        if ref in blocked:
            continue
        if row.kind == "delete":
            deleted.update(row.targets)
        elif row.kind in ("hide", "cancel"):
            blocked.update(row.targets)
    return tuple((c.doc, ref, c.label) for ref, c in entries.items()
                 if c.kind == "put" and ref not in blocked | deleted)


def undo(log, roots, step_keys, line="main"):
    selected = flatten(log, cut(log, roots))
    rows = []
    for step in step_keys:
        targets = tuple(ref for ref, c in selected.items()
                        if c.kind in ("put", "delete") and c.label == step)
        assert targets
        rows.append(Cell("hide", targets=targets))
    return Event(line, roots, tuple(rows))


def cancel(*refs):
    return Cell("cancel", targets=refs)


def admit(log, name, e, allowed, *, approved=None):
    """No signatures. Caller supplies per-slot verdicts and, for a fork or
    join, the exact source heads whose closure has passed external review.
    Examples have a strict topological numbering. No empty fork origins."""
    if name in log:
        return "retry" if e == log[name] else "conflict"
    if not set(e.parents + e.proof) <= log.keys():
        return "waiting"
    foreign = {p for p in e.parents if log[p].line != e.line}
    if name == e.line:  # a new line named by its founding event
        if e.join or e.cells or len({log[p].line for p in e.parents}) != 1:
            return "bad origin"
    elif e.join:
        if e.cells or not foreign or len(foreign) == len(e.parents):
            return "bad join"
    elif foreign or (e.line != "main" and not e.parents):
        return "wrong line"
    if foreign and approved != foreign:
        return "missing review"
    old = flatten(log, cut(log, e.parents))
    for i, c in enumerate(e.cells):
        if i not in allowed:
            return "denied"
        if c.kind in ("hide", "cancel", "delete"):
            valid = {"hide": ("put", "delete"), "cancel": ("hide", "cancel"),
                     "delete": ("put",)}[c.kind]
            if not c.targets or any(t not in old or old[t].kind not in valid for t in c.targets):
                return "bad target"
    log[name] = e
    return "ok"


def check_cuts() -> dict:
    # A inserts a and deletes b. B inserts b and deletes a. Both active or
    # neither active displays no text. Deliver the group as two fragments.
    log = {
        1: Event("main", (), (Cell("put", "A"),)),
        2: Event("main", (1,), (Cell("put", "B"),)),
        3: Event("main", (2,), (Cell("delete", "A", ((2, 0),)),)),
        4: Event("main", (3,), (Cell("delete", "B", ((1, 0),)),)),
    }
    group = undo(log, (4,), ("A", "B"))
    assert read(log, cut(log, (4,))) == ()
    for step, other in (("A", "B"), ("B", "A")):
        split = {**log, 5: undo(log, (4,), (step,))}
        assert read(split, cut(split, (5,)))[0][2] == other
    assert admit(log, 5, group, {0}) == "denied" and 5 not in log
    malformed = Event("main", (4,), (group.cells[0], cancel((5, 0))))
    assert admit(log, 5, malformed, {0, 1}) == "bad target" and 5 not in log
    assert admit(log, 5, group, {0, 1}) == "ok"
    assert admit(log, 5, group, {0, 1}) == "retry"
    assert admit(log, 5, malformed, {0, 1}) == "conflict"
    # A later, explicit partial redo is a real observation. The other
    # remains available, and undoing the redo needs no new event type.
    log[6] = Event("main", (5,), (cancel((5, 0)),))
    log[7] = Event("main", (6,), (cancel((5, 1)),))
    log[8] = Event("main", (7,), (cancel((6, 0)),))
    assert read(log, cut(log, (6,))) == ((0, (1, 0), "A"),)
    assert read(log, cut(log, (7,))) == ()
    assert read(log, cut(log, (8,))) == ((0, (2, 0), "B"),)

    orders = prefixes = 0
    # All arrival orders of four complete edits, two fragments of one
    # control, and a dependent redo. No partial group is an input to admit.
    for order in permutations((1, 2, 3, 4, 50, 51, 6)):
        orders += 1
        got, ready = set(), {}
        for msg in order:
            prefixes += 1
            got.add(msg)
            for k in range(1, 7):
                complete = {50, 51} <= got if k == 5 else k in got
                if complete and k not in ready:
                    assert admit(ready, k, log[k], {0, 1}) in ("waiting", "ok")
            assert (5 in ready) == ({1, 2, 3, 4, 50, 51} <= got)
            if 4 in ready and 6 not in ready:
                assert not read(ready, ready)
            if 6 in ready:
                assert read(ready, ready) == ((0, (1, 0), "A"),)
        assert ready == {k: log[k] for k in range(1, 7)}

    # A concurrent independent undo survives a redo. Late work in the
    # same intent is not retroactively added to either's frozen cover.
    main = {1: log[1]}
    main[2] = Event("main", (1,), (Cell("put", "A"),))
    main[3] = undo(main, (1,), ("A",))
    main[4] = undo(main, (1,), ("A",))
    main[5] = Event("main", (3,), (cancel((3, 0)),))
    assert read(main, cut(main, (2, 4, 5))) == ((0, (2, 0), "A"),)
    assert read(main, cut(main, (2, 5))) == ((0, (1, 0), "A"), (0, (2, 0), "A"))

    # A fork after 1, with evidence of 2. Old and new main edits stay out.
    assert admit(main, 6, Event(6, (1,), (), (2,)), set(), approved={1}) == "ok"
    assert admit(main, 7, Event(6, (6,), (Cell("put", "F"),)), {0}) == "ok"
    main[8] = Event("main", (2, 4, 5), (Cell("put", "H"),))
    f = cut(main, (7,))
    h = cut(main, (8,))
    assert f == {1, 6, 7} and 2 not in f and 8 not in f
    assert admit(main, 9, Event(6, (7,), (cancel((3, 0)),), (3,)), {0}) == "bad target"
    assert admit(main, 9, Event(6, (7, 8), (Cell("put", "G"),)), {0}) == "wrong line"
    assert admit(main, 9, Event(6, (), (Cell("put", "G"),)), {0}) == "wrong line"
    # Apply a group only to the fork. A join imports the reviewed cut,
    # including that control. A later source append stays on the fork.
    assert admit(main, 9, undo(main, (7,), ("A", "F"), 6), {0, 1}) == "ok"
    join = Event("main", (8, 9), (), join=True)
    assert admit(main, 10, join, set(), approved={7}) == "missing review" and 10 not in main
    assert admit(main, 10, join, set(), approved={9}) == "ok"
    assert admit(main, 11, Event(6, (9,), (Cell("put", "later"),)), {0}) == "ok"
    joined = cut(main, (10,))
    assert joined == h | cut(main, (9,)) | {10} and 11 not in joined
    assert read(main, h) == read(main, joined)
    assert read(main, f) == ((0, (1, 0), "A"), (0, (7, 0), "F"))
    assert read(main, cut(main, (9,))) == ()
    # The imported blocker becomes observable only on releasing MAIN's.
    main[12] = Event("main", (10,), (cancel((4, 0)),))
    assert read(main, cut(main, (12,))) == read(main, joined)
    main[13] = Event("main", (12,), (cancel((9, 0)),))
    assert read(main, cut(main, (13,)))[0] == (0, (1, 0), "A")

    # One ticket can reach two documents. A single view cut reads both.
    docs = {1: log[1], 2: Event("main", (1,), (Cell("put", "B", doc=1),))}
    docs[3] = undo(docs, (2,), ("A", "B"))
    assert len(read(docs, {1, 2})) == 2 and not read(docs, {1, 2, 3})
    return dict(arrival_orders=orders, message_prefixes=prefixes)


def check_concurrent_visibility() -> dict:
    """D96.4. The insert is visible on the proposal only. MAIN first
    receives both the insert and its deletion through a single join.
    Test visibility at each cut, not the approval algorithm."""
    log = {1: Event("main", (), ())}
    assert admit(log, 2, Event(2, (1,), ()), set(), approved={1}) == "ok"
    assert admit(log, 3, Event(2, (2,), (Cell("put", "c"),)), {0}) == "ok"
    delete = Cell("delete", "d", ((3, 0),))
    assert admit(log, 4, Event(2, (3,), (delete,)), {0}) == "ok"
    assert read(log, cut(log, (3,))) == ((0, (3, 0), "c"),)
    assert admit(log, 5, Event("main", (1, 4), (), join=True), set(), approved={4}) == "ok"
    assert admit(log, 6, undo(log, (5,), ("c",)), {0}) == "ok"
    u = undo(log, (6,), ("d",))
    v = Event("main", (6,), (cancel((6, 0)),))
    for order in permutations(((7, u), (8, v))):
        replica = log.copy()
        for main in (1, 5, 6):
            assert not read(replica, cut(replica, (main,)))
        for k, event in order:
            assert admit(replica, k, event, {0}) == "ok"
            assert not read(replica, cut(replica, (k,)))
        assert read(replica, cut(replica, (7, 8))) == ((0, (3, 0), "c"),)
    return dict(orders=2, visible_alone=0, visible_together=1)


def check_journey() -> dict:
    """Drive one version graph from confirmed session picks, including a
    fork at an undo, a rejected attempt and a lost answer. A and H here
    are already admitted steps of the *same* foreground session."""
    both, agent = 3, 1
    names = {agent: "A", 2: "H"}
    log = {1: Event("main", (), (Cell("put", "A"),)),
           2: Event("main", (1,), (Cell("put", "H"),))}
    head, opened = 2, ()
    # (undo event, original group, remaining group). Redo must keep
    # the original offsets even when a smaller ordinal has been closed.
    def press(action, scope, expected, *, reject=False, retry=False):
        nonlocal head, opened
        before = tuple(rem for _, _, rem in opened)
        k = head + 1
        if action == "redo":
            after, take = redone(before, scope)
            assert take
            source, initial, _ = next(t for t in reversed(opened) if t[2] & scope)
            rows = tuple(cancel((source, i)) for i, bit in enumerate(bits(initial)) if bit & take)
            e = Event("main", (head,), rows)
            planned = tuple((u, orig, rem & ~take)
                            for u, orig, rem in opened if rem & ~take)
        else:
            eligible = scope & ~sum(before)
            take = eligible if action == "group" else latest(eligible)
            assert take
            e = undo(log, (head,), tuple(names[b] for b in bits(take)))
            after = (*before, take)
            planned = (*opened, (k, take, take))
        if reject:
            assert admit(log, k, e, {0}) == "denied" and k not in log
        else:
            assert admit(log, k, e, set(range(len(e.cells)))) == "ok"
            if retry:
                assert admit(log, k, e, set()) == "retry"
            head, opened = k, planned
            assert tuple(rem for _, _, rem in opened) == after
        assert "".join(row[2] for row in read(log, cut(log, (head,)))) == expected

    press("undo", agent, "H")
    press("redo", agent, "AH")
    press("undo", both, "A")  # original order survived the targeted pair
    press("redo", both, "AH")
    press("group", both, "AH", reject=True)
    press("group", both, "", retry=True)
    fork_at = head
    press("redo", agent, "A")
    assert opened == ((fork_at, both, 2),)
    press("redo", both, "AH")
    assert not opened
    # New session on the fork has no inherited Ctrl-Y. A history action
    # can still restore the human slot by its exact old address.
    assert redone((), both) == ((), 0)
    start = Event(10, (fork_at,), (), (head,))
    assert admit(log, 10, start, set(), approved={head}) == "missing review"
    assert admit(log, 10, start, set(), approved={fork_at}) == "ok"
    assert not read(log, cut(log, (10,)))
    assert admit(log, 11, Event(10, (10,), (cancel((fork_at, 1)),)), {0}) == "ok"
    assert admit(log, 12, Event(10, (11,), (Cell("put", "F"),)), {0}) == "ok"
    assert read(log, cut(log, (12,))) == ((0, (2, 0), "H"), (0, (12, 0), "F"))
    assert read(log, cut(log, (head,))) == ((0, (1, 0), "A"), (0, (2, 0), "H"))
    assert admit(log, 13, Event("main", (head, 12), (), join=True), set(), approved={12}) == "ok"
    merged = cut(log, (13,))
    assert read(log, merged) == ((0, (1, 0), "A"), (0, (2, 0), "H"), (0, (12, 0), "F"))
    # Releasing just the fork's redo cannot override the main redo of H.
    assert admit(log, 14, Event("main", (13,), (cancel((11, 0)),)), {0}) == "ok"
    assert read(log, cut(log, (14,))) == read(log, merged)
    assert admit(log, 15, Event("main", (14,), (cancel((head, 0)),)), {0}) == "ok"
    assert read(log, cut(log, (15,))) == ((0, (1, 0), "A"), (0, (12, 0), "F"))
    assert not read(log, cut(log, (fork_at,)))
    return dict(events=len(log), fork_at=fork_at, main_before_join=head)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run without -O")
    for check in (check_slots, check_sessions, check_graphs, check_cuts,
                  check_journey, check_concurrent_visibility):
        print(check.__name__, check(), flush=True)
