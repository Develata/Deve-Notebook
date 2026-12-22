"""Exhaustive check of a two-file journal: Q (request) and O (outcome).

One request r of one user action. Process A is the command that makes r. The
others run later or at the same time: 'rerun' is the same action again, which
would make a second request if it saw nothing; 'resend' is any other command
that settles what it finds. Every process may be killed between any two steps,
a message may be handled after its sender died, a reply may be lost, and the
store may be restored once to a state without r.

Files: Q and O are each absent, in the journal (J) or, for a rejected request,
archived (X). Checked in every reachable state:
  effect   r takes effect at most once in one history of the store
  repeat   'rerun' makes a second request only if r's outcome was shown, or r
           was never published
  silent   Q leaves the journal only after its outcome was shown
  material a rejected request that was shown keeps Q
  resent   r is not sent again once its outcome was read and filed
Then: from every state one undisturbed 'resend' or 'rerun' ends the matter,
unless the host answers nothing final.
"""
import sys
from collections import deque

NONE, J, X = "-", "J", "X"
# state: host, effects, restored, net, q, o, shown, published, filed, lock, procs
# host: N none, W waiting, C committed, R rejected
# net: messages under way, a sorted tuple of sender indexes
# procs: tuple of (kind, pc, answer)


def run(kinds, use_lock=True, restores=1, bug=None):
    start = ("N", 0, 0, (), NONE, NONE, False, False, False, None,
             tuple((k, "start", None) for k in kinds))
    seen, todo, bad = {start}, deque([start]), {}

    def fail(name, s):
        bad.setdefault(name, s)

    while todo:
        s = todo.popleft()
        for t in steps(s, use_lock, restores, bug, fail):
            if t not in seen:
                seen.add(t)
                todo.append(t)
    return seen, bad


def steps(s, use_lock, restores, bug, fail):
    host, eff, rest, net, q, o, shown, pub, filed, lock, procs = s

    def mk(i=None, proc=None, **kw):
        d = dict(host=host, eff=eff, rest=rest, net=net, q=q, o=o, shown=shown,
                 pub=pub, filed=filed, lock=lock, procs=procs)
        d.update(kw)
        if i is not None:
            p = list(d["procs"])
            p[i] = proc
            d["procs"] = tuple(p)
        if d["eff"] > 1:
            fail("effect", s)
        if q == J and d["q"] != J and not d["shown"]:
            fail("silent", s)
        if d["o"] in ("Jr", "Xr") and d["shown"] and d["q"] == NONE:
            fail("material", s)
        return (d["host"], d["eff"], d["rest"], d["net"], d["q"], d["o"], d["shown"],
                d["pub"], d["filed"], d["lock"], d["procs"])

    out = []
    # The store goes back to a state without r: a new history.
    if rest < restores and pub:
        out.append(mk(host="N", eff=0, rest=rest + 1))
    # The host handles a message; its sender may be dead, and a reply may be lost.
    for i in sorted(set(net)):
        left = list(net)
        left.remove(i)
        left = tuple(left)
        results = {"N": [("C", 1), ("R", 0), ("W", 0), ("N", 0)],
                   "W": [("C", 1), ("R", 0), ("W", 0)],
                   "C": [("C", 0)], "R": [("R", 0)]}[host]
        for h, e in results:
            base = dict(host=h, eff=eff + e, net=left)
            kind, pc, _ = procs[i]
            if pc == "wait":
                out.append(mk(i, (kind, "answer", h), **base))
                out.append(mk(i, (kind, "dead", None), lock=None if lock == i else lock, **base))
            else:
                out.append(mk(**base))
    for i, (kind, pc, ans) in enumerate(procs):
        if pc in ("dead", "end"):
            continue
        free = None if lock == i else lock
        # Killed here.
        out.append(mk(i, (kind, "dead", None), lock=free))
        go = lambda pc, ans=ans, **kw: out.append(mk(i, (kind, pc, ans), **kw))
        stop = lambda **kw: out.append(mk(i, (kind, "end", None), lock=free, **kw))
        if pc == "start":
            if kind == "first":
                if not pub:
                    go("send", q=J, pub=True, lock=i if use_lock else lock)
                continue
            if use_lock and lock is not None and lock != i:
                stop()  # in flight: a re-run asks the user, a resend skips it
            elif q == J and o != NONE:
                if kind == "rerun":
                    go("show", o[1], lock=i if use_lock else lock)
                else:
                    stop()  # shown as a notice, left for the re-run
            elif q == J:
                go("send", lock=i if use_lock else lock)
            elif q != J and o[0] == "J" and bug != "leaves-half":
                go("file-o", o[1])  # finish what a killed process began
            else:
                if kind == "rerun" and pub and not shown:
                    fail("repeat", s)
                stop()
        elif pc == "send":
            if filed:
                fail("resent", s)
            go("wait", net=tuple(sorted(net + (i,))))
        elif pc == "answer":
            if ans in ("N", "W"):
                stop()
            elif bug == "leaves-no-outcome" and kind == "resend" and ans == "C":
                stop(q=NONE)
            elif kind == "first" and ans == "C":
                go("show")
            elif bug == "shows-before-outcome":
                go("show")
            else:
                go("publish")
        elif pc == "publish":
            # A file is never replaced: the first outcome stays.
            new = o if o != NONE or q != J else "J" + ans.lower()
            go("show", o=new)
        elif pc == "show":
            if kind == "resend":
                stop()  # the outcome stays unread for the action's own re-run
            else:
                go("file-q", shown=True)
        elif pc == "file-q":
            final = (o[1] if o != NONE else ans.lower())
            if bug == "outcome-first":
                go("late-q", o=("X" + final if final == "r" else NONE) if o[0] == "J" else o,
                   filed=filed or o[0] == "J")
            else:
                go("file-o", final, q=(X if final == "r" else NONE) if q == J else q, filed=True)
        elif pc == "late-q":
            stop(q=(X if ans.lower() == "r" else NONE) if q == J else q, filed=True)
        elif pc == "file-o":
            stop(o=("X" + o[1] if o[1] == "r" else NONE) if o[0] == "J" else o)
    if bug == "files-before-show":
        for i, (kind, pc, ans) in enumerate(procs):
            if pc == "show" and kind != "resend":
                out.append(mk(i, (kind, "dead", None), q=NONE, lock=None if lock == i else lock))
    return out


