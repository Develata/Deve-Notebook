"""The journal as one file for each request: S2 1.8 as a transition function,
explored exhaustively. It covers what onefile.py leaves out.

Model 1, one request r. Its entry Q is in journal/ or not; a rejection and a
conflict have a record each in rejected/. Each name has the values that a power
loss may leave on disk: any subset of the directory's changes since its last fsync.

  maker    publishes Q, sends it, and is r's own action
  rerun    the same command again after the maker is gone: r's own action
  abandon  r's own action too
  other    another command's recovery; `request resend` does the same, and
           `request list --status` a prefix of it

The lock is Q's flock, only ever tried. A process of r's own action holds it
exclusively from its first look to its end. Every other one holds it shared.
What a re-run does when the lock is refused:

  shared holders only   another command is asking about r: stop (RequestInFlight)
  an exclusive holder   r's own action is alive somewhere: r is in flight, and
                        this command goes on as another action

Kills between any two steps, lost connections, messages handled after their sender
died, restores of the store, power losses, a damaged file. A restore stops the host,
so no message survives it. A file is whole once it was fsynced before its name.

Checked in every state ("told" is the result given last):
  repeat    a re-run makes a second request although r has, or may have, an effect
            in this history that the user was not told of. Not counted: two
            processes of r's own action at once, which S2 1.8 names as the limit
  late      r takes effect after a second request was made, though the user had
            been told that it did not commit
  lost      r was sent, nobody was told, and Q is gone
  material  a rejection or a conflict was told, Q is gone, and there is no record
  wrong     the told result is not the host's at that moment, unless the store was
            restored since the answer
Then, from every state at rest, one undisturbed re-run, or abandon where the answer
is not terminal, empties journal/ and tells what the store holds.
Switched off once Q was damaged: repeat, lost, material, since it can never be sent.
"""
import sys
from collections import deque
from itertools import product
from multiprocessing import Pool

Q, R, K = range(3)
RECORD = {"R": R, "K": K}
OWN = ("maker", "rerun", "abandon")


def fresh(v):
    return (v, frozenset([v]))


def setn(fs, n, v):
    fs = list(fs)
    fs[n] = (v, fs[n][1] | {v})
    return tuple(fs)


def sync(fs, *names):
    fs = list(fs)
    for n in names:
        fs[n] = fresh(fs[n][0])
    return tuple(fs)


# state: host, eff, sent, told, second, net, fs, restores, losses, damages, hurt, procs
# proc: (kind, pc, answer, lock)
def initial(kinds, budget, conflict):
    rest, loss, dmg = budget
    return ("K" if conflict else "N", 0, False, "-", False, (), (fresh(0),) * 3,
            rest, loss, dmg, False,
            tuple((k, "link" if k == "maker" else "look", None, "X" if k == "maker" else "")
                  for k in kinds))


