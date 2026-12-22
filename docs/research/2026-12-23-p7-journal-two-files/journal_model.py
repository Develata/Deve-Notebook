"""The journal as two files (D101): S2 1.8 as a transition function, explored
exhaustively. It covers what twofacts.py leaves out.

Model 1, one request r: the entry Q and the outcome O in journal/ (j) and in
rejected/ (r), each name with the values a power loss may leave on disk (any
subset of the directory's changes since its last fsync). Processes: the maker, a
re-run of the same action, another command's recovery, abandon. `request resend`
and `request list --status` do a prefix of the re-run's steps, so a re-run killed
there covers them. Kills, lost connections, messages handled after their sender
died, restores of the store, power losses, damaged files.

A restore stops the host, so no message survives it. A file is whole once it was
fsynced before its link. In rejected/ a request has one entry, named by its digest,
and one outcome for each judgment, whose name holds its checksum. There, Q is 1 when
it is the same file as in journal/, and "o" when an earlier history of the store left
it: the same request, filed then and published again since.

The lock is the entry's flock: X for the maker and for whoever gives a result or
removes, S for whoever settles an orphan. Nobody waits.

Checked in every state ("told" is the result given last):
  repeat    a re-run makes a second request although r has, or may have, an
            effect in this history that the user was not told of
  late      r takes effect after a second request was made, though the user had
            been told that it did not commit
  filed     r takes effect after this entry was filed
  half      an entry in rejected/ without any outcome (unless an outcome was damaged:
            the whole one then takes its place, while journal/ has both files)
  lost      r was sent, nobody was told, and Q is gone
  material  a rejection was told, and neither Q with that outcome in rejected/ nor
            Q in journal/ is there
  gave-up   abandon removes a request that is not waiting
Then: from every state at rest, one undisturbed re-run (or abandon, for an answer
that is not terminal) empties journal/, and what it tells is what the store holds.
"""
import sys
from collections import deque
from itertools import product
from multiprocessing import Pool

JQ, JO, RQ, RO, KO = range(5)
OUT = {"R": RO, "K": KO}
FILED = (RQ, RO, KO)


def fresh(v):
    return (v, frozenset([v]))


def setn(fs, n, v):
    fs = list(fs)
    fs[n] = (v, fs[n][1] | {v})
    return tuple(fs)


def sync(fs, names):
    fs = list(fs)
    for n in names:
        fs[n] = fresh(fs[n][0])
    return tuple(fs)


