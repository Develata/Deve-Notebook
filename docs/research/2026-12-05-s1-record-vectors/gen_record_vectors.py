#!/usr/bin/env python3
"""Independent byte vectors for the request-record layout of S1 section 3.

Encodes `requests` values and every `request_chunks` key and value of a set of
fixture records, from the text of:

- docs/work/2-s1.md section 3 (RequestRecord, request_chunks, the detail tags, Hunk);
- docs/work/2-s2.md sections 1.4-1.6, 2.6-2.7 and 8;
- docs/work/1b-b5.md section A.1 (primitives).

It was written without reading any other vector script of this repository.
The first version marked every point the text left open; those points (U1-U14)
are now decided by the record-layout errata (draft of 2026-12-05), as amended by
its follow-up D1-D7, and the code applies the decisions, marked `DECISION` below.
The README beside this file lists each decision.

Usage:
    python3 gen_record_vectors.py          # writes vectors.json, prints a summary
    python3 gen_record_vectors.py --check  # regenerates and compares with vectors.json

Standard library only.
"""

import argparse
import hashlib
import json
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "vectors.json")

# ---------------------------------------------------------------------------
# Constants from S1 section 3
# ---------------------------------------------------------------------------

RECORD_VERSION = 1  # RequestRecord.version
PAGE_VERSION = 1  # request_chunks value: version u8, 1
OPS_PER_PAGE = 1024  # sections 1 and 3
DETAIL_PAGE_BYTES = 65536  # section 2

FORM_COMMAND = 0x01
FORM_SIGNED_ENTRY = 0x02

STATE_COMMITTED = 0x01
STATE_REJECTED = 0x02
STATE_WAITING = 0x03

SECTION_OPS = 1
SECTION_DETAIL = 2
SECTION_CLAIM = 3

TAG_NONE = 0x0000
TAG_ALREADY = 0x0001
TAG_CREATED = 0x0002
TAG_VISIBLE_CHANGED = 0x0003
TAG_MERGE_OVERLAPS = 0x0004
TAG_BASE_CONFLICT = 0x0010
TAG_NOT_REPRESENTABLE = 0x0011
TAG_TREE = 0x0012
TAG_SIGNING = 0x0013

REASON_RUN_BROKEN = 1
REASON_GAP_BROKEN = 2
REASON_AMBIGUOUS_SLIDE = 3

SIGNING_REVOKED = 1
SIGNING_LEASE_EXPIRED = 2
SIGNING_NO_GRANT = 3

ROOT = bytes(32)  # B5 A.2: ROOT is all 0x00

# DECISION U1-U3: the receipt fingerprint is SHA-256(TAG_RECEIPT || R || S1 || S2).
TAG_RECEIPT = b"deve-notebook.receipt\0"
# S2 1.4 and 5.1 (errata after D52): the delivery cache's prefix fingerprint. Not used by these
# vectors; it joins the prefix-freedom check, as S2 1.4 asks.
TAG_DELIVERY = b"deve-notebook.delivery\0"

# The other domain tags: B5 A.4's five and S2 1.4's two. All must be NUL-terminated
# and prefix-free with TAG_RECEIPT (ADR 0025 section 6, as S2 1.4 asks of its own).
OTHER_TAGS = [
    b"deve-notebook.op-id\0",
    b"deve-notebook.op-sig\0",
    b"deve-notebook.enrol-sig\0",
    b"deve-notebook.enrol-digest\0",
    b"deve-notebook.repo-id\0",
    b"deve-notebook.request-digest\0",
    b"deve-notebook.local-session\0",
]


def check_tags():
    tags = OTHER_TAGS + [TAG_RECEIPT, TAG_DELIVERY]
    assert len(set(tags)) == len(tags)
    for t in tags:
        assert t.endswith(b"\0") and b"\0" not in t[:-1]
    for a in tags:
        for b in tags:
            assert a == b or not b.startswith(a), (a, b)

# 2026-12-05T00:00:00Z in milliseconds since the Unix epoch. Fixture only.
RECEIVED_BASE_MS = 1796428800000

# ---------------------------------------------------------------------------
# B5 A.1 primitives, plus S2 1.4's blob and S1 section 3's Seq
# ---------------------------------------------------------------------------


def u8(x):
    assert 0 <= x < 1 << 8, x
    return struct.pack(">B", x)


def u16(x):
    assert 0 <= x < 1 << 16, x
    return struct.pack(">H", x)


def u32(x):
    assert 0 <= x < 1 << 32, x
    return struct.pack(">I", x)


def u64(x):
    assert 0 <= x < 1 << 64, x
    return struct.pack(">Q", x)


def fixed(b, n):
    assert isinstance(b, (bytes, bytearray)) and len(b) == n, (b, n)
    return bytes(b)


def ident(b):
    """An Id in the detail: 32 bytes (S1 section 3, "The detail")."""
    return fixed(b, 32)


def b5_str(s):
    """B5 A.1 str: u32 byte length, then valid UTF-8, no normalization."""
    b = s.encode("utf-8")
    return u32(len(b)) + b


def option(v, enc):
    """B5 A.1 option<T>: u8 0 absent, or 1 followed by T."""
    return u8(0) if v is None else u8(1) + enc(v)


def seq(items, enc):
    """S1 section 3 Seq<T>: u64 element count, then the elements (not B5's u32 list)."""
    return u64(len(items)) + b"".join(enc(x) for x in items)


def frontier(ids):
    """S1 section 3: a Frontier is a Seq<Id>, strictly increasing (raw bytes)."""
    s = sorted(ids)
    assert all(a < b for a, b in zip(s, s[1:])), "Frontier with a repeated Id"
    return seq(s, ident)


# DAG in dag_log's fixed width (S1 section 3, "dag")
def dag_repo():
    return b"\x00" + bytes(32)


def dag_tree():
    return b"\x01" + bytes(32)


def dag_doc(doc):
    return b"\x02" + ident(doc)


def sha256(b):
    return hashlib.sha256(b).digest()


# ---------------------------------------------------------------------------
# Fixture bytes
# ---------------------------------------------------------------------------

FIXTURES = {}


def fx(label, n=32):
    """Opaque fixture bytes: SHA-256("fixture:" + label), first n bytes.

    These are not real digests, keys or OpIds: they stand in for them.
    """
    v = sha256(("fixture:" + label).encode("utf-8"))[:n]
    if label in FIXTURES:
        assert FIXTURES[label] == v.hex()
    FIXTURES[label] = v.hex()
    return v


def fx_bulk(label, n=32):
    """Same rule as fx, but not listed one by one (cases 7 and X5)."""
    return sha256(("fixture:" + label).encode("utf-8"))[:n]


# ---------------------------------------------------------------------------
# Detail encoders (S1 section 3, "The detail")
# ---------------------------------------------------------------------------


def enc_run(r):
    """Run = (Id, offset: u32, len: u32)."""
    op, off, ln = r
    assert ln >= 1
    return ident(op) + u32(off) + u32(ln)


def mergeable(a, b):
    """DECISION U11: two runs adjacent in the listed order merge when they come from the same op
    and their offsets are contiguous."""
    return a[0] == b[0] and a[1] + a[2] == b[1]


def enc_segment(s):
    """Segment = (lo: u32, hi: u32, Seq<Run>), a maximal contiguous range of C."""
    lo, hi, runs = s
    assert lo < hi
    assert sum(r[2] for r in runs) == hi - lo, "runs must cover the segment"
    assert not any(mergeable(a, b) for a, b in zip(runs, runs[1:])), "U11: unmerged runs"
    return u32(lo) + u32(hi) + seq(runs, enc_run)


def check_missing_merged(missing):
    """DECISION D3: two `missing` entries merge only when, besides U11's conditions, nothing of B lies
    between them, which shows as equal anchors."""
    for (ra, la, rra), (rb, lb, rrb) in zip(missing, missing[1:]):
        assert not (mergeable(ra, rb) and la == lb and rra == rrb), "U11: unmerged missing runs"


def enc_anchor(a):
    """u8: 0 the start, 1 a character followed by (Id, offset: u32), 2 the end."""
    if a[0] == "start":
        return u8(0)
    if a[0] == "char":
        return u8(1) + ident(a[1]) + u32(a[2])
    if a[0] == "end":
        return u8(2)
    raise ValueError(a)