def steps(s, bug, fail):
    host, eff, sent, told, second, net, fs, rest, loss, dmg, hurt, procs = s
    out = []

    def mk(i=None, proc=None, **kw):
        d = dict(host=host, eff=eff, sent=sent, told=told, second=second, net=net, fs=fs,
                 rest=rest, loss=loss, dmg=dmg, hurt=hurt, procs=procs)
        d.update(kw)
        if i is not None:
            p = list(d["procs"])
            p[i] = proc
            d["procs"] = tuple(p)
        f = d["fs"]
        if d["eff"] > eff and d["second"] and d["told"] not in "CA":
            fail("late", s)
        if not d["hurt"] and not f[Q][0]:
            if d["sent"] and d["told"] == "-":
                fail("lost", s)
            if d["told"] in RECORD and not f[RECORD[d["told"]]][0]:
                fail("material", s)
        out.append(tuple(d.values()))

    def lost(p):
        kind, pc, ans, lk = p
        return (kind, "ask", None, lk) if pc in ("send", "wait") else p

    q = fs[Q][0]
    if rest and sent:
        mk(host="N", eff=0, second=False, net=(), rest=rest - 1, procs=tuple(map(lost, procs)))
    if loss:
        # a command that has not looked yet may as well start after the power is back
        gone = tuple((k, pc if pc in ("end", "look") else "dead", None, "")
                     for k, pc, _, _ in procs)
        for disk in product(*(n[1] for n in fs)):
            mk(fs=tuple(map(fresh, disk)), net=(), loss=loss - 1, procs=gone)
    if dmg:
        for n in (Q, R, K):
            if fs[n][0] == 1:
                m = list(fs)
                m[n] = tuple([("D" if fs[n][0] else 0), frozenset("D" if v else 0 for v in fs[n][1])])
                mk(fs=tuple(m), dmg=dmg - 1, hurt=hurt or n == Q)
    for i in sorted(set(net)):
        left = list(net)
        left.remove(i)
        # N: a refusal that the host does not record
        for h, e in {"N": [("C", 1), ("R", 0), ("W", 0), ("N", 0)],
                     "W": [("C", 1), ("R", 0), ("W", 0)],
                     "C": [("C", 0)], "R": [("R", 0)], "K": [("K", 0)]}[host]:
            kind, pc, _, lk = procs[i]
            base = dict(host=h, eff=eff + e, net=tuple(left))
            if pc == "wait":
                mk(i, (kind, "got", h, lk), **base)
                mk(i, lost(procs[i]), **base)
            else:
                mk(**base)

    for i, (kind, pc, ans, lk) in enumerate(procs):
        if pc in ("dead", "end"):
            continue
        mk(i, (kind, "dead", None, ""))
        go = lambda pc, ans=ans, lk=lk, **kw: mk(i, (kind, pc, ans, lk), **kw)
        end = lambda **kw: mk(i, (kind, "end", None, ""), **kw)
        holders = [p for j, p in enumerate(procs) if j != i and p[3]]

        def new_request():
            # r was never sent: this is no second one. The fsync of journal/ for the new
            # entry makes r's unlink durable before the new one is sent
            untold = (eff and told not in "CA") or (sent and told == "-")
            alive = any(p[0] in OWN and p[3] == "X" for p in holders)
            if not hurt and untold and not alive:
                fail("repeat", s)
            end(second=sent and not alive, fs=sync(fs, Q))

        if pc == "link":
            go("send" if bug == "maker-no-fsync" else "sync", fs=setn(fs, Q, 1))
        elif pc == "sync":
            go("send", fs=sync(fs, Q))
        elif pc == "look":
            want = "X" if kind in OWN and bug != "own-shared" or bug == "one-mode" else "S"
            free = not holders if want == "X" else all(p[3] == "S" for p in holders)
            if not q:
                new_request() if kind == "rerun" else end()
            elif q == "D":
                if kind == "abandon" and free:
                    go("drop", "A", "X", told="A")
                else:
                    end()
            elif free:
                go("ask" if bug == "taker-no-fsync" else "fj", None, want)
            elif kind == "rerun" and any(p[3] == "X" for p in holders):
                new_request()
            else:
                end()
        elif pc == "fj":
            go("ask", fs=sync(fs, Q))
        elif pc == "ask":
            if host in "CR":
                go("got", host)
            elif host == "K":
                go("record", "K") if kind == "abandon" else end()
            elif kind == "abandon":
                go("drop", "A", told="A") if host == "W" else end()
            else:
                go("send")
        elif pc == "send":
            go("wait", net=tuple(sorted(net + (i,))), sent=True)
        elif pc == "got":
            if ans in "NWK" or kind == "other" and bug != "other-consumes":
                end()  # another command shows a line, and leaves Q
            elif kind == "other":
                go("drop")
            else:
                go("record" if ans == "R" and bug != "no-record" else
                   "drop" if bug == "drops-first" else "tell")
        elif pc == "record":
            # by rename: a file of this name says the same, or is damaged
            go("tell" if bug == "record-no-fsync" else "rsync", fs=setn(fs, RECORD[ans], 1))
        elif pc == "rsync":
            go("tell", fs=sync(fs, R, K))
        elif pc == "tell":
            if host != ans and host != "N":  # N: restored since
                fail("wrong", s)
            go("end" if bug == "drops-first" else "drop", told=ans,
               lk="" if bug == "drops-first" else lk)
        elif pc == "drop":
            go("unsync", fs=setn(fs, Q, 0))
        elif pc == "unsync":
            if bug == "drops-first" and ans in "CR":
                go("tell", fs=sync(fs, Q))
            else:
                end(fs=sync(fs, Q))
    return out


