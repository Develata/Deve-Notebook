"""The journal as one file for each request: S2 1.8 as a transition function,
in every order of steps of a few processes. It covers what onefile.py leaves out.

Model 1, one request r. Its entry Q is in journal/ or not; a rejection and a
conflict have a record each in rejected/. A rejection after a restore is another
judgment, with a record of its own: the answer R carries the restores that are left. Each name has the values that a power
loss may leave on disk: any subset of the directory's changes since its last fsync.

  maker    publishes Q, sends it, and is r's own action
  rerun    the same command again after the maker is gone: r's own action
  abandon  r's own action too
  resend   `request resend`: asks, sends, shows the result and leaves Q.
           `request list --status` does a prefix of it. A write of another action
           only shows that Q is there, so it has no steps here

The lock is Q's flock, exclusive for everybody. A re-run waits for it. The others only
try it, and leave r alone if it is refused. A process waits only while it holds no
entry's lock, so there is no cycle.

Kills between any two steps, lost connections, messages handled after their sender
died, restores of the store, power losses, a damaged file. A restore stops the host,
so no message survives it. A file is whole once it was fsynced before its name.

Checked in every state ("told" is the result given last):
  repeat    a re-run makes a second request although r has, or may have, an effect
            in this history that the user was not told of
  late      r takes effect after a second request was made, though the user had
            been told that it did not commit
  lost      r was sent, nobody was told, and Q is gone
  material  a rejection or a conflict is told while a power loss could still take its
            record, or Q is gone after it and there is no record
  wrong     the told result is not the host's at that moment, unless the store was
            restored since the answer
Then, from every state at rest, one undisturbed re-run, or abandon where the answer
is not terminal, empties journal/ and tells what the store holds.
Switched off once Q was damaged: repeat and lost, since it can never be sent.

Model 2, two actions: `grant` to a device K, and `revoke device` K (below).
"""
import sys
from collections import deque
from itertools import product
from multiprocessing import Pool