def enc_hunk(h):
    """Hunk fields 1-8, in S1's order. surviving_C is not here (r5)."""
    starts = h["candidate_starts"]
    assert all(a < b for a, b in zip(starts, starts[1:])), "candidate_starts increasing"
    check_missing_merged(h["missing"])
    return (
        u32(h["splice_index"])
        + u8(h["reason"])
        + u32(h["splice_lo"])
        + u32(h["splice_hi"])
        + u32(h["lo"])
        + u32(h["hi"])
        + enc_anchor(h["left"])
        + enc_anchor(h["right"])
        + seq(h["intruding_C"], enc_segment)
        + seq(h["missing"], lambda m: enc_run(m[0]) + enc_anchor(m[1]) + enc_anchor(m[2]))
        + seq(starts, u32)
    )


def detail_created(d):  # 0x0002
    return ident(d["node"])


def detail_visible_changed(d):  # 0x0003
    entries = sorted(d["dags"], key=lambda e: e[0])  # sorted by the DAG's raw bytes
    assert all(a[0] < b[0] for a, b in zip(entries, entries[1:])), "one entry per DAG"
    return seq(entries, lambda e: fixed(e[0], 33) + u8(1 if e[1] else 0))


def detail_merge_overlaps(d):  # 0x0004
    # DECISION D4: ordered by (splice_index, lo, hi, reason); identical tuples are deduplicated.
    entries = sorted(set(tuple(e) for e in d["overlaps"]))
    assert entries, "written only with at least one overlap"
    return seq(entries, lambda e: u32(e[0]) + u32(e[1]) + u32(e[2]) + u8(e[3]))


def detail_base_conflict(d):  # 0x0010
    out = (
        ident(d["doc"])
        + frontier(d["B"])
        + frontier(d["C"])
        + frontier(d["text_heads_C"])
        + frontier(d["tree_heads_C"])
        + u8(d["variant"])
    )
    if d["variant"] == 1:
        splices = sorted(d["splices"], key=lambda s: s["splice_index"])
        idx = [s["splice_index"] for s in splices]
        assert len(set(idx)) == len(idx), "one entry per failing splice"
        out += seq(splices, lambda s: u32(s["splice_index"]) + seq(s["surviving_C"], enc_segment))
        # DECISION D4: one hunk per failing range, ordered by (splice_index, lo, hi, reason); a range
        # whose tuple repeats is listed once. A hunk is a function of its range, so a repeat must be
        # identical in every field.
        def hkey(h):
            return (h["splice_index"], h["lo"], h["hi"], h["reason"])

        hunks = []
        for h in sorted(d["hunks"], key=hkey):
            if hunks and hkey(hunks[-1]) == hkey(h):
                assert enc_hunk(hunks[-1]) == enc_hunk(h), "two hunks for one range differ"
                continue
            hunks.append(h)
        for h in hunks:
            if h["reason"] == REASON_AMBIGUOUS_SLIDE:
                # DECISION D4: [min start, max start + len), len the splice's deleted length.
                starts = h["candidate_starts"]
                assert len(starts) >= 2, "a slide with one start is not ambiguous"
                ln = h["splice_hi"] - h["splice_lo"]
                assert (h["lo"], h["hi"]) == (starts[0], starts[-1] + ln), "D4: the slide range"
        out += seq(hunks, enc_hunk)
    elif d["variant"] == 2:
        out += ident(d["trash_node"])
    else:
        raise ValueError(d["variant"])
    return out


def detail_not_representable(d):  # 0x0011
    return fixed(d["dag"], 33) + u64(d["exact_parent_count"]) + u64(d["required_bytes"]) + u64(d["limit"])


def enc_position(p):
    """position = option<(parent: Id, name: str)>."""
    return option(p, lambda pn: ident(pn[0]) + b5_str(pn[1]))


def detail_tree(d):  # 0x0012
    nodes = sorted(d["nodes"], key=lambda n: n["node"])
    assert all(a["node"] < b["node"] for a, b in zip(nodes, nodes[1:])), "no node twice"
    return seq(nodes, lambda n: ident(n["node"]) + enc_position(n["B"]) + enc_position(n["C"]))


def detail_signing(d):  # 0x0013
    cands = sorted(d["candidates"], key=lambda c: c["grant"])  # sorted by (grant) ID
    assert all(a["grant"] < b["grant"] for a, b in zip(cands, cands[1:]))

    def enc_cand(c):
        # DECISION U7: revocations sorted by raw OpId bytes.
        revs = sorted(c["revocations"])
        assert all(a < b for a, b in zip(revs, revs[1:]))
        return ident(c["grant"]) + option(c["expires_at"], u64) + seq(revs, ident)

    return u8(d["reason"]) + seq(cands, enc_cand)


DETAIL_ENCODERS = {
    TAG_NONE: lambda d: b"",
    TAG_ALREADY: lambda d: b"",
    TAG_CREATED: detail_created,
    TAG_VISIBLE_CHANGED: detail_visible_changed,
    TAG_MERGE_OVERLAPS: detail_merge_overlaps,
    TAG_BASE_CONFLICT: detail_base_conflict,
    TAG_NOT_REPRESENTABLE: detail_not_representable,
    TAG_TREE: detail_tree,
    TAG_SIGNING: detail_signing,
}

# ---------------------------------------------------------------------------
# The record and its pages
# ---------------------------------------------------------------------------


def paginate(blob, size):
    return [blob[i : i + size] for i in range(0, len(blob), size)]


def build(rec):
    """Encode one record. Returns a dict of bytes and lengths."""
    ck = fixed(rec["creating_key"], 32)
    rid = fixed(rec["request_id"], 16)
    state = rec["state"]
    payloads = {SECTION_OPS: [], SECTION_DETAIL: [], SECTION_CLAIM: []}

    detail = b""
    if state in (STATE_COMMITTED, STATE_REJECTED):
        detail = DETAIL_ENCODERS[rec["detail_tag"]](rec.get("detail"))
        payloads[SECTION_DETAIL] = paginate(detail, DETAIL_PAGE_BYTES)

    if state == STATE_COMMITTED:
        entries = [ident(op) + u8(1 if new else 0) for op, new in rec["ops"]]
        payloads[SECTION_OPS] = [b"".join(entries[i : i + OPS_PER_PAGE]) for i in range(0, len(entries), OPS_PER_PAGE)]
        op_count = len(entries)
    elif state == STATE_WAITING:
        assert rec["form"] == FORM_SIGNED_ENTRY, "only a signed entry waits"
        ids = sorted(set(rec["claim_ops"]))  # sorted by raw bytes, without duplicates
        payloads[SECTION_CLAIM] = [b"".join(ids[i : i + OPS_PER_PAGE]) for i in range(0, len(ids), OPS_PER_PAGE)]
        op_count = len(ids)
    else:
        assert "ops" not in rec

    head = u8(RECORD_VERSION) + fixed(rec["digest"], 32) + u8(rec["form"]) + u8(state)
    if state == STATE_COMMITTED:
        body = u64(op_count) + u16(rec["detail_tag"]) + u64(len(detail))
    elif state == STATE_REJECTED:
        failing = rec["failing"]
        body = (
            b5_str(rec["code"])
            + option(failing, lambda f: u32(f[0]) + option(f[1], ident))
            + u16(rec["detail_tag"])
            + u64(len(detail))
        )
    elif state == STATE_WAITING:
        body = u64(op_count)
    else:
        raise ValueError(state)
    tail = option(rec["received"], u64)

    if state in (STATE_COMMITTED, STATE_REJECTED):
        # DECISION U1-U3: SHA-256(TAG_RECEIPT, R, S1, S2), concatenated. R is the value without its
        # `fingerprint` and `received` fields, which are its last two, so R = head + body.
        # S1 and S2 are the sections' logical bytes: the page payloads, without page version bytes.
        record_hashed = head + body
        fp_input = TAG_RECEIPT + record_hashed + b"".join(payloads[SECTION_OPS]) + b"".join(payloads[SECTION_DETAIL])
        fp = sha256(fp_input)
        value = head + body + fp + tail
    else:
        record_hashed = None
        value = head + body + tail
        fp_input = None
        fp = None

    key = ck + rid
    chunks = []
    for section in (SECTION_OPS, SECTION_DETAIL, SECTION_CLAIM):
        for page, payload in enumerate(payloads[section]):
            chunks.append(
                {
                    "section": section,
                    "page": page,
                    "key": key + u8(section) + u64(page),
                    "value": u8(PAGE_VERSION) + payload,
                }
            )

    return {
        "key": key,
        "value": value,
        "record_hashed": record_hashed,
        "fingerprint": fp,
        "fp_input_len": None if fp_input is None else len(fp_input),
        "detail": detail,
        "chunks": chunks,
    }