def explore(kinds, budget, conflict=False, bug=None):
    s0 = initial(kinds, budget, conflict)
    seen, todo, bad = {s0}, deque([s0]), {}
    while todo:
        for t in steps(todo.popleft(), bug, lambda name, s: bad.setdefault(name, s)):
            if t not in seen:
                seen.add(t)
                todo.append(t)
    return seen, bad


def stuck(seen, bug=None):
    """Every state at rest, then undisturbed commands, on every answer of the host."""
    rests, bad = set(), []
    for s in seen:
        if s[6][Q][0] and not s[5] and all(p[1] in ("dead", "end") for p in s[11]):
            rests.add(s[:7] + (0, 0, 0, s[10]))
    for r in rests:
        for h in ("C", "R", "W") if r[0] in "NW" else (r[0],):
            cur = r
            for kind in ("rerun", "abandon"):
                if not cur[6][Q][0]:
                    break
                t = cur + (((kind, "look", None, ""),),)
                while True:
                    nxt = [u for u in steps(t, bug, lambda *a: None) if u[11][0][1] != "dead"]
                    if t[5]:
                        nxt = [u for u in nxt if u[0] == h and u[11][0][1] == "got"]
                    if not nxt:
                        break
                    t = nxt[0]
                if not t[6][Q][0] and not r[10] and (t[3], t[0]) != ("A", "W") and t[3] != t[0]:
                    bad.append(("misinformed", r, h, t))
                cur = t[:11]
            if cur[6][Q][0]:
                bad.append((r, h, cur))
    return len(rests), bad


# Model 2: two orphans A before B, and who may send what.
def order(kinds, bug=None):
    """state: judgedA, judgedB, A there ("-" once passed by the rules), net, procs

    A may be passed when it gave no answer after three reconnections, when it is
    waiting, or while a process of its own action holds it."""
    s0 = (False, False, True, (), tuple((k, 0, "lock", "") for k in kinds))
    seen, todo, bad = {s0}, deque([s0]), []
    while todo:
        s = todo.popleft()
        judged, there, net, procs = [s[0], s[1]], s[2], s[3], s[4]

        def mk(i, proc, judged=judged, there=there, net=net):
            p = list(procs)
            if i is not None:
                p[i] = proc
            t = (judged[0], judged[1], there, net, tuple(p))
            if t not in seen:
                seen.add(t)
                todo.append(t)

        for m in sorted(set(net)):
            i, x = m
            left = list(net)
            left.remove(m)
            if x == 1 and not judged[0] and not judged[1] and there is True:
                bad.append(s)
            j = list(judged)
            j[x] = True
            kind, item, pc, lk = procs[i]
            if pc == "wait" and item == x:
                mk(i, (kind, x, "ask", lk), judged=j, net=tuple(left))
            else:
                mk(None, None, judged=j, net=tuple(left))
        for i, (kind, x, pc, lk) in enumerate(procs):
            if pc in ("dead", "end"):
                continue
            mk(i, (kind, x, "dead", ""))
            own = x == 0 and kind in ("rerun", "abandon")
            mode = "X" if own or bug == "one-mode" else "S"
            held = [p for j, p in enumerate(procs) if j != i and p[1] == x and p[3]]
            free = not held if mode == "X" else all(p[3] == "S" for p in held)
            if x == 2 or kind == "abandon" and x == 1:
                mk(i, (kind, x, "end", ""))
            elif pc == "lock":
                if x == 0 and not there:
                    mk(i, (kind, 1, "lock", ""))
                elif free:
                    mk(i, (kind, x, "ask", mode))
                elif own:
                    mk(i, (kind, x, "end", ""))
                else:
                    passed = x == 0 and any(p[0] != "other" for p in held)
                    mk(i, (kind, x + 1, "lock", ""), there="-" if passed else there)
            elif pc == "ask":
                if judged[x] and own:
                    mk(i, (kind, x + 1, "lock", ""), there=False)
                elif judged[x]:
                    mk(i, (kind, x + 1, "lock", ""))
                elif kind == "abandon":
                    mk(i, (kind, x, "end", ""))                # unknown: refused
                    mk(i, (kind, x, "end", ""), there=False)   # a waiting claim
                else:
                    mk(i, (kind, x, "send", lk))
                    mk(i, (kind, x + 1, "lock", ""), there=there and "-" if x == 0 else there)
            elif pc == "send":
                mk(i, (kind, x, "wait", lk), net=tuple(sorted(net + ((i, x),))))
    return len(seen), bad


