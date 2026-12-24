"""Every order of steps at a one-file journal, for a few processes.

A request is one immutable file Q in journal/, there from before the first send
until its own action was told the result. The outcome is the host's; the client
keeps no copy, and asks. A rejected request leaves one record file R (material
and receipt together) in rejected/, published before Q goes. A rejection after a
restore is another judgment, with a record of its own, so an answer carries the number
of restores before it, and R has a bit for each.

One procedure, for everybody:
  work  lock Q (only tried) - fsync journal/ - ask the status - send on
        'unknown' or 'waiting' - on a terminal answer, for the request's own
        action (its maker, a re-run, abandon): publish R if rejected, fsync,
        tell, unlink Q, fsync. Another command only shows a line.

Kills between any two steps, power loss (a name not yet fsynced may or may not
survive, each on its own), lost replies, messages handled after their sender
died, a restore of the store to a state without the request.

Checked in every reachable state:
  effect    at most one effect in one history of the store
  repeat    a re-run makes a second request only if the first was told, given up
            or never sent
  lost      a request that was sent does not leave the journal untold
  material  a request is told as rejected only when no power loss can take its record
            any more, and has one as long as Q is gone
  wrong     the told result is the one the host holds at that moment, if the store was
            not restored since the answer. Nothing else is excused by a restore
and from every state at rest an undisturbed re-run or abandon ends the matter.
"""
import sys
from collections import deque, namedtuple

S = namedtuple("S", "host eff rest loss net q qd r rd sent told given lock procs")
OWN = ("maker", "rerun", "abandon")
DONE = ("dead", "end")


def has(records, ans):
    return records >> int(ans[1]) & 1


def initial(kinds):
    return S("N", 0, 0, 0, (), 0, 0, 0, 0, False, "", False, None,
             tuple((k, "start", "") for k in kinds))


def steps(s, restores, losses, bug, fail, calm=False):
    out = []

    def add(t):
        if t.eff > 1:
            fail("effect", s)
        if s.q and not t.q and t.sent and not t.told and not t.given:
            fail("lost", s)
        if t.told[:1] == "R" and not t.q and not has(t.r, t.told):
            fail("material", s)
        out.append(t)

    def proc(i, pc, ans="", **kw):
        p = list(s.procs)
        p[i] = (p[i][0], pc, ans)
        if pc in DONE and s.lock == i:
            kw.setdefault("lock", None)
        return s._replace(procs=tuple(p), **kw)

    if s.rest < restores and s.sent and not calm:
        # The host was stopped for it: no message survives.
        live = tuple((k, "dead" if pc == "wait" else pc, a) for k, pc, a in s.procs)
        lock = None if s.lock is not None and live[s.lock][1] == "dead" else s.lock
        add(s._replace(host="N", eff=0, rest=s.rest + 1, net=(), procs=live, lock=lock))
    if s.loss < losses and not calm:
        dead = tuple((k, pc if pc in DONE or pc == "start" else "dead", a) for k, pc, a in s.procs)
        for q in {s.q, s.qd}:
            for r in {s.rd | s.r & some for some in range(4)}:
                add(s._replace(loss=s.loss + 1, net=(), q=q, qd=q, r=r, rd=r, lock=None, procs=dead))
    for i in sorted(set(s.net)):
        net = list(s.net)
        net.remove(i)
        answers = {"N": (("C", 1), ("R", 0), ("W", 0), ("N", 0)), "W": (("C", 1), ("R", 0), ("W", 0)),
                   "C": (("C", 0),), "R": (("R", 0),)}[s.host]
        for h, e in answers:
            base = dict(host=h, eff=s.eff + e, net=tuple(net))
            if s.procs[i][1] == "wait":
                add(proc(i, "answer", h + str(s.rest), **base))
                if not calm:
                    add(proc(i, "end", **base))
            else:
                add(s._replace(**base))
    for i, (kind, pc, ans) in enumerate(s.procs):
        if pc in DONE:
            continue
        if not calm and pc != "start":
            add(proc(i, "dead"))
        if pc == "start":
            if kind == "maker":
                if not any(p[1] != "start" for p in s.procs):
                    add(proc(i, "sync", q=1, lock=i))
            elif s.q and s.lock is not None and bug != "no-lock":
                if kind != "rerun":
                    add(proc(i, "end"))  # held: left alone
                elif bug == "skips-held":
                    # It takes the entry for somebody's live request and makes its own.
                    if s.sent and not s.told and s.procs[s.lock][0] != "maker":
                        fail("repeat", s)
                    add(proc(i, "end"))
                # Otherwise it waits: no step of its own until the lock is free.
            elif s.q:
                add(proc(i, "sync", lock=i if s.lock is None else s.lock))
            else:
                if kind == "rerun" and s.sent and not s.told and not s.given:
                    fail("repeat", s)
                add(proc(i, "end"))
        elif pc == "sync":
            if bug == "sends-first":
                add(proc(i, "send" if kind == "maker" else "ask"))
            else:
                add(proc(i, "send" if kind == "maker" else "ask", qd=s.q))
        elif pc == "ask":
            add(proc(i, "answer" if s.host in "CR" else "nonfinal", s.host + str(s.rest)))
            if not calm:
                add(proc(i, "end"))  # no answer
        elif pc == "nonfinal":
            if kind == "abandon" and ans[0] == "W":
                add(proc(i, "unsync", q=0, given=True))
            elif kind == "abandon":
                add(proc(i, "end"))
            else:
                add(proc(i, "send"))
        elif pc == "send":
            add(proc(i, "wait", net=tuple(sorted(s.net + (i,))), sent=True))
        elif pc == "answer":
            if ans[0] in "NW":
                add(proc(i, "end"))
            elif kind == "other" and bug == "other-consumes":
                add(proc(i, "unsync", q=0))
            elif kind == "other":
                add(proc(i, "end"))
            elif ans[0] == "R" and bug != "no-record":
                add(proc(i, "recsync", ans, r=s.r | 1 << int(ans[1])))
            else:
                add(proc(i, "drop" if bug == "drops-first" else "tell", ans))
        elif pc == "recsync":
            unsynced = bug == "record-unsynced" or bug == "old-unsynced" and int(ans[1]) < s.rest
            add(proc(i, "tell", ans, rd=s.rd if unsynced else s.r))
        elif pc == "tell":
            if s.host != ans[0] and int(ans[1]) == s.rest:
                fail("wrong", s)
            if ans[0] == "R" and not has(s.r & s.rd, ans):
                fail("material", s)
            add(proc(i, "drop", ans, told=ans))
        elif pc == "drop":
            add(proc(i, "tell" if bug == "drops-first" else "unsync", ans, q=0))
        elif pc == "unsync":
            add(proc(i, "end", qd=s.q))
    return out


