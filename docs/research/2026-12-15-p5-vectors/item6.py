"""P5-0, owner item 6 ("S1 as signed"): ranges next to a hidden target.

Imported by gen_vectors.py, which runs it under --check; not a script of its own.

S1 §3 ("How ranges are split", docs/work/2-s1.md) splits a splice's run into
one range per inner gap where `C` holds new characters. Once a target is
hidden in `C`, visible order cannot tell on which side of it a new character
sits, so every range here is computed from the document's full order
(FugueMax's, hidden characters included), given as input, never from a
hand-written range table. The record bytes and fingerprints are S1's, through
the functions of docs/research/2026-12-05-s1-record-vectors/gen_record_vectors.py,
imported by path; reproducing S1's published X2 shows the encoding is the same.

The rules applied, with their sources:

- a new character is one visible in `C` and not visible in `B` (P5 spec,
  "The hidden-order query", the trigger), so an old ID an `Undo` restored counts;
- per splice, in `B`'s coordinates (S1 §3, "How ranges are split"): each
  maximal run of targets hidden in `C` is `[lo, hi)`, `RunBroken`; each gap
  inside the run with a new character in it, by the full order, is `[g, g)`,
  `RunBroken`; for an insert, or the outer gap a single-character replace uses,
  a gap whose neighbours are not adjacent in `C` is `[p, p)`, `GapBroken`
  (a single-character replace with both gaps dirty gives its left gap);
- ranges sorted by `(splice_index, lo, hi, reason)`, repeats removed (S1 errata
  U14, D4);
- a hunk per failing range (S1 §3, `Hunk`): anchors are the nearest characters
  of `B` before and after the range still visible in `C`; `intruding_C` is the
  characters of `C` not in `B` strictly between the anchors, each listed in the
  first hunk, in hunk order, whose anchors enclose it (S1:232); `missing` is,
  for a run range, its targets hidden in `C`, and for a gap range, those of the
  gap's two neighbours hidden in `C`, each with its nearest surviving
  neighbours (S1 errata U11, D3, F2); a failing splice's `surviving_C` is its
  targets still visible in `C`;
- the code of a refusal is `BaseConflict:` and the first hunk's reason (S1
  errata, the X9 row);
- the hidden-order query's trigger (P5 spec, "Its trigger"): once per slot of
  `C` (between two consecutive characters of `B` still visible in `C`, or the
  start or the end) holding a target of the splice hidden in `C`, a new
  character, and an inner gap of the splice's run; slots deduplicated per
  command.

Ambiguous slides (`AmbiguousSlide`) are out of scope: owner item 6 does not
name one, and S1's X8 and X10 stay in S1's own set.
"""
import copy
import importlib.util
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
S1_GEN = os.path.join(HERE, "..", "2026-12-05-s1-record-vectors", "gen_record_vectors.py")
S1_JSON = os.path.join(HERE, "..", "2026-12-05-s1-record-vectors", "vectors.json")
OUT = os.path.join(HERE, "vectors_item6.json")

RUN, GAP = 1, 2
REASON_NAME = {1: "RunBroken", 2: "GapBroken", 3: "AmbiguousSlide"}


class CheckFailed(Exception):
    pass


def check(cond, msg):
    """An explicit check, which `python -O` does not remove."""
    if not cond:
        raise CheckFailed(msg)


def load_s1():
    spec = importlib.util.spec_from_file_location("gen_record_vectors", S1_GEN)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