def settles(seen, use_lock, bug=None):
    """From every state in which all are dead, one undisturbed re-run ends it."""
    stuck = set()
    for s in seen:
        host, eff, rest, net, q, o, shown, pub, filed, lock, procs = s
        if any(p[1] not in ("dead", "end") for p in procs) or net or not pub:
            continue
        t = (host, eff, 9, (), q, o, shown, pub, filed, None, (("rerun", "start", None),))
        for _ in range(12):
            nxt = [u for u in steps(t, use_lock, 0, bug, lambda *a: None)
                   if u[10][0][1] != "dead" and u[0] in "CR" + (t[0] if u[0] == t[0] and t[0] in "NW" and not (t[3] and not u[3]) else "")]
            if not nxt:
                break
            t = nxt[0]
        if t[4] == J or t[5][0] == "J":
            stuck.add((s, t))
    return stuck


def main():
    ok = True
    for lock in (True, False):
        for kinds in (("first", "rerun"), ("first", "resend", "rerun"), ("first", "rerun", "rerun")):
            seen, bad = run(kinds, lock)
            stuck = settles(seen, lock)
            ok &= not bad and not stuck
            print(f"{'one lock' if lock else 'no lock '}  {'+'.join(kinds):24} {len(seen):7} states  "
                  f"broken: {sorted(bad) or 'none'}  stuck: {len(stuck)}")
            for name, s in bad.items():
                print("   ", name, s)
    print("wrong on purpose:")
    for bug in ("leaves-no-outcome", "files-before-show", "outcome-first", "leaves-half"):
        seen, bad = run(("first", "resend", "rerun"), True, 1, bug)
        found = sorted(bad) + (["stuck"] if settles(seen, True, bug) else [])
        ok &= bool(found)
        print(f"  {bug:20} caught by {found or 'NOTHING'}")
    sys.exit(0 if ok else 1)


main()