def run(kinds, restores, losses, bug=None):
    bad, first = {}, initial(kinds)
    seen, todo = {first}, deque([first])
    while todo:
        s = todo.popleft()
        for t in steps(s, restores, losses, bug, lambda n, s: bad.setdefault(n, s)):
            if t not in seen:
                seen.add(t)
                todo.append(t)
    # At rest, one undisturbed re-run empties the journal, or the host's answer is not final.
    ends = {}
    for s in seen:
        if s.net or s.lock is not None or any(p[1] not in DONE for p in s.procs):
            continue
        t0 = s._replace(procs=(("rerun", "start", ""),), told="", rest=0)
        if t0 not in ends:
            ok, todo2, seen2 = True, [t0], {t0}
            while todo2:
                t = todo2.pop()
                n = steps(t, 0, 0, None, lambda *a: None, calm=True)
                if not n and t.q and t.host in "CR":
                    ok = False
                for u in n:
                    if u not in seen2:
                        seen2.add(u)
                        todo2.append(u)
            ends[t0] = ok
        if not ends[t0]:
            bad.setdefault("stuck", s)
    return len(seen), bad


def main():
    good = True
    print("the design:")
    for kinds in (("maker", "rerun"), ("maker", "other", "rerun"), ("maker", "rerun", "rerun"),
                  ("maker", "other", "abandon"), ("maker", "abandon", "rerun"), ("maker", "other", "other", "rerun")):
        n, bad = run(kinds, 1, 1)
        good &= not bad
        print(f"  {'+'.join(kinds):28} {n:7} states  broken: {sorted(bad) or 'none'}")
        for name, s in bad.items():
            print("     ", name, s)
    print("wrong on purpose:")
    for bug in ("drops-first", "no-record", "record-unsynced", "old-unsynced", "sends-first", "other-consumes", "skips-held", "no-lock"):
        found = set()
        for kinds in (("maker", "other", "rerun"), ("maker", "abandon", "rerun")):
            found |= set(run(kinds, 1, 1, bug)[1])
        if bug != "no-lock":
            good &= bool(found)
        print(f"  {bug:16} breaks {sorted(found) or 'nothing'}")
    sys.exit(0 if good else 1)


main()