# ------------------------------------------------------------ the full order
class Doc:
    """A document's full order: each character `(op, offset, char, vis_B, vis_C)`.

    `op` is a fixture label; `ids` maps it to its 32 bytes.
    """

    def __init__(self, chars, ids):
        self.chars = chars
        self.ids = ids
        self.b = [i for i, c in enumerate(chars) if c[3]]  # B's characters, by full index
        self.c = [i for i, c in enumerate(chars) if c[4]]  # C's characters, by full index
        self.new = [i for i, c in enumerate(chars) if c[4] and not c[3]]
        self.cpos = {i: k for k, i in enumerate(self.c)}

    def text(self, which):
        return "".join(c[2] for c in self.chars if c[3 if which == "B" else 4])

    def vis_c(self, k):
        """Is B's character k still visible in C?"""
        return self.chars[self.b[k]][4]

    def full(self, k):
        """The full index of B's gap side: B's character k, or the sentinels."""
        if k < 0:
            return -1
        if k >= len(self.b):
            return len(self.chars)
        return self.b[k]

    def gap_of(self, n):
        """The gap of B, `g` between B's characters g - 1 and g, that the character at
        full index n sits in, by the full order."""
        return sum(1 for i in self.b if i < n)

    def adjacent_in_c(self, g):
        """S2 §2.2: gap g's two neighbours of B (or the sentinels) are still visible and
        adjacent in C."""
        if g > 0 and not self.vis_c(g - 1):
            return False
        if g < len(self.b) and not self.vis_c(g):
            return False
        lo, hi = self.full(g - 1), self.full(g)
        return not any(lo < i < hi for i in self.c)

    def char_id(self, i):
        op, off = self.chars[i][0], self.chars[i][1]
        return self.ids[op], off

    def anchor_before(self, k):
        """The nearest character of B before B-index k still visible in C, or the start."""
        for j in range(k - 1, -1, -1):
            if self.vis_c(j):
                op, off = self.char_id(self.b[j])
                return ("char", op, off), self.b[j]
        return ("start",), -1

    def anchor_from(self, k):
        """The nearest character of B at or after B-index k still visible in C, or the end."""
        for j in range(k, len(self.b)):
            if self.vis_c(j):
                op, off = self.char_id(self.b[j])
                return ("char", op, off), self.b[j]
        return ("end",), len(self.chars)


def ranges(doc, splices):
    """S1 §3's ranges, from the full order. `splices` are `(pos, len, text)` in B."""
    out = []
    inner_new = {doc.gap_of(n) for n in doc.new}
    for s, (pos, ln, text) in enumerate(splices):
        check(0 <= pos and pos + ln <= len(doc.b), "splice %d beyond B" % s)
        if ln > 0:
            k = pos
            while k < pos + ln:  # each maximal run of targets hidden in C
                if doc.vis_c(k):
                    k += 1
                    continue
                lo = k
                while k < pos + ln and not doc.vis_c(k):
                    k += 1
                out.append((s, lo, k, RUN))
            for g in range(pos + 1, pos + ln):  # each inner gap holding a new character
                if g in inner_new:
                    out.append((s, g, g, RUN))
            if text and ln == 1 and not doc.adjacent_in_c(pos) and not doc.adjacent_in_c(pos + 1):
                out.append((s, pos, pos, GAP))
        elif not doc.adjacent_in_c(pos):
            out.append((s, pos, pos, GAP))
    return sorted(set(out))


def query_slots(doc, splices):
    """The hidden-order query's calls (P5 spec, "Its trigger"), deduplicated per command.
    A slot is named by the B-indexes of its two visible ends (-1 and len(B) the sentinels)."""
    slots = set()
    for pos, ln, _ in splices:
        for g in range(pos + 1, pos + ln):
            left = max([k for k in range(g) if doc.vis_c(k)], default=-1)
            right = min([k for k in range(g, len(doc.b)) if doc.vis_c(k)], default=len(doc.b))
            hidden_target = any(pos <= k < pos + ln and not doc.vis_c(k) for k in range(left + 1, right))
            new_char = any(doc.full(left) < n < doc.full(right) for n in doc.new)
            if hidden_target and new_char:
                slots.add((left, right))
    return sorted(slots)


def runs_of(doc, full_indexes):
    """Runs `(Id, offset, len)` over characters listed in order, merged when one op's offsets
    are consecutive (S1 errata U11)."""
    out = []
    for i in full_indexes:
        op, off = doc.char_id(i)
        if out and out[-1][0] == op and out[-1][1] + out[-1][2] == off:
            out[-1] = (op, out[-1][1], out[-1][2] + 1)
        else:
            out.append((op, off, 1))
    return out


def segments(doc, full_indexes):
    """C segments: maximal contiguous ranges of C positions, each with its runs."""
    out = []
    for i in sorted(full_indexes, key=lambda i: doc.cpos[i]):
        p = doc.cpos[i]
        if out and out[-1][1] == p:
            out[-1][1] = p + 1
            out[-1][2].append(i)
        else:
            out.append([p, p + 1, [i]])
    return [(lo, hi, runs_of(doc, idx)) for lo, hi, idx in out]