# ---------------------------------------------------------------------------
# A reader, used only to check the encoder's own output
# ---------------------------------------------------------------------------


class Reader:
    def __init__(self, b):
        self.b = b
        self.i = 0

    def take(self, n):
        assert self.i + n <= len(self.b), "short read"
        v = self.b[self.i : self.i + n]
        self.i += n
        return v

    def u8(self):
        return self.take(1)[0]

    def u16(self):
        return struct.unpack(">H", self.take(2))[0]

    def u32(self):
        return struct.unpack(">I", self.take(4))[0]

    def u64(self):
        return struct.unpack(">Q", self.take(8))[0]

    def option(self, f):
        t = self.u8()
        assert t in (0, 1), "option tag"
        return None if t == 0 else f()

    def str(self):
        return self.take(self.u32()).decode("utf-8")

    def seq(self, f):
        n = self.u64()
        return [f() for _ in range(n)]

    def end(self):
        assert self.i == len(self.b), "trailing bytes"


def decode_record(value):
    r = Reader(value)
    d = {"version": r.u8(), "digest": r.take(32), "form": r.u8(), "state": r.u8()}
    assert d["version"] == 1 and d["form"] in (1, 2) and d["state"] in (1, 2, 3)
    if d["state"] == STATE_COMMITTED:
        d["op_count"] = r.u64()
        d["detail_tag"] = r.u16()
        d["detail_bytes"] = r.u64()
    elif d["state"] == STATE_REJECTED:
        d["code"] = r.str()
        d["failing"] = r.option(lambda: (r.u32(), r.option(lambda: r.take(32))))
        d["detail_tag"] = r.u16()
        d["detail_bytes"] = r.u64()
    else:
        d["op_count"] = r.u64()
    fp_at = None
    if d["state"] in (STATE_COMMITTED, STATE_REJECTED):
        fp_at = r.i
        d["fingerprint"] = r.take(32)
    d["received"] = r.option(r.u64)
    r.end()
    d["_fp_at"] = fp_at
    return d


def decode_base_conflict(b):
    r = Reader(b)

    def fr():
        ids = r.seq(lambda: r.take(32))
        assert all(x < y for x, y in zip(ids, ids[1:]))
        return ids

    def run():
        return (r.take(32), r.u32(), r.u32())

    def seg():
        return (r.u32(), r.u32(), r.seq(run))

    def anchor():
        t = r.u8()
        if t == 0:
            return ("start",)
        if t == 1:
            return ("char", r.take(32), r.u32())
        assert t == 2
        return ("end",)

    def hunk():
        return {
            "splice_index": r.u32(),
            "reason": r.u8(),
            "splice_lo": r.u32(),
            "splice_hi": r.u32(),
            "lo": r.u32(),
            "hi": r.u32(),
            "left": anchor(),
            "right": anchor(),
            "intruding_C": r.seq(seg),
            "missing": r.seq(lambda: (run(), anchor(), anchor())),
            "candidate_starts": r.seq(r.u32),
        }

    d = {"doc": r.take(32), "B": fr(), "C": fr(), "text_heads_C": fr(), "tree_heads_C": fr(), "variant": r.u8()}
    if d["variant"] == 1:
        d["splices"] = r.seq(lambda: {"splice_index": r.u32(), "surviving_C": r.seq(seg)})
        d["hunks"] = r.seq(hunk)
    else:
        d["trash_node"] = r.take(32)
    r.end()
    return d


def decode_signing(b):
    r = Reader(b)
    reason = r.u8()
    cands = r.seq(lambda: {"grant": r.take(32), "expires_at": r.option(r.u64), "revocations": r.seq(lambda: r.take(32))})
    r.end()
    return {"reason": reason, "candidates": cands}


def decode_tree(b):
    r = Reader(b)

    def pos():
        return r.option(lambda: (r.take(32), r.str()))

    nodes = r.seq(lambda: {"node": r.take(32), "B": pos(), "C": pos()})
    r.end()
    return nodes


def char_ids(runs):
    """The CharIds (op, offset) a list of runs covers, in order."""
    return [(op, off + i) for op, off, ln in runs for i in range(ln)]


def base_conflict_bounds(d):
    """S1 section 3's bound on a BaseConflict detail, as fixed in place after D52 (S-a and the bound).

    Returns the doc-and-Frontiers part, the per-element bound, and the total formula's bound, after
    checking the per-splice facts the total rests on. Each is counted beyond the doc and Frontiers,
    then the doc-and-Frontiers part is added back.
    """
    fixed_part = 32 + sum(8 + 32 * len(set(d[k])) for k in ("B", "C", "text_heads_C", "tree_heads_C"))
    if d["variant"] == 2:
        return {"doc_and_frontiers": fixed_part, "per_element_bound": fixed_part + 33, "total_bound": fixed_part + 33}
    splices = d["splices"]
    hunks = d["hunks"]
    k = len(splices)
    # Per element: 17; 12 per failing splice; 119 per hunk; 114 per entry of a hunk's missing,
    # counted in every hunk that lists it; 56 per surviving target; 56 per intruding character;
    # 4 per candidate start.
    entries = sum(len(h["missing"]) for h in hunks)
    surviving = sum(hi - lo for sp in splices for lo, hi, _ in sp["surviving_C"])
    intruding = [c for h in hunks for _, _, runs in h["intruding_C"] for c in char_ids(runs)]
    assert len(set(intruding)) == len(intruding), "an intruding character is listed once in all"
    starts = sum(len(h["candidate_starts"]) for h in hunks)
    per_element = 17 + 12 * k + 119 * len(hunks) + 114 * entries + 56 * surviving + 56 * len(intruding) + 4 * starts
    # Per failing splice s, with t_s targets (its own range, field 3) and slide length L_s.
    T = 0
    Lam = 0
    for sp in splices:
        hs = [h for h in hunks if h["splice_index"] == sp["splice_index"]]
        assert hs, "a failing splice has a hunk"
        t = hs[0]["splice_hi"] - hs[0]["splice_lo"]
        assert all(h["splice_hi"] - h["splice_lo"] == t for h in hs)
        surv = char_ids([r for _, _, runs in sp["surviving_C"] for r in runs])
        assert len(set(surv)) == len(surv), "surviving characters listed once per splice"
        assert len(hs) <= 2 * t + 2, "at most 2t + 2 hunks"
        runs_missing = [c for h in hs if h["reason"] == REASON_RUN_BROKEN and h["lo"] < h["hi"] for m in h["missing"] for c in char_ids([m[0]])]
        assert len(set(runs_missing)) == len(runs_missing) <= t, "run ranges list each target at most once"
        gaps = [h for h in hs if h["lo"] == h["hi"]]
        assert len(gaps) <= t + 1, "at most t + 1 gap ranges"
        for h in gaps:
            assert len(char_ids([m[0] for m in h["missing"]])) <= 2, "a gap range lists at most 2"
        slides = [h for h in hs if h["reason"] == REASON_AMBIGUOUS_SLIDE]
        assert len(slides) <= 1
        L = 0
        for h in slides:
            L = h["hi"] - h["lo"]
            slide_missing = char_ids([m[0] for m in h["missing"]])
            assert len(slide_missing) <= L, "a slide range lists at most L"
            assert len(h["candidate_starts"]) <= L + 1, "at most L + 1 candidate starts"
            # S1 errata, a slide hunk's missing (extended): the splice's surviving_C covers the same failing
            # range, so each character of the slide range is listed once, as surviving or as missing.
            assert not set(surv) & set(slide_missing), "a slide character both surviving and missing"
            assert len(surv) + len(slide_missing) <= L, "the slide range's characters, surviving or missing"
        if not slides:
            assert len(surv) <= t, "a splice without a slide lists only its targets as surviving"
        T += t
        Lam += L
    I = len(intruding)
    total = 17 + 12 * k + 119 * (2 * T + 2 * k) + 114 * (3 * T + 2 * k + Lam) + 56 * (T + I) + 4 * (Lam + k)
    assert per_element <= total
    return {
        "doc_and_frontiers": fixed_part,
        "per_element_bound": fixed_part + per_element,
        "total_bound": fixed_part + total,
        "k": k,
        "T": T,
        "I": I,
        "Lambda": Lam,
        "missing_entries": entries,
    }


