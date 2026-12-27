"""Generate transcripts.jsonl with the independent §7 judge from review.

Run python3 -B transcripts.py. The refusal cursor can include the bad
message or stop before it. Replay compares acceptance and completion.
"""
import base64, copy, hashlib, json, struct
from pathlib import Path

B, M, W, N = 65536, 131072, 2 << 20, 256
BIND, REPO = "08" * 32, "09" * 32
b64 = lambda b: base64.b64encode(bytes(b)).decode()
un = lambda s: base64.b64decode(s, validate=True)
tag = b"deve.sync.heads\0"


def mask(bits):
    out = bytearray((len(bits) + 7) // 8)
    for i, v in enumerate(bits):
        if v:
            out[i // 8] |= 1 << (i % 8)
    return b64(out)


def bits(s, n):
    raw = un(s)
    if len(raw) != (n + 7) // 8 or (n % 8 and raw[-1] >> (n % 8)):
        raise Bad("mask")
    return [bool(raw[i // 8] >> (i % 8) & 1) for i in range(n)]


def digest(i, entries):
    h = hashlib.sha256(tag + bytes([i]))
    for t, ids in entries:
        h.update(t + struct.pack(">Q", len(ids)) + b"".join(ids))
    return h.hexdigest()


class Bad(Exception):
    pass


def need(x, why):
    if not x:
        raise Bad(why)


# ---- a course -------------------------------------------------------------
class Course:
    def __init__(self):
        self.steps, self.inferred = [], {}

    def src(self, method, **f):
        self.steps.append(dict(by="dialler", method=method, f=f, cite=None))
        return self.steps[-1]

    def rcv(self, cite, method, **f):
        self.steps.append(dict(by="acceptor", method=method, f=f, cite=cite))
        return self.steps[-1]


def pos(n, g=1):
    return dict(generation=b64([g] * 16), number=str(n), prefix="%064x" % (n + 5))


def texts(steps):
    """Renumber like a faulty but consistent sender, so only the state can object."""
    n, num, out = dict(dialler=0, acceptor=0), {}, []
    last = None
    for s in steps:
        n[s["by"]] += 1
        num[id(s)] = n[s["by"]]
        p = dict(binding=BIND, lane="dialler", m=str(n[s["by"]]))
        if s["by"] == "acceptor":
            p["reply"] = str(num.get(id(s["cite"]), last or 1))
        else:
            last = n["dialler"]
        p.update(s["f"])
        out.append([s["by"], json.dumps(dict(jsonrpc="2.0", method=s["method"], params=p), separators=(",", ":"))])
    return out


# ---- the judge --------------------------------------------------------------
def judge(texts, inferred):
    """Index of the first refusal, whether the lane rests between units."""
    msgs = [(by, json.loads(t)) for by, t in texts]
    i = 0
    n = dict(dialler=0, acceptor=0)
    last = {}

    def nxt(by, *methods, cite=None):
        nonlocal i
        if i == len(msgs):
            raise EOFError
        who, m = msgs[i]
        p = m["params"]
        need(who == by, "turn"); need(m["method"] in methods, "state")
        n[by] += 1
        need(p["m"] == str(n[by]), "number")
        need((p.get("reply") == str(cite)) if cite else "reply" not in p, "reply")
        i += 1
        last["m"] = n[by]
        return m["method"], p

    S, R = "dialler", "acceptor"
    try:
        _, h = nxt(S, "Hello")
        need((h["repo"], h["message"], h["part"], h["window"], h["items"]) == (REPO, M, B, W, N) and not un(h["versions"])[0] & 1, "profile")
        _, cut = nxt(S, "Cut"); cm = last["m"]
        H = int(cut["heads"]); ds = cut.get("digests")
        need((ds is not None) == (H > N), "digests")
        listed = [True] * 256
        rest = H
        if ds:
            _, d = nxt(R, "Diff", cite=cm)
            listed = bits(d["mask"], 256)
            for g in range(256):
                if not listed[g]:
                    dg, k = inferred.get(str(g), (None, 0))
                    need(dg == ds[g], "inferred"); rest -= k
            need(rest >= 0, "inferred total")
        _, d = nxt(S, "Dir")
        nt = int(d["targets"])
        need(int(d["heads"]) == rest, "dir heads"); need(nt <= rest and (nt > 0 or rest == 0), "dir")
        seen, entries, neg, prev = set(), {}, False, None
        missing = 0

        def paged(method, key):
            nonlocal neg, missing
            off, tot, previd, all_ids = 0, None, None, []
            while True:
                _, p = nxt(S, method); m = last["m"]
                key(p, off == 0)
                tot = tot if tot is not None else int(p["total"])
                need(int(p["total"]) == tot and int(p["offset"]) == off and 1 <= len(p["ids"]) <= N, "page")
                for x in p["ids"]:
                    need(previd is None or x > previd, "order"); need(x not in seen, "fresh"); seen.add(x); previd = x
                all_ids += p["ids"]; off += len(p["ids"])
                need(off <= tot, "total")
                yield p, off, tot
                _, a = nxt(R, "Have", cite=m)
                absent = bits(a["mask"], len(p["ids"])).count(False)
                missing += absent
                neg |= absent > 0
                if off == tot:
                    entries[p.get("target")] = all_ids
                    return

        done_heads = 0
        for k in range(nt):
            cur = None

            def key(p, first):
                nonlocal cur, prev
                t = un(p["target"])
                if first:
                    need(len(t) == 33 and (t[0] == 2 or t[0] < 2 and not any(t[1:])), "target")
                    need(prev is None or t > prev, "target order"); need(listed[t[1]], "unlisted"); cur = prev = t
                    # what is left has to hold one head for each later target
                    need(int(p["total"]) <= rest - done_heads - (nt - k - 1), "budget")
                need(t == cur, "target change")
            for p, off, tot in paged("Heads", key):
                pass
            done_heads += tot
        # The totals and the digests: §7 gives no place, so accept any point up to Boundary.
        need(done_heads == rest, "head total")
        by = {}
        for t, ids in entries.items():
            by.setdefault(un(t)[1], []).append((un(t), [bytes.fromhex(x) for x in ids]))
        if ds:
            for g in range(256):
                if listed[g]:
                    need(digest(g, sorted(by.get(g, []))) == ds[g], "digest")
        work = neg
        rounds = probes = 0
        while True:
            who, m = msgs[i] if i < len(msgs) else (None, None)
            if m is None:
                raise EOFError
            if m["method"] != "Probe":
                break
            need(neg, "probe without work"); neg = False

            def key(p, first):
                need(p["round"] == str(rounds), "round")
            for p, off, tot in paged("Probe", key):
                pass
            rounds += 1; probes += tot
        _, b = nxt(S, "Boundary"); bm = last["m"]
        need((int(b["rounds"]), int(b["probes"])) == (rounds, probes), "boundary")
        _, hint = nxt(R, "Hint", cite=bm)
        exact = hint["summary"] == "exact"
        need(work or exact, "hint without work")
        if not exact:
            q = hint["summary"]["bloom"]; k = int(q["count"])
            need(len(un(q["bitmap"])) == (10 * k + 7) // 8 <= B and len(un(q["salt"])) == 16, "bitmap")
            e = q["exceptions"]
            if e == "overflow":
                need(k > 256, "overflow")
            else:
                need(len(e["list"]) <= min(N, k) and e["list"] == sorted(set(e["list"])), "exceptions")
        at, follow, gap = cut["position"], False, False
        while True:
            _, p = nxt(S, "Plan"); pm = last["m"]
            if follow:
                need(p["position"]["generation"] == at["generation"] and int(p["position"]["number"]) > int(at["number"]), "position")
            else:
                need(p["position"] == at, "position")
            at = p["position"]
            P, L, Z = int(p["pages"]), int(p["slots"]), int(p["bytes"])
            need(follow or work or P == 0, "offers without work")
            need(follow or L >= missing or any(un(p["skipped_versions"])), "missing offers")
            need(P <= L and (L + N - 1) // N <= P and 70 * L <= Z <= P * W, "plan")
            got = sz = 0; ids = set()
            for k in range(P):
                if Z > B:
                    meth, q = nxt(R, "Queued", "Ready", cite=pm); need(q["index"] == str(k), "index")
                    if meth == "Queued":
                        _, q = nxt(R, "Ready", cite=pm); need(q["index"] == str(k), "index")
                _, g = nxt(S, "Page"); gm = last["m"]
                need(g["index"] == str(k), "index"); sl = g["slots"]
                need(1 <= len(sl) <= N and all(70 <= s["length"] for s in sl) and sum(s["length"] for s in sl) <= W, "slots")
                need(not ((follow or exact) and g["mode"] != "exact"), "mode")
                got += len(sl); sz += sum(s["length"] for s in sl)
                left = P - k - 1
                need(got <= L and sz <= Z and left <= L - got <= left * N and 70 * (L - got) <= Z - sz <= left * W, "sum")
                for s in sl:
                    need(s["id"] not in ids, "repeat"); ids.add(s["id"])
                take = [True] * len(sl)
                if g["mode"] == "exact":
                    _, w = nxt(R, "Want", cite=gm); take = bits(w["mask"], len(sl))
                z = sum(s["length"] for s, t in zip(sl, take) if t)
                for j in range((z + B - 1) // B):
                    _, q = nxt(S, "Part")
                    need(q["page"] == str(k) and q["index"] == str(j) and len(un(q["bytes"])) == min(B, z - j * B), "part")
                meth, q = nxt(R, "Recorded", "Deferred", cite=gm); need(q["page"] == str(k), "page")
                if meth == "Deferred":
                    d = bits(q["mask"], len(sl)); need(any(d) and all(t or not x for t, x in zip(take, d)), "deferred"); gap = True
            _, e = nxt(S, "End"); em = last["m"]
            need((e["pages"], e["slots"]) == (str(P), str(L)) and got == L and sz == Z, "end")
            meth, q = nxt(R, "Incomplete" if gap else "Done", cite=em)
            need(q["position"] == at, "done position")
            if not gap:
                need(("head_gap" in q) != follow, "head gap"); s = un(q["states"])
                need(len(s) == 1 and s[0] < 16 and (s[0] == 0) == (L == 0), "states")
            follow = True
            if i == len(msgs):
                return None, True, ""
    except EOFError:
        return None, False, False
    except Bad as e:
        return i, False, str(e)


def example(fault):
    c = Course()
    versions = bytearray(8192)
    versions[0] = 3 if fault == "M3" else 2
    c.src("Hello", repo=REPO, versions=b64(versions), message=M, part=B, window=W, items=N)
    a, b = bytes(33), b"\1" + bytes(32)
    ids = ["%064x" % i for i in range(1, 7)]
    wide = fault in ("wide", "C2", "M4")
    extra = 256 if wide else 0
    ds = [digest(i, [(a, list(map(bytes.fromhex, ids[:2]))),
                     (b, [bytes.fromhex(ids[2])])] if i == 0 else []) for i in range(256)]
    if wide:
        group = b"\2\1" + bytes(31)
        ds[1] = digest(1, [(group, [i.to_bytes(32, "big") for i in range(10, 266)])])
    cut = c.src("Cut", position=pos(1), heads=str(3 + extra + (fault == "C11")))
    if wide and fault != "M4":
        cut["f"]["digests"] = ds
        diff = [fault != "C2"] + [False] + [True] * 254
        c.rcv(cut, "Diff", mask=mask(diff))
        c.inferred["1"] = [ds[1], extra]
        if fault == "C2":
            c.inferred["0"] = [ds[0], 3]
            cut["f"]["heads"] = "262"
    c.src("Dir", targets="2", heads=str(3 + (fault == "C11")))
    if fault == "M5":
        a = bytes(32) + b"\1"
    if fault == "C1":
        a, b = b, a
    for i, target in enumerate((a, b if fault == "C4" else a, b)):
        q = c.src("Heads", target=b64(target), offset=str(int(i == 1)),
                  total=str(1 if i == 2 else 3 if i == 1 and fault == "C10" else 2), ids=[ids[i]])
        c.rcv(q, "Have", mask=mask([i != 0 or fault in ("C6", "P5")]))
    probe = fault != "P5"
    if probe:
        q = c.src("Probe", round=str(int(fault == "C7")), total="1", offset="0", ids=[ids[3]])
        c.rcv(q, "Have", mask=mask([True]))
    q = c.src("Boundary", rounds=str(int(probe) + (fault == "C8")), probes=str(int(probe)))
    exact = fault in ("T4", "P5")
    exceptions = "overflow" if fault == "M6" else dict(list=ids[:2][::-1 if fault == "M7" else 1])
    summary = dict(bloom=dict(salt=b64(bytes(16)), count="2", bitmap=b64(bytes(3)), exceptions=exceptions))
    c.rcv(q, "Hint", summary="exact" if exact else summary)
    for unit in range(2):
        at = pos(unit + 1 + (fault == "P2"), 2 if unit and fault == "P1" else 1)
        c.src("Plan", position=at, pages="1", slots="2", bytes="140", skipped_versions=b64(bytes(8192)))
        direct = (not unit and fault == "T4") or (unit and fault == "P6")
        q = c.src("Page", index=str(int(fault == "T1")), mode="direct" if direct else "exact",
                  slots=[dict(id=x, length=70) for x in (ids[0], ids[4 + unit])])
        if not direct:
            c.rcv(q, "Want", mask=mask([True, False]))
        c.src("Part", page="0", index=str(int(fault == "T5")), bytes=b64(bytes(140 if direct else 70)))
        if fault == "P7":
            c.rcv(q, "Deferred", page="0", mask=mask([True, False]))
        else:
            c.rcv(q, "Recorded", page="0")
        end = c.src("End", pages="1", slots="2")
        if fault == "P7":
            c.rcv(end, "Incomplete", position=pos(99))
        else:
            c.rcv(end, "Done", position=pos(99) if fault == "P3" else at,
                  states=b64([{"M8": 16, "P4": 0}.get(fault, 1)]), **({} if unit else dict(head_gap=False)))
    return c


def generate():
    cases = "valid wide M3 M4 M5 M6 M7 M8 P1 P2 P3 P4 P5 P6 P7 C1 C2 C4 C6 C7 C8 C10 C11 T1 T4 T5"
    for name in cases.split():
        c = example(name)
        steps = texts(c.steps)
        fail, done, note = judge(steps, c.inferred)
        assert (fail is None) == done == (name in ("valid", "wide")), name
        # Keep only a refusing prefix, so another later check cannot hide the fault.
        if fail is not None:
            steps = steps[:fail + int(note == "probe without work")]
        yield json.dumps(dict(name=name, inferred=c.inferred, steps=steps, fail=fail, done=done, note=note))


if __name__ == "__main__":
    Path(__file__).with_name("transcripts.jsonl").write_text("\n".join(generate()) + "\n")