def hunks(doc, splices, rs):
    """S1 §3's `surviving_C` per failing splice and one `Hunk` per failing range."""
    claimed = set()
    hs = []
    for s, lo, hi, reason in rs:  # rs is already in hunk order
        pos, ln, _ = splices[s]
        left, lf = doc.anchor_before(lo)
        right, rf = doc.anchor_from(hi)
        intr = [i for i in doc.c if lf < i < rf and not doc.chars[i][3] and i not in claimed]
        claimed.update(intr)
        if hi > lo:
            miss_k = [k for k in range(lo, hi) if not doc.vis_c(k)]
        else:
            miss_k = [k for k in (lo - 1, lo) if 0 <= k < len(doc.b) and not doc.vis_c(k)]
        missing = []
        for k in miss_k:
            op, off = doc.char_id(doc.b[k])
            la, ra = doc.anchor_before(k)[0], doc.anchor_from(k + 1)[0]
            if missing and missing[-1][0][0] == op and missing[-1][0][1] + missing[-1][0][2] == off \
                    and missing[-1][1] == la and missing[-1][2] == ra:
                r = missing[-1][0]
                missing[-1] = ((op, r[1], r[2] + 1), la, ra)
            else:
                missing.append(((op, off, 1), la, ra))
        hs.append({"splice_index": s, "reason": reason, "splice_lo": pos, "splice_hi": pos + ln, "lo": lo,
                   "hi": hi, "left": left, "right": right, "intruding_C": segments(doc, intr),
                   "missing": missing, "candidate_starts": []})
    failing = sorted({h["splice_index"] for h in hs})
    spl = []
    for s in failing:
        pos, ln, _ = splices[s]
        surv = [doc.b[k] for k in range(pos, pos + ln) if doc.vis_c(k)]
        spl.append({"splice_index": s, "surviving_C": segments(doc, surv)})
    return spl, hs


# ------------------------------------------------------------ the cases
def doc_of(spec, ids):
    """`spec` is a list of (op, offset, char, vis_B, vis_C)."""
    return Doc([tuple(c) for c in spec], ids)