def self_check(name, rec, out):
    """Checks of the encoder against itself and the lengths the spec states."""
    d = decode_record(out["value"])
    assert d["digest"] == rec["digest"] and d["form"] == rec["form"] and d["state"] == rec["state"]
    assert d["received"] == rec["received"]
    # DECISION U1-U3, recomputed from the stored bytes: the tag, the value before `fingerprint`
    # (everything after it is `received`), then the page payloads of sections 1 and 2 in order.
    if d["_fp_at"] is not None:
        r_bytes = out["value"][: d["_fp_at"]]
        assert r_bytes == out["record_hashed"]
        assert out["value"][d["_fp_at"] + 32 :] == option(rec["received"], u64)
        pages = [c["value"][1:] for c in out["chunks"] if c["section"] in (1, 2)]
        assert d["fingerprint"] == sha256(TAG_RECEIPT + r_bytes + b"".join(pages))
    # DECISION D1: every flag is B5's answer for that frame, for a command too; nothing to assert here.
    # DECISION D2: a stored code is an inner name, never a prefixed or state-only display.
    if rec["state"] == STATE_REJECTED:
        code = rec["code"]
        assert code not in ("admitted", "parked", "held", "rejected"), code
        assert not code.startswith(("new:", "duplicate:", "rejected:", "copy-refused:")), code
    # Page counts follow op_count and detail_bytes; pages are full but the last.
    by_sec = {s: [c for c in out["chunks"] if c["section"] == s] for s in (1, 2, 3)}
    for s, cs in by_sec.items():
        assert [c["page"] for c in cs] == list(range(len(cs)))
        for c in cs:
            assert c["value"][0] == PAGE_VERSION
            assert len(c["key"]) == 32 + 16 + 1 + 8
            assert c["key"][:48] == out["key"] and c["key"][48] == s
    if d["state"] == STATE_COMMITTED:
        n = d["op_count"]
        assert len(by_sec[1]) == -(-n // OPS_PER_PAGE)
        for c in by_sec[1][:-1]:
            assert len(c["value"]) == 1 + 33 * OPS_PER_PAGE
        reassembled = b"".join(c["value"][1:] for c in by_sec[1])
        assert reassembled == b"".join(ident(op) + u8(1 if new else 0) for op, new in rec["ops"])
        assert not by_sec[3]
    if d["state"] in (STATE_COMMITTED, STATE_REJECTED):
        nb = d["detail_bytes"]
        assert len(by_sec[2]) == -(-nb // DETAIL_PAGE_BYTES)
        for c in by_sec[2][:-1]:
            assert len(c["value"]) == 1 + DETAIL_PAGE_BYTES
        assert b"".join(c["value"][1:] for c in by_sec[2]) == out["detail"]
        assert d["detail_tag"] == rec["detail_tag"]
    if d["state"] == STATE_REJECTED:
        assert not by_sec[1] and not by_sec[3]
        assert d["code"] == rec["code"]
    if d["state"] == STATE_WAITING:
        assert not by_sec[1] and not by_sec[2]
        ids = b"".join(c["value"][1:] for c in by_sec[3])
        ids = [ids[i : i + 32] for i in range(0, len(ids), 32)]
        assert ids == sorted(set(rec["claim_ops"])) and len(ids) == d["op_count"]
    # Header lengths: committed 94 with received, 86 without; waiting 52 / 44.
    if d["state"] == STATE_COMMITTED:
        assert len(out["value"]) == (94 if rec["received"] is not None else 86)
    if d["state"] == STATE_WAITING:
        assert len(out["value"]) == (52 if rec["received"] is not None else 44)
    # Detail round trips.
    if rec.get("detail_tag") == TAG_BASE_CONFLICT:
        dec = decode_base_conflict(out["detail"])
        assert dec["doc"] == rec["detail"]["doc"]
        b = base_conflict_bounds(rec["detail"])
        assert len(out["detail"]) <= b["per_element_bound"] <= b["total_bound"], "S1 section 3's bound"
        b["actual"] = len(out["detail"])
        out["bound"] = b
    if rec.get("detail_tag") == TAG_SIGNING:
        dec = decode_signing(out["detail"])
        assert dec["reason"] == rec["detail"]["reason"]
        if rec["state"] == STATE_REJECTED:
            # S2 section 8: where the detail carries the sub-code, the two agree.
            sub = {1: "Revoked", 2: "LeaseExpired", 3: "NoGrant"}[dec["reason"]]
            assert rec["code"].endswith(":" + sub)
    if rec.get("detail_tag") == TAG_TREE:
        decode_tree(out["detail"])


# ---------------------------------------------------------------------------
# Fixture records
# ---------------------------------------------------------------------------


def records():
    ck = fx("creating key (host key H)")  # 32 bytes; not a real Ed25519 key
    recs = []

    # 1. committed command, tag 0x0003 for two DAGs (one changed, one not).
    #    DECISION U13: a multi-DAG control request lists the tree's control op first, then one per
    #    document in DocId order. Both ops are `new`, a valid case; under D1 a command's flags are
    #    B5's answers, as for any frame. Record 1b, a signed entry, carries the new-and-duplicate pair:
    #    tag 0x0003 belongs to undo and redo commands (S1 section 3), and a signed entry's commit
    #    takes 0x0000.
    d1 = fx("doc d1")
    u_doc = fx("op u_doc (Undo on doc d1)")
    u_tree = fx("op u_tree (Undo on the tree)")
    recs.append(
        {
            "name": "1-committed-visible-changed",
            "summary": "committed command (undo across the tree and a document): ops [u_tree new, u_doc new], tree first "
            "(U13); detail 0x0003, input order [(Doc d1, unchanged), (Tree, changed)], encoded sorted by DAG bytes "
            "(tree first)",
            "creating_key": ck,
            "request_id": fx("request 1", 16),
            "digest": fx("digest 1"),
            "form": FORM_COMMAND,
            "state": STATE_COMMITTED,
            "ops": [(u_tree, True), (u_doc, True)],
            "detail_tag": TAG_VISIBLE_CHANGED,
            "detail": {"dags": [(dag_doc(d1), False), (dag_tree(), True)]},
            "received": RECEIVED_BASE_MS + 1,
        }
    )

    # 1b. committed signed entry, two ops: one new, one duplicate (the first version's record 1 flags).
    e_new = fx("op e_new (frame 0, stored by this request)")
    e_old = fx("op e_old (frame 1, already stored)")
    recs.append(
        {
            "name": "1b-committed-signed-entry-duplicate",
            "summary": "committed signed entry [e_new, e_old], e_old already stored: ops [e_new new, e_old duplicate]; "
            "detail 0x0000",
            "creating_key": ck,
            "request_id": fx("request 1b", 16),
            "digest": fx("digest 1b"),
            "form": FORM_SIGNED_ENTRY,
            "state": STATE_COMMITTED,
            "ops": [(e_new, True), (e_old, False)],
            "detail_tag": TAG_NONE,
            "detail": None,
            "received": RECEIVED_BASE_MS + 11,
        }
    )

    # 2. committed doc.create, tag 0x0002; node = the creating move's OpId.
    m_new = fx("op m_new (Move child New Doc)")
    recs.append(
        {
            "name": "2-committed-created-node",
            "summary": "committed doc.create: ops [m_new new]; detail 0x0002 node = m_new",
            "creating_key": ck,
            "request_id": fx("request 2", 16),
            "digest": fx("digest 2"),
            "form": FORM_COMMAND,
            "state": STATE_COMMITTED,
            "ops": [(m_new, True)],
            "detail_tag": TAG_CREATED,
            "detail": {"node": m_new},
            "received": RECEIVED_BASE_MS + 2,
        }
    )

    # 3. rejected BaseConflict, variant 1: S1's pure-insert vector.
    #    B = "ab" (t0, offsets 0, 1); insert at 1; C = "aXYb", X from x1, Y from y1 (y1 after x1).
    # B5 G3: the document's ID is its creating move's OpId, m0.
    t0 = fx("op t0 (Insert 'ab')")
    x1 = fx("op x1 (Insert 'X' at 1)")
    y1 = fx("op y1 (Insert 'Y' at 2, parents {x1})")
    m0 = fx("op m0 (creating Move of d0)")
    recs.append(
        {
            "name": "3-rejected-base-conflict-gap-broken",
            "summary": "rejected doc.edit, BaseConflict variant 1, S1's pure-insert vector: B = ab, insert at 1, C = aXYb; "
            "one failing splice with an empty surviving_C; one GapBroken hunk [1,1) whose intruding_C is one segment "
            "[1,3) with runs (x1,0,1), (y1,0,1)",
            "creating_key": ck,
            "request_id": fx("request 3", 16),
            "digest": fx("digest 3"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "BaseConflict:GapBroken",
            "failing": None,  # DECISION U4: a command refused before signing has no failing op
            "detail_tag": TAG_BASE_CONFLICT,
            "detail": {
                "doc": m0,
                "B": [t0],
                "C": [y1],
                "text_heads_C": [y1],
                "tree_heads_C": [m0],
                "variant": 1,
                "splices": [{"splice_index": 0, "surviving_C": []}],
                "hunks": [
                    {
                        "splice_index": 0,
                        "reason": REASON_GAP_BROKEN,
                        "splice_lo": 1,
                        "splice_hi": 1,
                        "lo": 1,
                        "hi": 1,
                        "left": ("char", t0, 0),
                        "right": ("char", t0, 1),
                        "intruding_C": [(1, 3, [(x1, 0, 1), (y1, 0, 1)])],
                        "missing": [],
                        "candidate_starts": [],
                    }
                ],
            },
            "received": RECEIVED_BASE_MS + 3,
            "expect_detail_len": 436,  # S1 section 3, "Its whole detail is 436 bytes"
        }
    )

    # 4. rejected SigningRefused: one revoked (lease term 0) and one lease-expired near-candidate.
    g_rev = fx("op g_rev (Grant, lease_term 0, revoked)")
    r_rev = fx("op r_rev (Revocation of g_rev)")
    g_exp = fx("op g_exp (Grant, lease_term 1796428000)")
    cands4 = [
        {"grant": g_rev, "expires_at": None, "revocations": [r_rev]},
        {"grant": g_exp, "expires_at": 1796428000, "revocations": []},
    ]
    cands4.sort(key=lambda c: c["grant"], reverse=True)  # input order differs from the encoded order
    recs.append(
        {
            "name": "4-rejected-signing-refused",
            "summary": "rejected doc.edit, SigningRefused: near-candidates g_rev (lease_term 0, so expires_at absent; "
            "revoked by r_rev) and g_exp (expires_at 1796428000 s, no revocation); reason Revoked, the first in order "
            "that applies; candidates sorted by grant ID",
            "creating_key": ck,
            "request_id": fx("request 4", 16),
            "digest": fx("digest 4"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "SigningRefused:Revoked",
            "failing": None,  # DECISION U4
            "detail_tag": TAG_SIGNING,
            "detail": {"reason": SIGNING_REVOKED, "candidates": cands4},
            "received": RECEIVED_BASE_MS + 4,
        }
    )

    # 5. waiting claim with its op list (D51): frames [p2, p1, p2].
    p1 = fx("op p1 (parked frame)")
    p2 = fx("op p2 (parked frame)")
    recs.append(
        {
            "name": "5-waiting-claim",
            "summary": "waiting claim of a signed entry with frames [p2, p1, p2]: section 3 holds the OpIds sorted by raw "
            "bytes without duplicates, op_count 2",
            "creating_key": ck,
            "request_id": fx("request 5", 16),
            "digest": fx("digest 5"),
            "form": FORM_SIGNED_ENTRY,
            "state": STATE_WAITING,
            "claim_ops": [p2, p1, p2],
            "received": RECEIVED_BASE_MS + 5,
        }
    )

    # 6. received absent: a rejected signed entry, B5's Unauthorized:Revoked on frame 1.
    f0 = fx("op f0 (frame 0, fine)")
    f1 = fx("op f1 (frame 1, Unauthorized:Revoked)")
    recs.append(
        {
            "name": "6-rejected-no-received",
            "summary": "rejected signed entry [f0, f1], B5's Unauthorized:Revoked on frame 1, failing (1, f1); "
            "detail 0x0000; no usable clock, so received is absent",
            "creating_key": ck,
            "request_id": fx("request 6", 16),
            "digest": fx("digest 6"),
            "form": FORM_SIGNED_ENTRY,
            "state": STATE_REJECTED,
            "code": "Unauthorized:Revoked",
            "failing": (1, f1),  # DECISION U5: the index is zero-based
            "detail_tag": TAG_NONE,
            "detail": None,
            "received": None,
            "rejected_seen_ops": [f0, f1],
        }
    )

    # 7. committed signed entry with 1,025 ops: page 0 holds 1,024, page 1 holds one.
    ops7 = [fx_bulk("case7/op/%04d" % i) for i in range(1024)]
    recs.append(
        {
            "name": "7-committed-two-pages",
            "summary": "committed signed entry of 1,025 frames: op i (0..1023) is SHA-256('fixture:case7/op/%04d' % i), "
            "new; frame 1024 repeats op 0, duplicate; detail 0x0000",
            "creating_key": ck,
            "request_id": fx("request 7", 16),
            "digest": fx("digest 7"),
            "form": FORM_SIGNED_ENTRY,
            "state": STATE_COMMITTED,
            "ops": [(op, True) for op in ops7] + [(ops7[0], False)],
            "detail_tag": TAG_NONE,
            "detail": None,
            "received": RECEIVED_BASE_MS + 7,
            "no_hex": True,
        }
    )
    return recs


def extra_records():
    """Records beyond the seven asked for. Kept apart so a doubt here does not touch 1-7."""
    ck = fx("creating key (host key H)")
    recs = []

    # X1. S2 2.7's internal break: B = a🙂bc, delete [1,3), C = Qa🙂Xbc.
    # B5 G3: document d0's ID is its creating move's OpId, m0.
    t0b = fx("op t0b (Insert 'a\U0001F642bc')")
    q1 = fx("op q1 (Insert 'Q' at 0)")
    xb = fx("op xb (Insert 'X' between \U0001F642 and b)")
    m0 = fx("op m0 (creating Move of d0)")
    recs.append(
        {
            "name": "X1-rejected-base-conflict-run-broken",
            "summary": "S2 2.7's example: B = a\U0001F642bc (t0b), deleting [1,3), C = Qa\U0001F642Xbc; surviving_C "
            "[2,3) and [4,5); one RunBroken hunk [2,2) with intruding_C [3,4); C frontier {q1, xb} given unsorted",
            "creating_key": ck,
            "request_id": fx("request X1", 16),
            "digest": fx("digest X1"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "BaseConflict:RunBroken",
            "failing": None,
            "detail_tag": TAG_BASE_CONFLICT,
            "detail": {
                "doc": m0,
                "B": [t0b],
                "C": sorted([q1, xb], reverse=True),
                "text_heads_C": sorted([q1, xb], reverse=True),
                "tree_heads_C": [m0],
                "variant": 1,
                "splices": [{"splice_index": 0, "surviving_C": [(2, 3, [(t0b, 1, 1)]), (4, 5, [(t0b, 2, 1)])]}],
                "hunks": [
                    {
                        "splice_index": 0,
                        "reason": REASON_RUN_BROKEN,
                        "splice_lo": 1,
                        "splice_hi": 3,
                        "lo": 2,
                        "hi": 2,
                        "left": ("char", t0b, 1),
                        "right": ("char", t0b, 2),
                        "intruding_C": [(3, 4, [(xb, 0, 1)])],
                        "missing": [],
                        "candidate_starts": [],
                    }
                ],
            },
            "received": RECEIVED_BASE_MS + 101,
        }
    )

    # X2. S1's --merge vector: B = abcde, delete [1,4), X between b and c, c deleted in C.
    del_op = fx("op del (Delete [1,4) under --merge)")
    recs.append(
        {
            "name": "X2-committed-merge-overlaps",
            "summary": "S1's --merge vector: overlaps [2,2) then [2,3), both RunBroken (input order reversed, and "
            "[2,3) given twice: D4 deduplicates identical tuples)",
            "creating_key": ck,
            "request_id": fx("request X2", 16),
            "digest": fx("digest X2"),
            "form": FORM_COMMAND,
            "state": STATE_COMMITTED,
            "ops": [(del_op, True)],
            "detail_tag": TAG_MERGE_OVERLAPS,
            "detail": {"overlaps": [(0, 2, 3, REASON_RUN_BROKEN), (0, 2, 2, REASON_RUN_BROKEN), (0, 2, 3, REASON_RUN_BROKEN)]},
            "received": RECEIVED_BASE_MS + 102,
        }
    )

    # X3. BaseConflict variant 2, MovedToTrash.
    t0 = fx("op t0 (Insert 'ab')")
    mv = fx("op mv (Move of dir A to TRASH)")
    dir_a = fx("node A (directory holding d0)")
    recs.append(
        {
            "name": "X3-rejected-moved-to-trash",
            "summary": "BaseConflict variant 2: d0's directory A entered TRASH by mv; no hunks",
            "creating_key": ck,
            "request_id": fx("request X3", 16),
            "digest": fx("digest X3"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "BaseConflict:MovedToTrash",
            "failing": None,
            "detail_tag": TAG_BASE_CONFLICT,
            "detail": {
                "doc": m0,
                "B": [t0],
                "C": [t0, mv],
                "text_heads_C": [t0],
                "tree_heads_C": [mv],
                "variant": 2,
                "trash_node": dir_a,
            },
            "received": RECEIVED_BASE_MS + 103,
        }
    )

    # X4. Tree code, tag 0x0012: NodeNotPlaced{node}; n's ancestor A has no position in C.
    n = fx("node n (named x in A)")
    recs.append(
        {
            "name": "X4-rejected-node-not-placed",
            "summary": "move(n, D) refused with NodeNotPlaced:node: n (A/x in B and C) and A (ROOT/A in B, no position in C), "
            "sorted by node",
            "creating_key": ck,
            "request_id": fx("request X4", 16),
            "digest": fx("digest X4"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "NodeNotPlaced:node",
            "failing": None,
            "detail_tag": TAG_TREE,
            "detail": {
                "nodes": [
                    {"node": n, "B": (dir_a, "x"), "C": (dir_a, "x")},
                    {"node": dir_a, "B": (ROOT, "A"), "C": None},
                ]
            },
            "received": RECEIVED_BASE_MS + 104,
        }
    )

    # X5. Two pages in both sections: an undo across 1,999 documents and the tree.
    docs = [fx_bulk("caseX5/doc/%04d" % i) for i in range(1999)]
    ops = [fx_bulk("caseX5/op/%04d" % i) for i in range(2000)]
    dags = [(dag_doc(dd), i % 2 == 0) for i, dd in enumerate(docs)] + [(dag_tree(), True)]
    recs.append(
        {
            "name": "X5-committed-two-pages-each",
            "summary": "committed undo across 1,999 documents and the tree: 2,000 ops "
            "(op i = SHA-256('fixture:caseX5/op/%04d' % i), all new; by U13, op 0 stands for the tree's control op "
            "and op 1 + j for that of the j-th document in DocId order), detail 0x0003 with 2,000 DAGs "
            "(doc i = SHA-256('fixture:caseX5/doc/%04d' % i), changed when i is even; the tree changed): "
            "68,008 bytes, so two detail pages",
            "creating_key": ck,
            "request_id": fx("request X5", 16),
            "digest": fx("digest X5"),
            "form": FORM_COMMAND,
            "state": STATE_COMMITTED,
            "ops": [(op, True) for op in ops],
            "detail_tag": TAG_VISIBLE_CHANGED,
            "detail": {"dags": dags},
            "received": RECEIVED_BASE_MS + 105,
            "no_hex": True,
        }
    )

    # X6. Tag 0x0013 with two revocations of one grant: exercises DECISION U7.
    g_rev = fx("op g_rev (Grant, lease_term 0, revoked)")
    r_rev = fx("op r_rev (Revocation of g_rev)")
    r_rev2 = fx("op r_rev2 (second Revocation of g_rev)")
    revs = sorted([r_rev, r_rev2], reverse=True)
    recs.append(
        {
            "name": "X6-rejected-signing-two-revocations",
            "summary": "SigningRefused:Revoked with one near-candidate revoked twice; its revocations given in "
            "decreasing order and encoded increasing (DECISION U7)",
            "creating_key": ck,
            "request_id": fx("request X6", 16),
            "digest": fx("digest X6"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "SigningRefused:Revoked",
            "failing": None,
            "detail_tag": TAG_SIGNING,
            "detail": {"reason": SIGNING_REVOKED, "candidates": [{"grant": g_rev, "expires_at": None, "revocations": revs}]},
            "received": RECEIVED_BASE_MS + 106,
        }
    )

    # X7. DECISION U4b and D7: a command whose built op fails B5 names it: its position in the order the
    #     host built the request's ops, and its OpId. A replace builds its Delete, then its Insert.
    d_op = fx("op d_op (built Delete of a replace)")
    i_op = fx("op i_op (built Insert of a replace, holds)")
    recs.append(
        {
            "name": "X7-rejected-command-built-op-held",
            "summary": "doc.edit replace built [Delete d_op, Insert i_op]; i_op holds (CapacityExceeded), so the command "
            "is rejected with failing (1, i_op); detail 0x0000",
            "creating_key": ck,
            "request_id": fx("request X7", 16),
            "digest": fx("digest X7"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "CapacityExceeded",
            "failing": (1, i_op),
            "detail_tag": TAG_NONE,
            "detail": None,
            "received": RECEIVED_BASE_MS + 107,
        }
    )

    # X8. DECISION D4: an AmbiguousSlide hunk. S2 2.2's vector: B = a1a2 (one op ta, offsets 0 and 1),
    #     the whole-content draft "a", C = a1Xa2. The diff deletes one "a"; its candidate starts are {0, 1},
    #     its deleted length 1, so the failing range is [0, 2). The splice's own range is taken as the
    #     leftmost slide, [0, 1) (S1 errata F1). Both anchors are the sentinels, so intruding_C is X at
    #     [1, 2). The splice's surviving_C covers the failing range (S1 errata, a slide hunk's missing,
    #     extended): a1 at [0, 1) and a2 at [2, 3) in C, two segments since X lies between them.
    # B5 G3: the document's ID is its creating move's OpId, m2.
    ta = fx("op ta (Insert 'aa')")
    xa = fx("op xa (Insert 'X' between the two a)")
    m2 = fx("op m2 (creating Move of d2)")
    recs.append(
        {
            "name": "X8-rejected-ambiguous-slide",
            "summary": "S2 2.2's slide vector: B = a1a2, draft 'a', C = a1Xa2; one AmbiguousSlide hunk, failing range "
            "[0,2) = [min start, max start + len) over candidate starts {0,1}, len 1; surviving_C covers the failing "
            "range: a1 at [0,1) and a2 at [2,3)",
            "creating_key": ck,
            "request_id": fx("request X8", 16),
            "digest": fx("digest X8"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "BaseConflict:AmbiguousSlide",
            "failing": None,
            "detail_tag": TAG_BASE_CONFLICT,
            "detail": {
                "doc": m2,
                "B": [ta],
                "C": [xa],
                "text_heads_C": [xa],
                "tree_heads_C": [m2],
                "variant": 1,
                "splices": [{"splice_index": 0, "surviving_C": [(0, 1, [(ta, 0, 1)]), (2, 3, [(ta, 1, 1)])]}],
                "hunks": [
                    {
                        "splice_index": 0,
                        "reason": REASON_AMBIGUOUS_SLIDE,
                        "splice_lo": 0,
                        "splice_hi": 1,
                        "lo": 0,
                        "hi": 2,
                        "left": ("start",),
                        "right": ("end",),
                        "intruding_C": [(1, 2, [(xa, 0, 1)])],
                        "missing": [],
                        "candidate_starts": [0, 1],
                    }
                ],
            },
            "received": RECEIVED_BASE_MS + 108,
        }
    )

    # X9. S1's size-bound errata row: B = LabR (t0l, offsets 0-3); d1l deletes a concurrently, so C = LbR.
    #     Splices [(1, 1, ""), (2, 0, "X")]. Both hunks list a, one missing character in two hunks (F2).
    #     Its detail is 699 bytes: 192 for the doc and four one-ID Frontiers, 17, 2 x 12, 2 x 119, 2 x 114.
    t0l = fx("op t0l (Insert 'LabR')")
    d1l = fx("op d1l (Delete of a, concurrent)")
    m5 = fx("op m5 (creating Move of the LabR document)")
    L_ = ("char", t0l, 0)
    b_ = ("char", t0l, 2)
    recs.append(
        {
            "name": "X9-rejected-missing-in-two-hunks",
            "summary": "S1's size-bound vector: B = LabR, a deleted concurrently (C = LbR); the request deletes [1,2) "
            "then inserts X at [2,2); a RunBroken hunk and a GapBroken hunk both list a in missing",
            "creating_key": ck,
            "request_id": fx("request X9", 16),
            "digest": fx("digest X9"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "BaseConflict:RunBroken",
            "failing": None,
            "detail_tag": TAG_BASE_CONFLICT,
            "detail": {
                "doc": m5,
                "B": [t0l],
                "C": [d1l],
                "text_heads_C": [d1l],
                "tree_heads_C": [m5],
                "variant": 1,
                "splices": [{"splice_index": 0, "surviving_C": []}, {"splice_index": 1, "surviving_C": []}],
                "hunks": [
                    {
                        "splice_index": 1,
                        "reason": REASON_GAP_BROKEN,
                        "splice_lo": 2,
                        "splice_hi": 2,
                        "lo": 2,
                        "hi": 2,
                        "left": L_,
                        "right": b_,
                        "intruding_C": [],
                        "missing": [((t0l, 1, 1), L_, b_)],
                        "candidate_starts": [],
                    },
                    {
                        "splice_index": 0,
                        "reason": REASON_RUN_BROKEN,
                        "splice_lo": 1,
                        "splice_hi": 2,
                        "lo": 1,
                        "hi": 2,
                        "left": L_,
                        "right": b_,
                        "intruding_C": [],
                        "missing": [((t0l, 1, 1), L_, b_)],
                        "candidate_starts": [],
                    },
                ],
            },
            "received": RECEIVED_BASE_MS + 109,
            "expect_detail_len": 699,
        }
    )

    # X10. Finding 6: a slide hunk's missing uses its failing range (field 4). B = a1a2 (tc, offsets 0, 1),
    #      draft "a", C = a1, a2 deleted by dc. The leftmost placement [0, 1) has no missing target, but the
    #      failing range [0, 2) lists a2, between a1 and the end.
    tc = fx("op tc (Insert 'aa')")
    dc = fx("op dc (Delete of the second a, concurrent)")
    m6 = fx("op m6 (creating Move of the aa document)")
    recs.append(
        {
            "name": "X10-rejected-slide-missing",
            "summary": "B = a1a2, draft 'a', C = a1 (a2 deleted); one AmbiguousSlide hunk, own range [0,1), failing "
            "range [0,2), starts {0,1}, missing [((tc,1,1), a1, end)]; surviving_C, over the failing range, a1 at [0,1)",
            "creating_key": ck,
            "request_id": fx("request X10", 16),
            "digest": fx("digest X10"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "BaseConflict:AmbiguousSlide",
            "failing": None,
            "detail_tag": TAG_BASE_CONFLICT,
            "detail": {
                "doc": m6,
                "B": [tc],
                "C": [dc],
                "text_heads_C": [dc],
                "tree_heads_C": [m6],
                "variant": 1,
                "splices": [{"splice_index": 0, "surviving_C": [(0, 1, [(tc, 0, 1)])]}],
                "hunks": [
                    {
                        "splice_index": 0,
                        "reason": REASON_AMBIGUOUS_SLIDE,
                        "splice_lo": 0,
                        "splice_hi": 1,
                        "lo": 0,
                        "hi": 2,
                        "left": ("start",),
                        "right": ("end",),
                        "intruding_C": [],
                        "missing": [((tc, 1, 1), ("char", tc, 0), ("end",))],
                        "candidate_starts": [0, 1],
                    }
                ],
            },
            "received": RECEIVED_BASE_MS + 110,
        }
    )

    # X11. D3: a run range whose two missing targets are contiguous offsets of one op merge into one run.
    #      B = LabcR (tr, offsets 0-4); the request deletes [1,3), "ab"; dr deletes a and b concurrently, so
    #      C = LcR. One RunBroken hunk [1,3), missing [((tr,1,2), L, c)], not two entries.
    tr = fx("op tr (Insert 'LabcR')")
    dr = fx("op dr (Delete of ab, concurrent)")
    m7 = fx("op m7 (creating Move of the LabcR document)")
    recs.append(
        {
            "name": "X11-rejected-missing-merged",
            "summary": "B = LabcR, the request deletes [1,3), C = LcR (a and b deleted); one RunBroken hunk [1,3) whose "
            "missing is one merged run (tr,1,2) between L and c (D3)",
            "creating_key": ck,
            "request_id": fx("request X11", 16),
            "digest": fx("digest X11"),
            "form": FORM_COMMAND,
            "state": STATE_REJECTED,
            "code": "BaseConflict:RunBroken",
            "failing": None,
            "detail_tag": TAG_BASE_CONFLICT,
            "detail": {
                "doc": m7,
                "B": [tr],
                "C": [dr],
                "text_heads_C": [dr],
                "tree_heads_C": [m7],
                "variant": 1,
                "splices": [{"splice_index": 0, "surviving_C": []}],
                "hunks": [
                    {
                        "splice_index": 0,
                        "reason": REASON_RUN_BROKEN,
                        "splice_lo": 1,
                        "splice_hi": 3,
                        "lo": 1,
                        "hi": 3,
                        "left": ("char", tr, 0),
                        "right": ("char", tr, 3),
                        "intruding_C": [],
                        "missing": [((tr, 1, 2), ("char", tr, 0), ("char", tr, 3))],
                        "candidate_starts": [],
                    }
                ],
            },
            "received": RECEIVED_BASE_MS + 111,
        }
    )
    return recs


def check_unmerged_refused():
    """D3, the other way round: X11's missing given as two entries is refused, and two entries with
    different anchors are accepted unmerged."""
    z = fx_bulk("check/op")
    L, c = ("char", z, 0), ("char", z, 3)
    try:
        check_missing_merged([((z, 1, 1), L, c), ((z, 2, 1), L, c)])
    except AssertionError:
        pass
    else:
        raise AssertionError("two mergeable missing entries were accepted")
    # Contiguous offsets of one op, with a surviving character of another op between them in B:
    # the anchors differ, so the two entries stay apart.
    x = ("char", fx_bulk("check/intruder"), 0)
    check_missing_merged([((z, 1, 1), L, x), ((z, 2, 1), x, c)])


# ---------------------------------------------------------------------------
# JSON
# ---------------------------------------------------------------------------


def jsonable(x):
    if isinstance(x, (bytes, bytearray)):
        return bytes(x).hex()
    if isinstance(x, dict):
        return {k: jsonable(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [jsonable(v) for v in x]
    return x


def inputs_of(rec):
    keep = {k: v for k, v in rec.items() if k not in ("name", "summary", "no_hex", "expect_detail_len", "rejected_seen_ops")}
    if rec.get("no_hex"):
        # Large inputs are given by their derivation rule (in "summary") and counts.
        if "ops" in keep:
            keep["ops"] = {"count": len(rec["ops"]), "new": sum(1 for _, n in rec["ops"] if n), "rule": "see summary"}
        if keep.get("detail") and "dags" in keep["detail"]:
            keep["detail"] = {"dags": {"count": len(rec["detail"]["dags"]), "rule": "see summary"}}
    return jsonable(keep)


def emit(rec, out):
    no_hex = rec.get("no_hex", False)
    e = {
        "name": rec["name"],
        "summary": rec["summary"],
        "inputs": inputs_of(rec),
        "requests": {
            "key": out["key"].hex(),
            "value_len": len(out["value"]),
            "hashed_prefix_len": None if out["record_hashed"] is None else len(out["record_hashed"]),
        },
        "fingerprint": None if out["fingerprint"] is None else out["fingerprint"].hex(),
        "fingerprint_input_len": out["fp_input_len"],
        "detail_len": len(out["detail"]),
        "request_chunks": [],
    }
    if not no_hex:
        e["requests"]["value"] = out["value"].hex()
        if out["detail"]:
            e["detail_hex"] = out["detail"].hex()
    for c in out["chunks"]:
        ce = {"section": c["section"], "page": c["page"], "key": c["key"].hex(), "value_len": len(c["value"])}
        if not no_hex:
            ce["value"] = c["value"].hex()
        e["request_chunks"].append(ce)
    if "bound" in out:
        e["base_conflict_size"] = out["bound"]
    if rec.get("rejected_seen_ops"):
        # DECISION U10: rejected_seen's value is 0x01 || request ID.
        e["rejected_seen"] = [
            {"key": (rec["creating_key"] + op).hex(), "value": (u8(1) + rec["request_id"]).hex()}
            for op in rec["rejected_seen_ops"]
        ]
    return e


def check_stated_element_sizes():
    """The per-element sizes S1 section 3 states for a BaseConflict detail, which no fixture choice can move.

    "12 bytes per failing splice, 119 per hunk, 56 per surviving target, 114 per missing target,
    56 per intruding character of C, and 4 per candidate start": each is the largest encoding of one element.
    """
    z = bytes(32)
    ch = ("char", z, 0)
    # A failing splice with an empty surviving_C.
    assert len(u32(0) + seq([], enc_segment)) == 12
    # A hunk with two character anchors and empty intruding_C, missing and candidate_starts.
    h = {
        "splice_index": 0,
        "reason": REASON_RUN_BROKEN,
        "splice_lo": 0,
        "splice_hi": 1,
        "lo": 0,
        "hi": 1,
        "left": ch,
        "right": ch,
        "intruding_C": [],
        "missing": [],
        "candidate_starts": [],
    }
    assert len(enc_hunk(h)) == 119
    # One character of C alone in its segment, in one run: a surviving target or an intruding character.
    assert len(enc_segment((0, 1, [(z, 0, 1)]))) == 56
    # One missing target, in its own run, with two character anchors.
    assert len(enc_run((z, 0, 1)) + enc_anchor(ch) + enc_anchor(ch)) == 114
    # One candidate start.
    assert len(u32(0)) == 4
    # A character anchor is the largest anchor; a start or end anchor is one byte.
    assert len(enc_anchor(ch)) == 37 and len(enc_anchor(("start",))) == 1 and len(enc_anchor(("end",))) == 1


def generate():
    FIXTURES.clear()
    check_tags()
    check_stated_element_sizes()
    check_unmerged_refused()
    core = records()
    extra = extra_records()
    result = {"core": [], "extra": []}
    for group, recs in (("core", core), ("extra", extra)):
        for rec in recs:
            out = build(rec)
            self_check(rec["name"], rec, out)
            if "expect_detail_len" in rec:
                assert len(out["detail"]) == rec["expect_detail_len"], (rec["name"], len(out["detail"]))
            if rec["name"].startswith("3-"):
                # Arithmetic on the layout change, not an encoding of r4's layout: r4 had no splice list
                # (its Seq count, 8, and one splice entry, 12) and an empty surviving_C Seq (8) inside the hunk.
                r4_len = len(out["detail"]) - 8 - 12 + 8
                assert r4_len == 424, r4_len
            result[group].append(emit(rec, out))
    doc = {
        "about": "Independent byte vectors for S1 section 3's request records (requests and request_chunks), "
        "with the record-layout errata's decisions U1-U14 applied. Fixture bytes are opaque: SHA-256('fixture:' + "
        "label), truncated to the field's width. They are not real digests, keys or OpIds. See README.md.",
        "spec": {
            "s1": "docs/work/2-s1.md r5 (D52), section 3 and errata",
            "s2": "docs/work/2-s2.md r5 (D52), sections 1.4-1.6, 2.6-2.7, 8",
            "b5": "docs/work/1b-b5.md r9, section A.1",
            "errata": "record-layout errata, draft of 2026-12-05: decisions U1-U14, C1-C4, S-a, S-b, amended by D1-D7",
        },
        "fingerprint_rule": "SHA-256(TAG_RECEIPT || R || S1 || S2), TAG_RECEIPT = 'deve-notebook.receipt' NUL; R = the "
        "requests value without its fingerprint and received fields; S1, S2 = the page payloads of sections 1 and 2, "
        "in page order, without page version bytes",
        "tag_receipt_hex": TAG_RECEIPT.hex(),
        "fixture_rule": "bytes = SHA-256(UTF-8('fixture:' + label))[:width]",
        "received_base_ms": RECEIVED_BASE_MS,
        "fixtures": dict(FIXTURES),
        "core": result["core"],
        "extra": result["extra"],
    }
    return doc


def summarize(doc):
    lines = []
    lines.append("Fixtures (label -> hex):")
    for k, v in doc["fixtures"].items():
        lines.append("  %-48s %s" % (k, v))
    for group in ("core", "extra"):
        lines.append("")
        lines.append("== %s ==" % group)
        for e in doc[group]:
            lines.append("")
            lines.append("%s: %s" % (e["name"], e["summary"]))
            lines.append("  requests key   %s" % e["requests"]["key"])
            hp = e["requests"]["hashed_prefix_len"]
            lines.append(
                "  requests value %d bytes%s"
                % (e["requests"]["value_len"], "" if hp is None else " (%d of them hashed as R)" % hp)
            )
            if "value" in e["requests"]:
                lines.append("    %s" % e["requests"]["value"])
            lines.append("  detail         %d bytes" % e["detail_len"])
            for c in e["request_chunks"]:
                lines.append("  chunk s%d p%d   key %s, value %d bytes" % (c["section"], c["page"], c["key"], c["value_len"]))
                if "value" in c:
                    lines.append("    %s" % c["value"])
            if "base_conflict_size" in e:
                b = e["base_conflict_size"]
                lines.append(
                    "  BaseConflict size: actual %d; doc and Frontiers %d; per-element bound %d; total bound %d"
                    % (b["actual"], b["doc_and_frontiers"], b["per_element_bound"], b["total_bound"])
                )
            if "rejected_seen" in e:
                for r in e["rejected_seen"]:
                    lines.append("  rejected_seen key %s value %s" % (r["key"], r["value"]))
            fp = e["fingerprint"]
            lines.append(
                "  fingerprint    %s" % (fp + " (over %d bytes)" % e["fingerprint_input_len"] if fp else "none (a waiting claim has no fingerprint field)")
            )
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--check", action="store_true", help="compare with vectors.json instead of writing it")
    ap.add_argument("--quiet", action="store_true", help="print nothing but errors")
    args = ap.parse_args()
    doc = generate()
    text = json.dumps(doc, indent=2) + "\n"
    if args.check:
        with open(OUT, encoding="utf-8") as f:
            old = f.read()
        if old != text:
            print("vectors.json differs from a fresh run", file=sys.stderr)
            return 1
        if not args.quiet:
            print("vectors.json matches a fresh run")
        return 0
    with open(OUT, "w", encoding="utf-8") as f:
        f.write(text)
    if not args.quiet:
        print(summarize(doc))
    return 0


if __name__ == "__main__":
    sys.exit(main())