# state: host, eff, sent, told, second, net, fs, restores, losses, damages, hurt, procs
# hurt: 1 once Q was damaged, 2 once O was
# proc: (kind, pc, answer, lock)
def initial(kinds, budget, conflict, old=False):
    rest, loss, dmg = budget
    fs = tuple(map(fresh, (0, 0, "o", "R", 0) if old else (0,) * 5))
    return ("K" if conflict else "N", 0, False, "-", False, (), fs, rest, loss, dmg, 0,
            tuple((k, "m-link" if k == "maker" else "look", None, "X" if k == "maker" else "")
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
        if d["eff"] > eff and f[RQ][0] == 1:
            fail("filed", s)
        if f[RQ][0] and not f[RO][0] and not f[KO][0] and not d["hurt"] & 2:
            fail("half", s)
        if d["sent"] and d["told"] == "-" and not f[JQ][0] and not d["hurt"] & 1:
            fail("lost", s)
        if d["told"] in OUT and not (f[RQ][0] and f[OUT[d["told"]]][0]) \
                and not f[JQ][0] and not d["hurt"] & 1:
            fail("material", s)
        out.append((d["host"], d["eff"], d["sent"], d["told"], d["second"], d["net"], f,
                    d["rest"], d["loss"], d["dmg"], d["hurt"], d["procs"]))

    def lost_conn(p):
        kind, pc, ans, lk = p
        if pc in ("send", "wait"):
            return (kind, "ask" if kind == "maker" else "state", None, lk)
        return p

    vis = [n[0] for n in fs]
    if rest and sent:
        mk(host="N", eff=0, second=False, net=(), rest=rest - 1,
           procs=tuple(lost_conn(p) for p in procs))
    if loss:
        # a command that has not looked yet may as well start after the power is back
        dead = tuple((k, pc if pc in ("end", "look") else "dead", None, "")
                     for k, pc, _, _ in procs)
        for disk in product(*(n[1] for n in fs)):
            mk(fs=tuple(map(fresh, disk)), net=(), loss=loss - 1, procs=dead)
    if dmg:
        for n in (JQ, JO):
            if vis[n] and vis[n] != "D":
                m = list(fs)
                # one file under two names, but for an older one in rejected/
                worse = lambda v: "D" if v and v != "o" else v
                for k in (JQ, RQ) if n == JQ else (JO, OUT.get(vis[JO], JO)):
                    m[k] = (worse(fs[k][0]), frozenset(map(worse, fs[k][1])))
                mk(fs=tuple(m), dmg=dmg - 1, hurt=hurt | (1 if n == JQ else 2))
    for i in sorted(set(net)):
        left = list(net)
        left.remove(i)
        left = tuple(left)
        for h, e in {"N": [("C", 1), ("R", 0), ("W", 0), ("N", 0)], "W": [("C", 1), ("R", 0), ("W", 0)],
                     "C": [("C", 0)], "R": [("R", 0)], "K": [("K", 0)]}[host]:
            kind, pc, _, lk = procs[i]
            base = dict(host=h, eff=eff + e, net=left)
            if pc == "wait":
                mk(i, (kind, "got", h, lk), **base)
                mk(i, lost_conn(procs[i]), **base)
            else:
                mk(**base)

    # "result given, removal cut short": Q is the file in rejected/. The digest in the
    # name is Q's, or O's when Q is damaged.
    filed = vis[JQ] == vis[RQ] and (vis[JQ] == 1 or vis[JQ] == "D" and vis[JO] in ("C", "R", "K"))
    others = lambda i, modes: any(p[3] and p[3] in modes for j, p in enumerate(procs) if j != i)
    for i, (kind, pc, ans, lk) in enumerate(procs):
        if pc in ("dead", "end"):
            continue
        mk(i, (kind, "dead", None, ""))
        go = lambda pc, ans=ans, lk=lk, **kw: mk(i, (kind, pc, ans, lk), **kw)
        end = lambda **kw: mk(i, (kind, "end", None, ""), **kw)
        if pc == "m-link":
            go("send" if bug == "maker-no-fsync" else "m-sync", fs=setn(fs, JQ, 1))
        elif pc == "m-sync":
            go("send", fs=sync(fs, (JQ, JO)))
        elif pc == "send":
            go("wait", net=tuple(sorted(net + (i,))), sent=True)
        elif pc == "look":
            if not vis[JQ]:
                if vis[JO]:  # a leftover, once it is durable that Q is gone
                    go("look", fs=setn(sync(fs, (JQ, JO)), JO, 0))
                elif kind == "rerun":
                    if not hurt & 1 and ((eff and told not in "CA") or (sent and told == "-")):
                        fail("repeat", s)
                    # a second request, unless r was never sent. The fsync of journal/
                    # for its own entry makes r's unlinks durable before it is sent
                    end(second=sent, fs=sync(fs, (JQ, JO)))
                else:
                    end()
            elif vis[JQ] == "D" and not filed:
                if kind == "abandon" and not others(i, "SX"):
                    go("d-fj", vis[JO] if vis[JO] in ("C", "R", "K") else "A", "X")
                else:
                    end()
            elif others(i, "X"):
                end()
            else:
                go("state" if bug == "taker-no-fsync" else "fj", None, "S")
        elif pc == "d-fj":
            # it can never be sent: its outcome is given as it was recorded
            f = sync(fs, (JQ, JO))
            if ans == "A":
                go("l-uq", fs=f, told="A")
            else:
                go("tell", fs=f)
        elif pc == "fj":
            go("state", fs=sync(fs, (JQ, JO)))
        elif pc == "state":
            if not vis[JQ] or vis[JQ] == "D" and not filed:
                end()
            elif filed and bug != "pair-ignored":
                if others(i, "SX"):
                    end()
                else:
                    go("l-fr", "read", "X")
            elif kind == "other" and vis[JO] and vis[JO] != "D":
                end()
            elif bug == "tells-unconfirmed" and vis[JO] and vis[JO] != "D":
                go("ex", vis[JO])
            else:
                go("ask")
        elif pc == "ask":
            f = setn(fs, JO, 0) if host in "NW" and vis[JO] else fs
            if host in "CR":
                go("got", host)
            elif host == "K":
                go("pub", "K") if kind == "abandon" else end()
            elif kind == "abandon":
                go("ab-x", fs=f) if host == "W" else end(fs=f)
            else:
                go("send", fs=f)
        elif pc == "got":
            if ans in "NWK":  # N: a refusal that the host does not record
                end()
            elif kind == "other" or ans == "R" or vis[JO] not in (0, ans):
                go("pub")
            else:
                go("ex")
        elif pc == "pub":
            # link, or rename over a file that is damaged or says otherwise
            go("pub-sync", fs=setn(fs, JO, ans))
        elif pc == "pub-sync":
            f = sync(fs, (JQ, JO))
            if kind == "other":
                end(fs=f)
            else:
                go("ex", fs=f)
        elif pc == "ex":
            # telling and removing need the exclusive lock, and a second look
            if kind == "maker" or bug == "tells-under-shared":
                go("tell")  # the maker has held it all along
            elif others(i, "SX"):
                end()
            elif not vis[JQ] or filed or vis[JO] not in ((0, "C") if ans == "C" else (ans,)):
                go("look", None, "")  # someone settled it again meanwhile
            else:
                go("tell" if bug in ("one-confirm", "tells-unconfirmed")
                   else "confirm", lk="X")
        elif pc == "confirm":
            # the host's word once more, now that nobody else can send
            if host == ans:
                go("tell")
            else:
                go("look", None, "")
        elif pc == "tell":
            go("l-ro" if ans in OUT else "l-uq", told=ans)
        elif pc == "ab-x":
            if others(i, "SX"):
                end()
            elif vis[JQ] != 1 or vis[JO]:
                go("look", None, "")
            elif host == "W" or bug == "abandon-asks-once":
                if host != "W":
                    fail("gave-up", s)
                go("l-uq", "A", "X", told="A")
            else:
                go("look", None, "")
        elif pc == "l-ro":
            # a file that has the name says the same, unless it is damaged
            o = OUT[ans]
            if vis[o] == "D" and vis[JO] != "D":
                go("l-ro", fs=setn(fs, o, 0))
            else:
                go("l-rq" if bug == "one-fsync-pair" else "l-fo",
                   fs=fs if vis[o] else setn(fs, o, vis[JO] or ans))
        elif pc == "l-fo":
            go("l-rq", fs=sync(fs, FILED))
        elif pc == "l-rq":
            if vis[RQ] == "D" and vis[JQ] != "D":
                go("l-rq", fs=setn(fs, RQ, 0))
            else:
                go("l-uq" if bug == "pair-no-fsync" else "l-fr",
                   fs=fs if vis[RQ] else setn(fs, RQ, vis[JQ]))
        elif pc == "l-fr":
            go("l-uq", fs=sync(fs, FILED))
        elif pc == "l-uq":
            go("l-uo", fs=setn(fs, JQ, 0))
        elif pc == "l-uo":
            go("l-fj", fs=setn(fs, JO, 0))
        elif pc == "l-fj":
            f = sync(fs, (JQ, JO))
            if ans == "read":
                go("look", None, "", fs=f)
            else:
                end(fs=f)
    return out


def explore(kinds, budget, conflict=False, bug=None, old=False):
    s0 = initial(kinds, budget, conflict, old)
    seen, todo, bad = {s0}, deque([s0]), {}
    fail = lambda name, s: bad.setdefault(name, s)
    while todo:
        for t in steps(todo.popleft(), bug, fail):
            if t not in seen:
                seen.add(t)
                todo.append(t)
    return seen, bad


def stuck(seen, bug=None):
    """Every state at rest, then undisturbed commands, on every answer of the host."""
    rests, bad = set(), []
    for s in seen:
        if s[5] or any(p[1] not in ("dead", "end") for p in s[11]):
            continue
        if s[6][JQ][0] or s[6][JO][0]:
            rests.add((s[0], s[1], s[2], s[3], s[4], (), s[6], 0, 0, 0, s[10]))
    for r in rests:
        for h in ("C", "R", "W") if r[0] in "NW" else (r[0],):
            cur = r
            for kind in ("rerun", "abandon"):
                t = cur + (((kind, "look", None, ""),),)
                for _ in range(40):
                    nxt = [u for u in steps(t, bug, lambda *a: None) if u[11][0][1] != "dead"]
                    if t[5]:
                        nxt = [u for u in nxt if u[0] == h and u[11][0][1] == "got"]
                    if not nxt:
                        break
                    t = nxt[0]
                if cur[6][RQ][0] != 1 and not t[6][JQ][0] and cur[6][JQ][0] == 1 \
                        and t[3] != t[0] and (t[3], t[0]) != ("A", "W"):
                    bad.append(("misinformed", r, h, t))
                cur = t[:11]
            if cur[6][JQ][0] or cur[6][JO][0]:
                bad.append((r, h, cur))
    return len(rests), bad


# Model 2: two orphans A before B, and who may send what.
def order(kinds, bug=None):
    """state: judgedA, judgedB, presentA, net, procs (kind, item, pc, lock)

    presentA is "-" once a process passed A by the rules: it got no answer after
    three reconnections, or the answer was `waiting`."""
    s0 = (False, False, True, (), tuple((k, 0, "lock", "") for k in kinds))
    seen, todo, bad = {s0}, deque([s0]), []
    while todo:
        s = todo.popleft()
        judged, present, net, procs = [s[0], s[1]], s[2], s[3], s[4]
        nxt = []

        def mk(i, proc, judged=judged, present=present, net=net):
            p = list(procs)
            if i is not None:
                p[i] = proc
            nxt.append((judged[0], judged[1], present, net, tuple(p)))

        for m in sorted(set(net)):
            i, x = m
            left = list(net)
            left.remove(m)
            if x == 1 and not judged[1] and not judged[0] and present is True:
                bad.append(s)
            j = list(judged)
            j[x] = True
            kind, item, pc, lk = procs[i]
            if pc == "wait" and item == x:
                mk(i, (kind, x, "give", lk) if kind == "rerun" and x == 0
                   else (kind, x + 1, "lock", ""), judged=j, net=tuple(left))
                mk(i, (kind, x, "ask", lk), judged=j, net=tuple(left))
            else:
                mk(None, None, judged=j, net=tuple(left))
        for i, (kind, x, pc, lk) in enumerate(procs):
            if pc in ("dead", "end"):
                continue
            mk(i, (kind, x, "dead", ""))
            held = [p[3] for j, p in enumerate(procs) if j != i and p[1] == x and p[3]]
            mode = "X" if bug == "exclusive" or (bug == "abandon-asks-exclusive"
                                                and kind == "abandon") else "S"
            free = not held if mode == "X" else "X" not in held
            if x == 2 or (kind == "abandon" and x == 1):
                mk(i, (kind, x, "end", ""))
            elif pc == "lock":
                if (x == 0 and not present) or not free:
                    mk(i, (kind, x + 1, "lock", ""))
                else:
                    mk(i, (kind, x, "ask", mode))
            elif pc == "ask":
                if kind == "abandon":
                    mk(i, (kind, x, "hold", lk), present=present and "-")  # a waiting claim
                    mk(i, (kind, x, "end", ""))         # unknown: refused
                elif judged[x]:
                    mk(i, (kind, x, "give", lk) if kind == "rerun" and x == 0
                       else (kind, x + 1, "lock", ""))
                else:
                    mk(i, (kind, x, "send", lk))
                    mk(i, (kind, x + 1, "lock", ""), present=present and "-" if x == 0 else present)
            elif pc == "send":
                mk(i, (kind, x, "wait", lk), net=tuple(sorted(net + ((i, x),))))
            elif pc == "give":
                mk(i, (kind, x, "end", "") if held else (kind, x, "gives", "X"))
            elif pc == "gives":
                mk(i, (kind, x + 1, "lock", ""), present=False)
            elif pc == "hold":
                mk(i, (kind, x, "end", "") if held else (kind, x, "remove", "X"))
            elif pc == "remove":
                mk(i, (kind, x, "end", ""))             # the second answer is another
                mk(i, (kind, x, "end", ""), present=False)
        for t in nxt:
            if t not in seen:
                seen.add(t)
                todo.append(t)
    return len(seen), bad


# Model 3: a temporary file without the journal lock.
def temporaries(cleaners, bug=None):
    """state: name there, publisher (pc, lock), cleaners (pc, lock)"""
    s0 = (False, ("create", ""), tuple(("list", "") for _ in range(cleaners)))
    seen, todo, bad = {s0}, deque([s0]), []
    while todo:
        s = todo.popleft()
        there, (pc, lk), cl = s
        nxt = [(there, ("dead", ""), cl)] if pc not in ("dead", "done") else []
        shared = any(c[1] for c in cl)
        if pc == "create":
            nxt.append((True, ("lock", ""), cl))
        elif pc == "lock":
            nxt.append((there, ("retry", ""), cl) if shared else
                       (there, ("link" if bug == "no-check" else "check", "X"), cl))
        elif pc == "check":
            nxt.append((there, ("link" if there else "retry", lk if there else ""), cl))
        elif pc == "link":
            if not there:
                bad.append(s)
            nxt.append((False, ("done", ""), cl))
        for i, (cpc, clk) in enumerate(cl):
            def put(c, there=there, i=i):
                nxt.append((there, (pc, lk), cl[:i] + (c,) + cl[i + 1:]))
            if cpc == "list" and there:
                put(("open", ""))
            elif cpc == "open":
                if bug == "no-lock":
                    put(("unlink", ""))
                else:
                    put(("list", "") if lk == "X" else ("unlink", "S"))
            elif cpc == "unlink":
                put(("list", ""), there=False)
        for t in nxt:
            if t not in seen:
                seen.add(t)
                todo.append(t)
    return len(seen), bad


def run(case):
    kinds, budget, start = case
    seen, bad = explore(kinds, budget, start is True, None, start == "old")
    n, left = stuck(seen)
    label = {True: "conflict", False: "", "old": "old pair"}[start]
    lines = [f"  {'+'.join(kinds):27} {budget} {label:8} {len(seen):8} states  "
             f"broken: {sorted(bad) or 'none'}  stuck: {len(left)} of {n}"]
    lines += [f"      {name} {s}" for name, s in list(bad.items())[:3]]
    lines += [f"      {x}" for x in left[:2]]
    return "\n".join(lines), not bad and not left


def main():
    ok = True
    print("model 1: budgets are (restores, power losses, damaged files)")
    runs = [
        (("maker", "rerun"), (1, 1, 1), False),
        (("maker", "abandon"), (1, 1, 1), False),
        (("maker", "other", "rerun"), (1, 1, 0), False),
        (("maker", "other", "rerun"), (0, 0, 1), False),
        (("maker", "rerun", "rerun"), (1, 1, 0), False),
        (("maker", "other", "abandon"), (1, 1, 0), False),
        (("maker", "rerun", "abandon"), (1, 1, 0), False),
        (("maker", "other", "abandon"), (1, 1, 1), True),
        (("maker", "rerun", "abandon"), (1, 1, 1), True),
        (("maker", "other", "rerun"), (1, 1, 1), False),
        (("maker", "rerun", "rerun"), (2, 1, 1), False),
        (("maker", "rerun", "abandon"), (2, 2, 0), False),
        (("maker", "other", "rerun", "abandon"), (1, 1, 0), False),
        (("maker", "rerun", "abandon"), (1, 1, 0), "old"),
        (("maker", "other", "rerun"), (1, 1, 1), "old"),
        (("maker", "rerun", "rerun"), (2, 1, 0), "old"),
    ]
    # the runs are independent, the slow ones first; four at a time
    with Pool(4) as pool:
        lines = pool.map(run, reversed(runs), chunksize=1)
    for line, good in reversed(lines):
        ok &= good
        print(line)
    print("model 1, wrong on purpose:")
    for bug, kinds, budget in [
        ("maker-no-fsync", ("maker", "rerun"), (0, 1, 0)),
        ("taker-no-fsync", ("maker", "other", "rerun"), (0, 1, 0)),
        ("pair-no-fsync", ("maker", "rerun"), (0, 1, 0)),
        ("tells-unconfirmed", ("maker", "other", "rerun"), (1, 0, 0)),
        ("one-confirm", ("maker", "other", "rerun"), (1, 1, 0)),
        ("tells-under-shared", ("maker", "rerun", "rerun"), (1, 0, 0)),
        ("one-fsync-pair", ("maker", "rerun", "abandon"), (1, 1, 0)),
        ("pair-ignored", ("maker", "rerun", "rerun"), (1, 1, 0)),
        ("abandon-asks-once", ("maker", "other", "abandon"), (0, 0, 0)),
    ]:
        seen, bad = explore(kinds, budget, False, bug)
        found = sorted(bad) + (["at rest"] if stuck(seen, bug)[1] else [])
        ok &= bool(found)
        print(f"  {bug:22} {'+'.join(kinds):20} {len(seen):8} states  "
              f"caught by {found or 'NOTHING'}", flush=True)
    print("model 2, the order of two orphans:")
    for kinds in (("other",) * 2, ("other",) * 3, ("other", "other", "abandon"),
                  ("other", "rerun", "abandon")):
        n, bad = order(kinds)
        ok &= not bad
        print(f"  {'+'.join(kinds):24} {n:8} states  out of order: {len(bad)}")
    for bug, kinds in (("exclusive", ("other",) * 2),
                       ("abandon-asks-exclusive", ("other", "abandon"))):
        n, bad = order(kinds, bug)
        ok &= bool(bad)
        print(f"  wrong: {bug:24} out of order: {len(bad) or 'NOT CAUGHT'}")
    print("model 3, temporary files:")
    for k in (1, 2):
        n, bad = temporaries(k)
        ok &= not bad
        print(f"  {k} cleaners {n:5} states  link without its file: {len(bad)}")
    for bug in ("no-lock", "no-check"):
        n, bad = temporaries(2, bug)
        ok &= bool(bad)
        print(f"  wrong: {bug:10} {len(bad) or 'NOT CAUGHT'}")
    print("OK" if ok else "NOT OK")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