def generate():
    s1 = load_s1()
    with open(S1_JSON, encoding="utf-8") as f:
        s1_pub = json.load(f)
    pub = {e["name"]: e for g in ("core", "extra") for e in s1_pub[g]}
    s1_recs = {r["name"]: r for r in s1.records() + s1.extra_records()}
    ck = s1.fx("creating key (host key H)")
    out = {"cases": [], "calibration": []}

    def emit_record(rec):
        built = s1.build(rec)
        s1.self_check(rec["name"], rec, built)
        return built, s1.emit(rec, built)

    # ---- calibration: S1's published refusals, their splices and hunks derived here from the full
    #      order, every other field kept, must give S1's bytes and fingerprint.
    fx = s1.fx
    calib = {
        "3-rejected-base-conflict-gap-broken": (
            {"t0": fx("op t0 (Insert 'ab')"), "x1": fx("op x1 (Insert 'X' at 1)"),
             "y1": fx("op y1 (Insert 'Y' at 2, parents {x1})")},
            [("t0", 0, "a", 1, 1), ("x1", 0, "X", 0, 1), ("y1", 0, "Y", 0, 1), ("t0", 1, "b", 1, 1)],
            [(1, 0, "Z")]),
        "X1-rejected-base-conflict-run-broken": (
            {"t0b": fx("op t0b (Insert 'a\U0001F642bc')"), "q1": fx("op q1 (Insert 'Q' at 0)"),
             "xb": fx("op xb (Insert 'X' between \U0001F642 and b)")},
            [("q1", 0, "Q", 0, 1), ("t0b", 0, "a", 1, 1), ("t0b", 1, "\U0001F642", 1, 1), ("xb", 0, "X", 0, 1),
             ("t0b", 2, "b", 1, 1), ("t0b", 3, "c", 1, 1)],
            [(1, 2, "")]),
        "X9-rejected-missing-in-two-hunks": (
            {"t0l": fx("op t0l (Insert 'LabR')")},
            [("t0l", 0, "L", 1, 1), ("t0l", 1, "a", 1, 0), ("t0l", 2, "b", 1, 1), ("t0l", 3, "R", 1, 1)],
            [(1, 1, ""), (2, 0, "X")]),
        "X11-rejected-missing-merged": (
            {"tr": fx("op tr (Insert 'LabcR')")},
            [("tr", 0, "L", 1, 1), ("tr", 1, "a", 1, 0), ("tr", 2, "b", 1, 0), ("tr", 3, "c", 1, 1),
             ("tr", 4, "R", 1, 1)],
            [(1, 2, "")]),
    }
    for name, (ids, order, splices) in calib.items():
        doc = doc_of(order, ids)
        rec = copy.deepcopy(s1_recs[name])
        rs = ranges(doc, splices)
        rec["detail"]["splices"], rec["detail"]["hunks"] = hunks(doc, splices, rs)
        check(rec["code"] == "BaseConflict:" + REASON_NAME[rs[0][3]], name + ": the code is not the first hunk's reason")
        _, e = emit_record(rec)
        p = pub[name]
        check(e["requests"]["value"] == p["requests"]["value"] and e.get("detail_hex") == p.get("detail_hex")
              and e["request_chunks"] == p["request_chunks"] and e["fingerprint"] == p["fingerprint"],
              name + ": the hunks derived from the full order do not give S1's published record")
        out["calibration"].append({"s1_record": name, "B": doc.text("B"), "C": doc.text("C"),
                                   "splices": [list(x) for x in splices], "ranges": [list(r) for r in rs],
                                   "fingerprint": e["fingerprint"], "matches_s1": True})

    # ---- the --merge success receipts (tag 0x0004)
    x2 = s1_recs["X2-committed-merge-overlaps"]

    def merge_case(name, summary, ids, order, splices, expect, query_calls, rec_fields, cross=None):
        doc = doc_of(order, ids)
        rs = ranges(doc, splices)
        check(rs == expect, "%s: ranges %s, expected %s" % (name, rs, expect))
        calls = query_slots(doc, splices)
        check(len(calls) == query_calls, "%s: %d query calls, expected %d" % (name, len(calls), query_calls))
        rec = dict(copy.deepcopy(rec_fields), name=name, summary=summary,
                   detail={"overlaps": [list(r) for r in rs]})
        built, e = emit_record(rec)
        if cross:
            check(len(built["detail"]) == cross[0] and e["fingerprint"].startswith(cross[1]),
                  "%s: detail_bytes %d, fingerprint %s; the cross-check is %d, %s..." % (
                      name, len(built["detail"]), e["fingerprint"][:16], cross[0], cross[1]))
        out["cases"].append({
            "name": name, "summary": summary, "B": doc.text("B"), "C": doc.text("C"), "merge": True,
            "full_order": [[c[0], c[1], c[2], bool(c[3]), bool(c[4])] for c in order],
            "splices": [list(x) for x in splices], "ranges": [list(r) for r in rs],
            "query_slots": [list(x) for x in calls],
            "cross_check": None if cross is None else {"detail_bytes": cross[0], "fingerprint_prefix": cross[1]},
            "record": e})
        return e

    abcde = {"t": fx("p5 item6: op t (Insert 'abcde')"), "x": fx("p5 item6: op x (Insert 'X')")}
    t = lambda i, ch, vc=1: ("t", i, ch, 1, vc)  # noqa: E731
    x_new = ("x", 0, "X", 0, 1)
    del14 = [(1, 3, "")]
    x2_fields = {k: v for k, v in x2.items() if k not in ("name", "summary", "detail")}

    # C1 = X2: X between b and c, c hidden. By hand: c is the run [2,3); X sits in gap 2 -> [2,2).
    e_x2 = merge_case(
        "I6-1-X2", "S1's X2, recomputed: B = abcde, --merge delete [1,4), X between b and c, c deleted; "
        "every record field but the detail is X2's",
        abcde, [t(0, "a"), t(1, "b"), x_new, t(2, "c", 0), t(3, "d"), t(4, "e")], del14,
        [(0, 2, 2, RUN), (0, 2, 3, RUN)], 1, x2_fields, (34, "2930633821454dfe"))
    p = pub["X2-committed-merge-overlaps"]
    check(e_x2["requests"]["value"] == p["requests"]["value"] and e_x2["request_chunks"] == p["request_chunks"]
          and e_x2["fingerprint"] == p["fingerprint"], "X2 recomputed from the full order is not S1's published X2")
    # C0: no new character. By hand: c is the run [2,3); no inner gap holds a new character.
    e_c0 = merge_case(
        "I6-2-C0", "the success pair's C0: B = abcde, --merge delete [1,4), C = abde (c deleted, no X); "
        "X2's other fields", abcde, [t(0, "a"), t(1, "b"), t(2, "c", 0), t(3, "d"), t(4, "e")], del14,
        [(0, 2, 3, RUN)], 0, x2_fields, (21, "a6c25913ec3b1118"))
    # The mirror: X between c and d. By hand: [2,3) for c; X in gap 3 -> [3,3).
    e_mir = merge_case(
        "I6-3-mirror", "X2's mirror: X between the hidden c and its right neighbour d; visible C is abXde as in "
        "X2; X2's other fields", abcde, [t(0, "a"), t(1, "b"), t(2, "c", 0), x_new, t(3, "d"), t(4, "e")],
        del14, [(0, 2, 3, RUN), (0, 3, 3, RUN)], 1, x2_fields, (34, "433d01350e28c5f4"))
    check(len({e_x2["fingerprint"], e_c0["fingerprint"], e_mir["fingerprint"]}) == 3,
          "the success pair or the mirror share a fingerprint")

    # aX (P5 spec, the trigger's example; r3 re-review): one Insert writes aXb; X hidden, so B = ab; then an
    # Undo restores X and b is hidden, so C = aX. The request deletes B's [0, 2), under --merge here.
    # By hand: X is new (visible in C, not in B); b is the run [1,2); X sits, by its offset, between a and
    # b, gap 1 -> [1,1).
    axb = {"t": fx("p5 item6: op t (Insert 'aXb')")}
    merge_case(
        "I6-4-undo-restored-aX", "one Insert aXb; X hidden for B = ab; an Undo restores X and b is hidden, "
        "C = aX; --merge delete [0,2). X counts as new; one query call, which an implementation may skip "
        "since X and b are offsets of one Insert",
        axb, [("t", 0, "a", 1, 1), ("t", 1, "X", 0, 1), ("t", 2, "b", 1, 0)], [(0, 2, "")],
        [(0, 1, 1, RUN), (0, 1, 2, RUN)], 1,
        {"creating_key": ck, "request_id": fx("p5 item6: request aX", 16), "digest": fx("p5 item6: digest aX"),
         "form": s1.FORM_COMMAND, "state": s1.STATE_COMMITTED,
         "ops": [(fx("p5 item6: op del-aX (Delete [0,2) under --merge)"), True)],
         "detail_tag": s1.TAG_MERGE_OVERLAPS, "received": s1.RECEIVED_BASE_MS + 602})

    # Two splices sharing one slot: B = abcdef, --merge [(1,2,""), (3,2,"")] (delete bc, delete de);
    # b, c, d, e hidden in C; Y new between c and d, X new between d and e; C = aYXf.
    # By hand: splice 0 is the run [1,3), its inner gap 2 holds nothing; splice 1 is the run [3,5), its
    # inner gap 4 holds X; Y is in gap 3, outer to both, so it is in no range. One slot (a .. f), one call.
    # Moving X to between b and c would give (0,2,2) instead of (1,4,4).
    six = {"t": fx("p5 item6: op t (Insert 'abcdef')"), "x": fx("p5 item6: op x (Insert 'X')"),
           "y": fx("p5 item6: op y (Insert 'Y')")}
    merge_case(
        "I6-5-two-splices-one-slot", "B = abcdef, --merge [(1,2,''), (3,2,'')]; b-e deleted, Y between c and d, "
        "X between d and e, C = aYXf; both splices' hidden targets share one slot: one query call",
        six, [("t", 0, "a", 1, 1), ("t", 1, "b", 1, 0), ("t", 2, "c", 1, 0), ("y", 0, "Y", 0, 1),
              ("t", 3, "d", 1, 0), ("x", 0, "X", 0, 1), ("t", 4, "e", 1, 0), ("t", 5, "f", 1, 1)],
        [(1, 2, ""), (3, 2, "")], [(0, 1, 3, RUN), (1, 3, 5, RUN), (1, 4, 4, RUN)], 1,
        {"creating_key": ck, "request_id": fx("p5 item6: request shared slot", 16),
         "digest": fx("p5 item6: digest shared slot"), "form": s1.FORM_COMMAND, "state": s1.STATE_COMMITTED,
         # built in reverse list order (S2 §2.2): splice 1's Delete, then splice 0's
         "ops": [(fx("p5 item6: op del-de (splice 1)"), True), (fx("p5 item6: op del-bc (splice 0)"), True)],
         "detail_tag": s1.TAG_MERGE_OVERLAPS, "received": s1.RECEIVED_BASE_MS + 603})

    # ---- the refusal with hunks sharing anchors (P5 spec, the oracle's owner item 6 line; r2 re-review):
    # B = abc, C = aXc, b deleted, X between b and c; no --merge; [(1, 0, "Y"), (1, 2, "")].
    # By hand: splice 0 inserts at gap 1, whose neighbour b is hidden: [1,1) GapBroken. Splice 1 deletes
    # [1,3): b is the run [1,2), X is in its inner gap 2: [2,2). All three hunks have anchors a and c;
    # X is listed in hunk 0 only; b is missing in all three (a run target, and a gap neighbour twice).
    ac = {"t": fx("p5 item6: op t (Insert 'abc')"), "x": fx("p5 item6: op x (Insert 'X' between b and c)")}
    d_b = fx("p5 item6: op d (Delete of b, concurrent)")
    m_doc = fx("p5 item6: op m (creating Move of the abc document)")
    order = [("t", 0, "a", 1, 1), ("t", 1, "b", 1, 0), ("x", 0, "X", 0, 1), ("t", 2, "c", 1, 1)]
    splices = [(1, 0, "Y"), (1, 2, "")]
    doc = doc_of(order, ac)
    rs = ranges(doc, splices)
    check(rs == [(0, 1, 1, GAP), (1, 1, 2, RUN), (1, 2, 2, RUN)], "shared anchors: ranges %s" % rs)
    calls = query_slots(doc, splices)
    check(len(calls) == 1, "shared anchors: %d query calls" % len(calls))
    spl, hs = hunks(doc, splices, rs)
    a_, c_ = ("char", ac["t"], 0), ("char", ac["t"], 2)
    b_missing = [((ac["t"], 1, 1), a_, c_)]
    check(all(h["left"] == a_ and h["right"] == c_ for h in hs), "shared anchors: anchors")
    check([h["intruding_C"] for h in hs] == [[(1, 2, [(ac["x"], 0, 1)])], [], []], "shared anchors: X not in hunk 0 only")
    check(all(h["missing"] == b_missing for h in hs), "shared anchors: missing")
    check(spl == [{"splice_index": 0, "surviving_C": []},
                  {"splice_index": 1, "surviving_C": [(2, 3, [(ac["t"], 2, 1)])]}], "shared anchors: surviving_C")
    rec = {
        "name": "I6-6-hunks-sharing-anchors",
        "summary": "B = abc, C = aXc (b deleted, X between b and c), no --merge, [(1,0,'Y'), (1,2,'')]: hunks "
        "(0, GapBroken, [1,1)), (1, RunBroken, [1,2)), (1, RunBroken, [2,2)), all anchored on a and c; X "
        "intrudes in the first hunk only; b is missing in all three",
        "creating_key": ck, "request_id": fx("p5 item6: request shared anchors", 16),
        "digest": fx("p5 item6: digest shared anchors"), "form": s1.FORM_COMMAND, "state": s1.STATE_REJECTED,
        "code": "BaseConflict:" + REASON_NAME[rs[0][3]], "failing": None, "detail_tag": s1.TAG_BASE_CONFLICT,
        "detail": {"doc": m_doc, "B": [ac["t"]], "C": [ac["x"], d_b], "text_heads_C": [ac["x"], d_b],
                   "tree_heads_C": [m_doc], "variant": 1, "splices": spl, "hunks": hs},
        "received": s1.RECEIVED_BASE_MS + 604,
    }
    check(rec["code"] == "BaseConflict:GapBroken", "shared anchors: code")
    built, e = emit_record(rec)
    out["cases"].append({
        "name": rec["name"], "summary": rec["summary"], "B": doc.text("B"), "C": doc.text("C"), "merge": False,
        "full_order": [[c[0], c[1], c[2], bool(c[3]), bool(c[4])] for c in order],
        "splices": [list(x) for x in splices], "ranges": [list(r) for r in rs],
        "query_slots": [list(x) for x in calls], "cross_check": None, "record": e})

    out["fixtures"] = {k: v for k, v in s1.FIXTURES.items() if k.startswith("p5 item6")}
    return out


def document(item6):
    return {
        "about": "P5-0, owner item 6 (S1 as signed): --merge overlaps (tag 0x0004) and a BaseConflict refusal "
        "(tag 0x0010) next to hidden targets, ranges computed from each document's full order. Records are "
        "encoded by S1's generator (docs/research/2026-12-05-s1-record-vectors/gen_record_vectors.py), "
        "imported by path. Fixture bytes are S1's rule: SHA-256('fixture:' + label), truncated.",
        "spec": "docs/work/2-p5.md, P5-3 'The hidden-order query' and P5-6's oracle (signed D56); "
        "docs/work/2-s1.md §3 and its errata",
        "full_order": "each character [op label, offset, char, visible in B, visible in C], in FugueMax's order",
        "ranges": "[splice_index, lo, hi, reason], reason 1 RunBroken, 2 GapBroken",
        "query_slots": "the hidden-order query's calls: [left, right], the B-indexes of the slot's visible "
        "ends, -1 and len(B) the sentinels",
        **item6,
    }