Q, K = range(2)
RECORD = {"K": K, "R0": 2, "R1": 3, "R2": 4}
NAMES = 5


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
    return ("K" if conflict else "N", 0, False, "-", False, (), (fresh(0),) * NAMES,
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
        if not f[Q][0]:
            if not d["hurt"] and d["sent"] and d["told"] == "-":
                fail("lost", s)
            if d["told"] in RECORD and not f[RECORD[d["told"]]][0]:
                fail("material", s)
        out.append(tuple(d.values()))

    def said(host):
        return host + str(rest) if host == "R" else host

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
        for n in range(NAMES):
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
                mk(i, (kind, "got", said(h), lk), **base)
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
            if not hurt and (eff and told not in "CA" or sent and told == "-"):
                fail("repeat", s)
            end(second=sent, fs=sync(fs, Q))

        if pc == "link":
            go("send" if bug == "maker-no-fsync" else "sync", fs=setn(fs, Q, 1))
        elif pc == "sync":
            go("send", fs=sync(fs, Q))
        elif pc == "look":
            free = not holders or bug == "no-lock"
            if not q:
                new_request() if kind == "rerun" else end()
            elif not free:
                if kind != "rerun":
                    end()
                elif bug == "rerun-goes-on" and all(p[0] != "maker" for p in holders):
                    new_request()  # as it does beside a living maker, which it cannot tell
            elif q == "D":
                go("drop", "A", "X", told="A") if kind == "abandon" else end()
            else:
                go("ask" if bug == "taker-no-fsync" else "fj", None, "X")
        elif pc == "fj":
            go("ask", fs=sync(fs, Q))
        elif pc == "ask":
            if host in "CR":
                go("got", said(host))
            elif host == "K":
                go("record", "K") if kind == "abandon" else end()
            elif kind == "abandon":
                go("drop", "A", told="A") if host == "W" else end()
            else:
                go("send")
        elif pc == "send":
            go("wait", net=tuple(sorted(net + (i,))), sent=True)
        elif pc == "got":
            if ans in "NWK" or kind == "resend" and bug != "resend-consumes":
                end()  # resend shows the result, and leaves Q
            elif kind == "resend":
                go("drop")
            else:
                go("record" if ans[0] == "R" and bug != "no-record" else
                   "drop" if bug == "drops-first" else "tell")
        elif pc == "record":
            # by rename: a file of this name says the same, or is damaged
            go("tell" if bug == "record-no-fsync" else "rsync", fs=setn(fs, RECORD[ans], 1))
        elif pc == "rsync":
            old = bug == "old-no-fsync" and ans[0] == "R" and ans != said("R")
            go("tell", fs=fs if old else sync(fs, *RECORD.values()))
        elif pc == "tell":
            if bug != "drops-first":
                end()  # the reader is gone: nobody is told, and Q stays
            if host != ans[0] and host != "N":  # N: restored since
                fail("wrong", s)
            if ans in RECORD and 0 in fs[RECORD[ans]][1]:
                fail("material", s)
            go("end" if bug == "drops-first" else "drop", told=ans,
               lk="" if bug == "drops-first" else lk)
        elif pc == "drop":
            go("unsync", fs=setn(fs, Q, 0))
        elif pc == "unsync":
            if bug == "drops-first" and ans[0] in "CR":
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
                    nxt = [u for u in steps(t, bug, lambda *a: None) if u[11][0][1] != "dead"
                           and not (t[11][0][1] == "tell" and u[11][0][1] == "end")]
                    if t[5]:
                        nxt = [u for u in nxt if u[0] == h and u[11][0][1] == "got"]
                    if not nxt:
                        break
                    t = nxt[0]
                if not t[6][Q][0] and not r[10] and (t[3], t[0]) != ("A", "W") and t[3][0] != t[0]:
                    bad.append(("misinformed", r, h, t))
                cur = t[:11]
            if cur[6][Q][0]:
                bad.append((r, h, cur))
    return len(rests), bad


# Model 2: `grant` to K leaves an entry E, and `revoke device` K must not miss it.
def pair(kinds, bug=None, moves=0):
    """state: grant at the host, E there, clean, told, net, procs, restores left, place

    grant at the host: N unknown, W waiting, R rejected, L live, X revoked
    clean: a revocation said that nothing of K is left, although E had existed by then
    told: the grant's own action was given its result
    proc: (kind, pc, flag, lock, settled E itself); the flag is "F holds the grant", and
          in the final check "E was named", or None if there never was an E
      grant    makes E, sends it, is told, removes it
      regrant  the same command again: E's own action. Without E it is a new grant
      revoke   waits for E and works on it first, as resend does, and leaves it. If E
               stays open: stop, since the guard asks. Else: cut, commit, final check:
               ask about E again and name it without a receipt, then list what is live
      force    the same with --new-action: goes on past an open E
      resume   a `--batch` run whose cut is older than the grant: goes on past any E
      resend   asks, sends, leaves E
    Checked: `escaped`, the grant becomes live after `clean`; `repeat`, a regrant makes
    a new grant although E's had an effect that its own action was not told of.
    A restore stops the host, and takes back what the backup lacks; it voids `clean`,
    since it can take back the revocation too.
    With `moves`, the store is moved to another path, where E cannot be sent, and back:
    place 0, 1, 2. A move ends the commands that run. E is made at place 0.
    Not here: a power loss, `abandon`, a grant whose entry comes after the final check,
    and a re-run of the grant at the other path, which finds nothing there, as signed.
    Wrong on purpose: "consumes", a revocation tells E's result, removes E and stops;
    "asks-once", the final check does not name an E that this run saw settled;
    "instance-only", a revocation does not look at an E made at another path."""
    s0 = ("N", None, False, False, (), tuple((k, "link" if k == "grant" else "look", False, "", False)
                                             for k in kinds), 1, 0)
    seen, todo, bad = {s0}, deque([s0]), {}

    def step(s):
        g, e, clean, told, net, procs, rest, place = s
        away = place == 1
        out = []

        def mk(i=None, proc=None, g=g, e=e, clean=clean, told=told, net=net, procs=procs, rest=rest,
               place=place):
            q = list(procs)
            if i is not None:
                q[i] = proc
            if g == "L" and s[0] != "L" and clean:
                bad.setdefault("escaped", s)
            out.append((g, e, clean, told, net, tuple(q), rest, place))

        if place < moves:
            mk(net=(), place=place + 1, procs=tuple(
                p if p[1] in ("link", "look", "end") else (p[0], "dead", False, "", False) for p in procs))
        if rest:
            # the connection is lost: ask again, and start the final check again
            back = tuple((p[0], {"wait": "ask", "list": "final"}.get(p[1], p[1])) + p[2:]
                         for p in procs)
            for h in "NL" if g in "LX" else "N":
                mk(g=h, clean=False, net=(), procs=back, rest=rest - 1)

        for i in sorted(set(net)):
            left = list(net)
            left.remove(i)
            for h in {"N": "LRWN", "W": "LRW"}.get(g, g):
                p = procs[i]
                if p[1] == "wait":
                    mk(i, (p[0], "got") + p[2:], g=h, net=tuple(left))
                    mk(i, (p[0], "open") + p[2:], g=h, net=tuple(left))  # no answer
                else:
                    mk(g=h, net=tuple(left))
        for i, (kind, pc, f, lk, own) in enumerate(procs):
            if pc in ("dead", "end"):
                continue
            mk(i, (kind, "dead", False, "", False))
            go = lambda pc, f=f, lk=lk, own=own, **kw: mk(i, (kind, pc, f, lk, own), **kw)
            free = not any(p[3] for j, p in enumerate(procs) if j != i)
            rev = kind in ("revoke", "force", "resume")
            if pc == "link":
                if not place:
                    go("send", lk="X", e=True)
            elif pc == "look":
                if away and not rev:
                    go("end")
                elif not e or rev and (bug == "ignores-grants" or away and bug == "instance-only"):
                    if kind == "regrant" and e is False and g in "LX" and not told:
                        bad.setdefault("repeat", s)
                    go("cut" if rev else "end")
                elif free:
                    go("ask", lk="X")
                elif kind == "resend":
                    go("end")
            elif pc == "ask":
                go("open" if away else "got" if g in "RLX" else "send")
            elif pc == "send":
                go("wait", net=tuple(sorted(net + (i,))))
            elif pc == "got":
                if g not in "RLX":
                    go("open")
                elif kind == "resend":
                    go("end", lk="")
                elif not rev:
                    go("end", lk="", e=False, told=True)
                elif bug == "consumes":
                    go("cut" if kind == "resume" else "end", lk="", e=False)
                else:
                    go("cut", lk="", own=True)
            elif pc == "open":
                go("cut" if kind in ("force", "resume") else "end", lk="")
            elif pc == "cut":
                go("commit", f=g == "L" and kind != "resume")
            elif pc == "commit":
                if f and g == "N":
                    go("end")  # restored since the cut: the revocation waits for the grant
                else:
                    go("final", g="X" if f else g)
            elif pc == "final":
                open_ = e and (not own if bug == "asks-once" else
                               bug != "instance-only" if away else g in "NW")
                go("list", f=None if e is None else
                   bool(open_) and bug not in ("ignores-grants", "names-no-entry"))
            elif pc == "list":
                # None: an entry of later is a concurrent grant, none of this command's
                go("end", clean=clean or f is False and g != "L")
        return out

    while todo:
        for u in step(todo.popleft()):
            if u not in seen:
                seen.add(u)
                todo.append(u)
    rests = {u[:4] for u in seen if not u[4] and u[7] != 1 and all(p[1] in ("dead", "end") for p in u[5])}
    left = []
    for u in rests:  # undisturbed, on every answer: a revocation, then the grant's own action
        for h in "LR":
            cur = u
            for kind in ("revoke", "regrant"):
                v = cur + ((), ((kind, "look", False, "", False),), 0, moves)
                while v[5][0][1] != "end":
                    nxt = [w for w in step(v) if w[5][0][1] not in ("dead", "open")]
                    v = [w for w in nxt if w[0] == h or not v[4]][0]
                cur = v[:4]
            if cur[0] == "L" or cur[1]:
                left.append((u, h, cur))
    return len(seen), sorted(bad), left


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
    mr, mo, ma = ("maker", "rerun"), ("maker", "resend", "rerun"), ("maker", "resend", "abandon")
    runs = [
        (mr, (2, 2, 1), False),
        (("maker", "abandon"), (2, 2, 1), False),
        (mo, (1, 1, 1), False),
        (ma, (1, 1, 1), False),
        (("maker", "rerun", "rerun"), (2, 1, 1), False),
        (("maker", "rerun", "abandon"), (2, 2, 0), False),
        (ma, (1, 1, 1), True),
        (("maker", "rerun", "abandon"), (1, 1, 1), True),
        (("maker", "resend", "resend", "rerun"), (1, 1, 0), False),
        (("maker", "resend", "rerun", "abandon"), (1, 1, 0), False),
    ]
    controls = [
        ("rerun-goes-on", mo, (0, 0, 0), False),
        ("rerun-goes-on", ("maker", "rerun", "rerun"), (0, 0, 0), False),
        ("rerun-goes-on", ("maker", "rerun", "abandon"), (0, 0, 0), False),
        ("no-lock", mo, (1, 0, 0), False),
        ("maker-no-fsync", mr, (0, 1, 0), False),
        ("taker-no-fsync", mo, (0, 1, 0), False),
        ("resend-consumes", mo, (0, 0, 0), False),
        ("drops-first", mr, (0, 0, 0), False),
        ("no-record", mr, (0, 0, 0), False),
        ("record-no-fsync", mr, (0, 0, 0), False),
        ("record-no-fsync", ("maker", "abandon"), (0, 0, 0), True),
        ("old-no-fsync", ("maker",), (1, 0, 0), False),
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
    print("model 2, a grant and the revocation of its device:")
    for kinds in (("grant", "revoke", "regrant"), ("grant", "revoke", "revoke", "resend"),
                  ("grant", "force", "regrant", "resend"), ("grant", "revoke", "regrant", "resend"),
                  ("grant", "resume", "regrant", "resend"), ("grant", "resume", "revoke", "resend")):
        n, bad, left = pair(kinds)
        ok &= not bad and not left
        print(f"  {'+'.join(kinds):28} {n:7} states  broken: {bad or 'none'}  stuck: {len(left)}")
    for kinds in (("grant", "revoke", "resend"), ("grant", "force", "resend"), ("grant", "revoke", "regrant")):
        n, bad, left = pair(kinds, moves=2)
        ok &= not bad and not left
        print(f"  {'+'.join(kinds):28} {n:7} states  broken: {bad or 'none'}  stuck: {len(left)}, moved there and back")
    print("model 2, wrong on purpose:")
    n, bad, _ = pair(("grant", "revoke", "resend"), "instance-only", 2)
    ok &= bool(bad)
    print(f"  {'instance-only':16} {'grant+revoke+resend':28} {n:7} states  caught by {bad or 'NOTHING'}")
    for bug, kinds in (("consumes", ("grant", "revoke", "regrant")),
                       ("asks-once", ("grant", "revoke", "resend")),
                       ("ignores-grants", ("grant", "revoke", "resend")),
                       ("names-no-entry", ("grant", "force", "resend")),
                       ("names-no-entry", ("grant", "resume", "resend"))):
        n, bad, _ = pair(kinds, bug)
        ok &= bool(bad)
        print(f"  {bug:16} {'+'.join(kinds):28} {n:7} states  caught by {bad or 'NOTHING'}")
    print("OK" if ok else "NOT OK")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