def run(case):
    kinds, budget, conflict = case
    seen, bad = explore(kinds, budget, conflict)
    n, left = stuck(seen)
    lines = [f"  {'+'.join(kinds):28} {budget} {'conflict' if conflict else '':8} "
             f"{len(seen):8} states  broken: {sorted(bad) or 'none'}  stuck: {len(left)} of {n}"]
    lines += [f"      {name} {s}" for name, s in bad.items()]
    lines += [f"      {x}" for x in left[:2]]
    return "\n".join(lines), not bad and not left


def control(case):
    bug, kinds, budget, conflict = case
    seen, bad = explore(kinds, budget, conflict, bug)
    return f"  {bug:16} {'+'.join(kinds):28} {len(seen):7} states  caught by {sorted(bad) or 'NOTHING'}", bool(bad)


def main():
    mr, mo, ma = ("maker", "rerun"), ("maker", "other", "rerun"), ("maker", "other", "abandon")
    runs = [
        (mr, (2, 2, 1), False),
        (("maker", "abandon"), (2, 2, 1), False),
        (mo, (1, 1, 1), False),
        (ma, (1, 1, 1), False),
        (("maker", "rerun", "rerun"), (2, 1, 1), False),
        (("maker", "rerun", "abandon"), (2, 2, 0), False),
        (ma, (1, 1, 1), True),
        (("maker", "rerun", "abandon"), (1, 1, 1), True),
        (("maker", "other", "other", "rerun"), (1, 1, 0), False),
        (("maker", "other", "rerun", "abandon"), (1, 1, 0), False),
    ]
    controls = [
        ("one-mode", mo, (0, 0, 0), False),
        ("own-shared", mo, (1, 0, 0), False),
        ("maker-no-fsync", mr, (0, 1, 0), False),
        ("taker-no-fsync", mo, (0, 1, 0), False),
        ("other-consumes", mo, (0, 0, 0), False),
        ("drops-first", mr, (0, 0, 0), False),
        ("no-record", mr, (0, 0, 0), False),
        ("record-no-fsync", mr, (0, 1, 0), False),
        ("record-no-fsync", ("maker", "abandon"), (0, 1, 0), True),
    ]
    ok = True
    with Pool(4) as pool:
        a = pool.map_async(run, reversed(runs), chunksize=1)
        b = pool.map(control, controls, chunksize=1)
        print("model 1: budgets are (restores, power losses, damaged files)")
        for line, good in reversed(a.get()):
            ok &= good
            print(line)
        print("model 1, wrong on purpose:")
        for line, good in b:
            ok &= good
            print(line)
    print("model 2, the order of two orphans:")
    for kinds in (("other",) * 2, ("other",) * 3, ("other", "other", "abandon"),
                  ("other", "other", "rerun")):
        n, bad = order(kinds)
        ok &= not bad
        print(f"  {'+'.join(kinds):22} {n:7} states  out of order: {len(bad)}")
    n, bad = order(("other", "other"), "one-mode")
    ok &= bool(bad)
    print(f"  wrong: one-mode        {n:7} states  out of order: {len(bad)}")
    print("OK" if ok else "NOT OK")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
