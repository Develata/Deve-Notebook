"""P5-0: the command form's vectors, one or more per durable method.

Encodes, from docs/work/2-s2.md §1.4, §1.10 and §6 and the P5 spec
(docs/work/2-p5.md, "P5-0: bytes, errata and vectors") alone, the request and
digest of every durable command at `method_version` 1. It reads no Rust code
or output. B5's published fixture ops (docs/research/2026-11-24-b5-vectors/
vectors.json) and S2's vectors (docs/research/2026-12-02-s2-vectors/
vectors.json) are read as data.

Standard library only (SHA-256 from hashlib; nothing is signed). Run from the
repository root:

    python3 docs/research/2026-12-15-p5-vectors/gen_vectors.py [--check]

Without --check it writes vectors.json next to this file; with it, it compares
its output with that file byte for byte. It exits 0 only if every internal
check passes (and, with --check, the output matches):

- C1-C5 and E1-E4 of S2 §1.10 are reproduced from their inputs;
- C6's built op is B5's `e1`, byte for byte, and A1's is B5's `AN3`;
- every negative case fails its own decoder check, or differs in digest;
- no two encodable vectors share a digest.

Single implementation: these are Claude's vectors. The gate is P5-1's Rust
encoder (Codex) reproducing them byte for byte.
"""
import hashlib
import json
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
RESEARCH = os.path.join(HERE, "..")
L0 = os.path.join(RESEARCH, "2026-11-24-b5-vectors", "vectors.json")
S2V = os.path.join(RESEARCH, "2026-12-02-s2-vectors", "vectors.json")
OUT = os.path.join(HERE, "vectors.json")

TAG_REQUEST_DIGEST = b"deve-notebook.request-digest\0"
TAG_OP_ID = b"deve-notebook.op-id\0"

REQUEST_VERSION = 1
FORM_COMMAND = 0x01
FORM_SIGNED_ENTRY = 0x02
INPUT_SPLICES = 0x01
INPUT_WHOLE = 0x02

MAIN = bytes(16)
BRANCH_B = bytes([0x42]) * 16  # B5 §F's branch B
BRANCH_C = bytes([0x43]) * 16  # B5 §F's branch C
ROOT = bytes(32)
TRASH = bytes([0xFF]) * 32


# ------------------------------------------------------------ primitives (B5 §A.1, S2 §1.4)
def u8(n):
    return struct.pack(">B", n)


def u16(n):
    return struct.pack(">H", n)


def u32(n):
    return struct.pack(">I", n)


def u64(n):
    return struct.pack(">Q", n)


def string(text):
    b = text.encode("utf-8")
    return u32(len(b)) + b


def blob(b):
    return u32(len(b)) + b


def set32(ids):
    """`set32(F)`: a count, then the IDs strictly increasing by raw bytes."""
    ids = sorted(ids)
    assert all(len(i) == 32 for i in ids)
    assert all(a < b for a, b in zip(ids, ids[1:])), "set items must be distinct"
    return u32(len(ids)) + b"".join(ids)


def intent(n):
    """IntentId::from_u64: 8 zero bytes, then n big-endian (B5 §F)."""
    return bytes(8) + u64(n)


def actor(name):
    """B5 §F's actors: the ASCII name, zero-padded to 32 bytes."""
    b = name.encode("ascii")
    return b + bytes(32 - len(b))


def opt16(x):
    return u8(0) if x is None else u8(1) + x


# ------------------------------------------------------------ the request (S2 §1.4)
def command(repo, method, author, args, method_version=1):
    assert 1 <= len(method) <= 64 and all(c in "abcdefghijklmnopqrstuvwxyz0123456789._-" for c in method)
    return (u16(REQUEST_VERSION) + repo + u8(FORM_COMMAND) + string(method)
            + u16(method_version) + author + args)


def signed_entry(repo, frames):
    assert frames
    return u16(REQUEST_VERSION) + repo + u8(FORM_SIGNED_ENTRY) + u32(len(frames)) + b"".join(
        blob(f) for f in frames)


def digest(request):
    return hashlib.sha256(TAG_REQUEST_DIGEST + request).digest()


def b_(branch, base, intent_id):
    """`B` = branch[16] ‖ set32(base) ‖ intent[16]."""
    assert len(branch) == 16 and len(intent_id) == 16
    return branch + set32(base) + intent_id


# The args of every durable method, in S2 §6's catalog order (P5 spec, P5-0's table).
def args_create(parent, b, name):  # doc.create, dir.create
    return parent + b + string(name)


def args_rename(node, b, name):
    return node + b + string(name)


def args_move(node, b, dst):  # tree.move, tree.restore
    return node + b + dst


def args_delete(node, b):
    return node + b


def args_edit(doc, b, merge, splices=None, whole=None):
    out = doc + b + u8(1 if merge else 0)
    if whole is None:
        out += u8(INPUT_SPLICES) + u32(len(splices))
        for pos, length, text in splices:
            out += u32(pos) + u32(length) + string(text)
    else:
        assert splices is None
        out += u8(INPUT_WHOLE) + string(whole)
    return out


def args_anchor(b, name, message):
    return b + string(name) + string(message)


def args_undo(b, target_author, target_intent):
    return b + target_author + target_intent


def args_redo(b, targets):
    return b + set32(targets)


def args_alias_put(name, expected, to, intent_id):
    return string(name) + opt16(expected) + to + intent_id


def args_alias_remove(name, expected, intent_id):
    return string(name) + expected + intent_id


# ------------------------------------------------------------ a strict decoder, for the negative cases
class DecodeError(Exception):
    pass


class Reader:
    def __init__(self, data):
        self.d, self.i = data, 0

    def take(self, n):
        if n > len(self.d) - self.i:
            raise DecodeError("length overflow")
        out = self.d[self.i:self.i + n]
        self.i += n
        return out

    def num(self, fmt, n):
        return struct.unpack(fmt, self.take(n))[0]

    def str_(self):
        b = self.take(self.num(">I", 4))
        try:
            return b.decode("utf-8")
        except UnicodeDecodeError:
            raise DecodeError("invalid UTF-8")

    def set32(self):
        n = self.num(">I", 4)
        ids = [self.take(32) for _ in range(n)]
        if any(a >= b for a, b in zip(ids, ids[1:])):
            raise DecodeError("set out of order or repeated")
        return ids

    def b_(self):
        return self.take(16), self.set32(), self.take(16)

    def end(self):
        if self.i != len(self.d):
            raise DecodeError("trailing bytes")


def decode_command(req):
    """Decodes a command request strictly; returns (method, args) or raises."""
    r = Reader(req)
    if r.num(">H", 2) != REQUEST_VERSION:
        raise DecodeError("request version")
    r.take(32)
    if r.num(">B", 1) != FORM_COMMAND:
        raise DecodeError("not a command")
    method = r.str_()
    if r.num(">H", 2) != 1:
        raise DecodeError("method_version is not 1")
    r.take(32)
    if method in ("doc.create", "dir.create"):
        a = (r.take(32), r.b_(), r.str_())
    elif method == "tree.rename":
        a = (r.take(32), r.b_(), r.str_())
    elif method in ("tree.move", "tree.restore"):
        a = (r.take(32), r.b_(), r.take(32))
    elif method == "tree.delete":
        a = (r.take(32), r.b_())
    elif method == "doc.edit":
        doc, b = r.take(32), r.b_()
        merge = r.num(">B", 1)
        if merge > 1:
            raise DecodeError("merge flag")
        tag = r.num(">B", 1)
        if tag == INPUT_SPLICES:
            inp = [(r.num(">I", 4), r.num(">I", 4), r.str_()) for _ in range(r.num(">I", 4))]
        elif tag == INPUT_WHOLE:
            inp = r.str_()
        else:
            raise DecodeError("input tag")
        a = (doc, b, merge, tag, inp)
    elif method == "anchor.create":
        a = (r.b_(), r.str_(), r.str_())
    elif method == "undo.intent":
        a = (r.b_(), r.take(32), r.take(16))
    elif method == "redo.ops":
        a = (r.b_(), r.set32())
    elif method == "branch.alias.put":
        name = r.str_()
        tag = r.num(">B", 1)
        if tag not in (0, 1):
            raise DecodeError("option tag")
        expected = r.take(16) if tag == 1 else None
        a = (name, expected, r.take(16), r.take(16))
    elif method == "branch.alias.remove":
        a = (r.str_(), r.take(16), r.take(16))
    else:
        raise DecodeError("unknown method")
    r.end()
    return method, a


# ------------------------------------------------------------ B5 op bodies, for the two built-op checks
def op_body(repo, target, branch, signer, author, grant, intent_id, parents, auth_deps, payload):
    """B5 §A's body, written from its fields (rules version 1)."""
    assert not set(parents) & set(auth_deps)
    return (u16(1) + repo + target + branch + signer + author
            + (u8(0) if grant is None else u8(1) + grant) + intent_id
            + set32(parents) + set32(auth_deps) + payload)


def minimal_auth_deps(witnesses, parents, past):
    """S2 §2.6: the witnesses, minus every one in the `ledger_past` of the
    op's `parents` or of another witness."""
    covered = set()
    for p in parents:
        covered |= past(p) | {p}
    for w in witnesses:
        covered |= past(w)
    return sorted(set(w for w in witnesses if w not in covered))


def main():
    check = "--check" in sys.argv[1:]
    with open(L0) as f:
        l0 = json.load(f)
    with open(S2V) as f:
        s2v = json.load(f)

    ops = l0["ops"]
    oid = {n: bytes.fromhex(ops[n]["op_id"]) for n in ops}
    for n in ops:  # every L0 OpId recomputes from its body (B5 §A.4)
        assert hashlib.sha256(TAG_OP_ID + bytes.fromhex(ops[n]["body"])).digest() == oid[n], n
    key = {n: bytes.fromhex(h) for n, h in l0["keys"].items()}
    r1 = bytes.fromhex(l0["repos"]["R1"])
    b5_intent = {n: intent(v) for n, v in l0["intents"].items()}

    # The dependency edges (parents ∪ auth_deps) of the fixture ops used here,
    # from B5 §F's rows (docs/work/1b-b5.md:458-508).
    deps = {"g1": [], "g4": [], "c0": ["g1"], "t0": ["c0"], "tX": ["t0"], "g7": ["tX"],
            "e1": ["t0", "g7"], "m1": ["c0"], "AN3": ["g1"]}

    def past(op_id):
        name = next(n for n, v in oid.items() if v == op_id)
        out, todo = set(), list(deps[name])
        while todo:
            d = todo.pop()
            if oid[d] not in out:
                out.add(oid[d])
                todo.extend(deps[d])
        return out

    out = {
        "spec": "docs/work/2-p5.md, P5-0 (signed D56, 2026-12-16); docs/work/2-s2.md §1.4, §1.10, §6",
        "inputs": {
            "repo": "R1 of the L0 vectors",
            "ops": "B5's L0 fixture ops (docs/research/2026-11-24-b5-vectors/vectors.json), read as data",
            "intents": "IntentId::from_u64(n): 8 zero bytes, then n big-endian; B5's fixture intents by their L0 numbers",
            "actors": "B5's actors: the ASCII name zero-padded to 32 bytes",
            "branches": "MAIN = 0x00 x 16; B = 0x42 x 16; C = 0x43 x 16 (B5 §F)",
            "store_S": "the admitted ops g1, g4, c0, t0, m1 (B5 §F); the tree's heads {m1}, c0's text heads {t0} with text \"ab\"; "
                       "the host key D1, a session of author P (g1: authors E and P, MAIN, any proposal branch, all five capabilities, no lease)",
        },
        "reproduced": {},
        "commands": {},
        "negative": {},
    }

    # ---- S2 §1.10's vectors, reproduced from their inputs
    def frame(name):
        body = bytes.fromhex(ops[name]["body"])
        return u32(len(body)) + body + bytes.fromhex(ops[name]["signature"])

    g1f, g2f = frame("g1"), frame("g2")
    g1x = bytearray(g1f)
    g1x[-1] ^= 0x01
    p = actor("P")
    c1 = dict(doc=oid["c0"], b=b_(MAIN, [oid["t0"]], intent(1000)), merge=False,
              splices=[(0, 0, "hi "), (3, 2, "\u00e9")])
    mine = {
        "E1": signed_entry(r1, [g1f]),
        "E2": signed_entry(r1, [g1f, g2f]),
        "E3": signed_entry(r1, [g2f, g1f]),
        "E4": signed_entry(r1, [bytes(g1x)]),
        "C1": command(r1, "doc.edit", p, args_edit(**c1)),
        "C2": command(r1, "doc.edit", actor("Q"), args_edit(**c1)),
        "C3": command(r1, "doc.edit", p, args_edit(**dict(c1, merge=True))),
        "C4": command(r1, "doc.edit", p, args_edit(**dict(c1, splices=[(0, 0, "hi "), (3, 2, "e\u0301")]))),
        "C5": command(r1, "doc.edit", p, args_edit(**dict(c1, splices=None, whole="hi \u00e9c\n"))),
    }
    for name, req in mine.items():
        pub = s2v["signed_entries" if name[0] == "E" else "commands"][name]
        assert req.hex() == pub["request"] and digest(req).hex() == pub["digest"], name
        out["reproduced"][name] = {"request_len": len(req), "digest": digest(req).hex()}

    # ---- the command vectors
    def put(name, method, author, args, typed, store, expected, note=""):
        req = command(r1, method, author, args)
        got_method, _ = decode_command(req)  # every vector decodes strictly
        assert got_method == method
        assert name not in out["commands"]
        out["commands"][name] = {
            "method": method,
            "method_version": 1,
            "author": author.rstrip(b"\0").decode("ascii"),
            "args": typed,
            "store": store,
            "expected": expected,
            "note": note,
            "request": req.hex(),
            "request_len": len(req),
            "digest": digest(req).hex(),
        }
        return req

    h = lambda b: b.hex()  # noqa: E731
    S = "store_S"
    base_tree = [oid["m1"]]

    put("T1", "doc.create", p, args_create(ROOT, b_(MAIN, base_tree, intent(2001)), "new.md"),
        {"parent": "ROOT", "branch": "MAIN", "base": ["m1"], "intent": 2001, "name": "new.md"}, S,
        "committed: one Move New Doc under ROOT named \"new.md\"; the detail holds the new node's ID, its OpId")
    put("T2", "dir.create", p, args_create(ROOT, b_(MAIN, base_tree, intent(2002)), "notes"),
        {"parent": "ROOT", "branch": "MAIN", "base": ["m1"], "intent": 2002, "name": "notes"}, S,
        "committed: one Move New Dir under ROOT named \"notes\"",
        "T1's arguments but the method and name: the node kind is in the method name")
    put("T3", "tree.rename", p, args_rename(oid["c0"], b_(MAIN, base_tree, intent(2003)), "renamed.md"),
        {"node": "c0", "branch": "MAIN", "base": ["m1"], "intent": 2003, "name": "renamed.md"}, S,
        "committed: one Move of c0 keeping C's parent ROOT, named \"renamed.md\"")
    put("T4", "tree.move", p, args_move(oid["m1"], b_(MAIN, base_tree, intent(2004)), oid["c0"]),
        {"node": "m1", "branch": "MAIN", "base": ["m1"], "intent": 2004, "dst": "c0"}, S,
        "rejected, recorded: NotADirectoryTarget{dst} (c0 is a placed document; S2 §2.5)")
    put("T5", "tree.delete", p, args_delete(oid["m1"], b_(MAIN, base_tree, intent(2005))),
        {"node": "m1", "branch": "MAIN", "base": ["m1"], "intent": 2005}, S,
        "committed: one Move of m1 to TRASH named \"a.md\" (C's name)")
    put("T6", "tree.move", p, args_move(oid["m1"], b_(MAIN, base_tree, intent(2005)), TRASH),
        {"node": "m1", "branch": "MAIN", "base": ["m1"], "intent": 2005, "dst": "TRASH"}, S,
        "committed: delete's checks and effect (S2 §2.5)",
        "T5's node, base and intent as tree.move(m1, TRASH): a distinct request, with its own digest")
    put("T7", "tree.restore", p, args_move(oid["m1"], b_(MAIN, base_tree, intent(2006)), ROOT),
        {"node": "m1", "branch": "MAIN", "base": ["m1"], "intent": 2006, "dst": "ROOT"}, S,
        "rejected, recorded: NotTrashedInBase (the base shows m1 under ROOT; S2 §2.5)")

    # C6: B5's e1 as a command. D4 is the host key, U1 the session's author, g7 the grant.
    c6 = put("C6", "doc.edit", actor("U1"),
             args_edit(oid["c0"], b_(MAIN, [oid["t0"]], b5_intent["e1"]), False, splices=[(1, 1, "")]),
             {"doc": "c0", "branch": "MAIN", "base": ["t0"], "intent": "e1 (%d)" % l0["intents"]["e1"],
              "merge": False, "input": {"splices": [[1, 1, ""]]}},
             "the admitted ops g1, c0, t0, tX, g7; host key D4, a session of author U1 (g7)",
             "committed: one op, B5's e1 (OpId %s)" % ops["e1"]["op_id"],
             "a valid edit; the generator builds its op and checks it is e1's body byte for byte")
    built = op_body(r1, u8(0x02) + oid["c0"], MAIN, key["D4"], actor("U1"), oid["g7"], b5_intent["e1"],
                    [oid["t0"]], minimal_auth_deps([oid["g7"], oid["c0"]], [oid["t0"]], past),
                    u8(0x02) + u32(1) + u32(1))
    assert built.hex() == ops["e1"]["body"], "C6's built op is not e1"
    assert hashlib.sha256(TAG_OP_ID + built).hexdigest().startswith("95f490db")
    assert decode_command(c6)[1][4] == [(1, 1, "")]

    put("C7", "doc.edit", p,
        args_edit(oid["c0"], b_(MAIN, [oid["t0"]], intent(1000)), False, splices=[(1, 1, "\U0001F642")]),
        {"doc": "c0", "branch": "MAIN", "base": ["t0"], "intent": 1000, "merge": False,
         "input": {"splices": [[1, 1, "\U0001F642"]]}},
        "the admitted ops g1, g4, c0, t0; host key D2, a session of author P (g4: author P, MAIN, TEXT)",
        "committed: b replaced by U+1F642 (text \"a\U0001F642\")",
        "a valid replace whose text is 4 bytes of UTF-8 and one scalar; positions count scalars")

    # AC1: B5's AN3 as a command, built and checked as C6 is.
    put("AC1", "anchor.create", p, args_anchor(b_(MAIN, [], b5_intent["AN3"]), "empty", ""),
        {"branch": "MAIN", "base": [], "intent": "AN3 (%d)" % l0["intents"]["AN3"], "name": "empty", "message": ""},
        S, "committed: one op, B5's AN3 (OpId %s)" % ops["AN3"]["op_id"],
        "an empty base is legal for anchor.create; the anchor's construction (owner item 3 (g)): "
        "empty parents, auth_deps = max_L({grant} ∪ base) = {g1}")
    an3 = op_body(r1, u8(0x00), MAIN, key["D1"], p, oid["g1"], b5_intent["AN3"], [], [oid["g1"]],
                  u8(0x10) + string("empty") + string("") + set32([]))
    assert an3.hex() == ops["AN3"]["body"], "AC1's built op is not AN3"

    put("UN1", "undo.intent", p, args_undo(b_(MAIN, [oid["t0"]], intent(2008)), p, b5_intent["t0"]),
        {"branch": "MAIN", "base": ["t0"], "intent": 2008, "target_author": "P",
         "target_intent": "t0 (%d)" % l0["intents"]["t0"]}, S,
        "committed: one Undo on Doc(c0) with parents {t0}")
    put("RD1", "redo.ops", p, args_redo(b_(MAIN, [oid["t0"]], intent(2009)), []),
        {"branch": "MAIN", "base": ["t0"], "intent": 2009, "targets": []}, S,
        "rejected, recorded: InvalidRevert (an empty redo.ops set; owner item 3 (h))")
    put("AL1", "branch.alias.put", p, args_alias_put("draft", None, BRANCH_B, intent(2010)),
        {"name": "draft", "expected": None, "to": "B", "intent": 2010}, S,
        "committed with no ops: draft -> B (g1 covers B)")
    put("AL2", "branch.alias.put", p, args_alias_put("draft", BRANCH_B, BRANCH_C, intent(2011)),
        {"name": "draft", "expected": "B", "to": "C", "intent": 2011}, S,
        "rejected, recorded: AliasChanged (draft is free in store_S, and expected is B)")
    put("AL3", "branch.alias.remove", p, args_alias_remove("draft", BRANCH_B, intent(2012)),
        {"name": "draft", "expected": "B", "intent": 2012}, S,
        "rejected, recorded: AliasChanged (draft is free in store_S)")

    methods = {v["method"] for v in out["commands"].values()}
    assert len(methods) == 12, sorted(methods)

    # ---- negative cases
    neg = out["negative"]

    def bad(name, group, raw, expected, note):
        try:
            decode_command(raw)
        except DecodeError as e:
            reason = str(e)
        else:
            raise AssertionError(name + " decodes")
        neg[name] = {"group": group, "request": raw.hex(), "request_len": len(raw),
                     "decoder": reason, "expected": expected, "note": note}

    al1 = bytes.fromhex(out["commands"]["AL1"]["request"])
    al2 = bytes.fromhex(out["commands"]["AL2"]["request"])
    head = len(command(r1, "branch.alias.put", p, b"")) + len(string("draft"))
    assert al2[head] == 1
    tag2 = bytearray(al2)
    tag2[head] = 2
    bad("N1", "not encodable", bytes(tag2), "decode error (row 1)", "AL2 with option tag 02")
    bad("N2", "not encodable", al1 + b"\0", "decode error (row 1)", "AL1 with one trailing byte")
    t3 = bytes.fromhex(out["commands"]["T3"]["request"])
    bad("N3", "not encodable", t3[:-1], "decode error (row 1)",
        "T3 one byte short: the name's length runs past the end")
    rev = b_(MAIN, [oid["t0"]], intent(2009))[:16] + u32(2) + oid["c0"] + oid["t0"]
    assert oid["c0"] > oid["t0"]
    bad("N4", "not encodable", command(r1, "redo.ops", p, rev + intent(2009) + u32(0)),
        "decode error (row 1)", "a base set {c0, t0} written out of raw-byte order")
    rep = b_(MAIN, [], intent(2009)) + u32(2) + oid["t0"] + oid["t0"]
    bad("N5", "not encodable", command(r1, "redo.ops", p, rep), "decode error (row 1)",
        "a redo.ops target set holding t0 twice")
    v2 = command(r1, "redo.ops", p, args_redo(b_(MAIN, [oid["t0"]], intent(2009)), []), method_version=2)
    bad("N6", "not encodable", v2, "decode error (row 1): the catalog accepts method_version 1 only",
        "RD1 at method_version 2, as raw bytes")
    r1req = bytes.fromhex(out["commands"]["RD1"]["request"])
    assert digest(v2) != digest(r1req)
    neg["N6"]["digest"] = digest(v2).hex()
    neg["N6"]["note"] += "; its digest differs from RD1's"

    def other(name, base_vec, raw, note):
        d = digest(raw).hex()
        assert d != out["commands"][base_vec]["digest"]
        decode_command(raw)
        neg[name] = {"group": "legal bytes, other digest", "of": base_vec, "request": raw.hex(),
                     "request_len": len(raw), "digest": d, "note": note}

    other("D1", "UN1", command(r1, "undo.intent", actor("E"),
                              args_undo(b_(MAIN, [oid["t0"]], intent(2008)), p, b5_intent["t0"])),
          "UN1 with author E")
    other("D2", "UN1", command(r1, "undo.intent", p,
                              args_undo(b_(MAIN, [oid["t0"]], intent(2013)), p, b5_intent["t0"])),
          "UN1 with intent 2013")
    other("D3", "AL1", command(r1, "branch.alias.put", p, args_alias_put("draft", MAIN, BRANCH_B, intent(2010))),
          "AL1 with expected Some(MAIN) instead of None")
    other("D4", "T1", command(r1, "doc.create", p,
                              args_create(ROOT, b_(MAIN, base_tree, intent(2001)), "ne\u0301w.md")),
          "T1's name with e + U+0301 for e: kept as given, no normalization")

    def refused(name, method, args, expected, note):
        req = command(r1, method, p, args)
        decode_command(req)
        neg[name] = {"group": "argument rejection before settlement", "method": method, "request": req.hex(),
                     "request_len": len(req), "digest": digest(req).hex(),
                     "expected": expected + ", unrecorded (row 1)", "note": note}

    bt = b_(MAIN, base_tree, intent(2003))
    refused("X1", "tree.rename", args_rename(ROOT, bt, "a/b"), "InvalidParams (ReservedNode) on node",
            "both node and name fail; node comes first in parameter order")
    refused("X2", "tree.delete", args_delete(TRASH, bt), "InvalidParams (ReservedNode) on node", "TRASH as node")
    refused("X3", "doc.create", args_create(ROOT, bt, "a/b"), "InvalidParams (InvalidName) on name", "a slash")
    refused("X4", "dir.create", args_create(ROOT, bt, ".."), "InvalidParams (InvalidName) on name", "\"..\"")
    refused("X5", "tree.rename", args_rename(oid["c0"], bt, "x" * 256), "InvalidParams (InvalidName) on name",
            "256 bytes")
    refused("X6", "anchor.create", args_anchor(b_(MAIN, [], intent(2007)), "", ""),
            "InvalidParams (InvalidName) on name", "an empty anchor name")
    refused("X7", "anchor.create", args_anchor(b_(MAIN, [], intent(2007)), "n", "m" * 16385),
            "InvalidParams (MessageTooLong) on message", "a message of 16,385 bytes")
    refused("X8", "branch.alias.put", args_alias_put("main", None, BRANCH_B, intent(2010)),
            "AliasReserved", "main as an alias name")
    refused("X9", "doc.edit", args_edit(oid["c0"], b_(MAIN, [oid["t0"]], intent(1000)), False,
                                         splices=[(1, 0, "x"), (0, 0, "y")]),
            "SplicesOutOfOrder", "pos 1 then pos 0")

    # ---- owner item 12 (b): the alias table's fingerprint, SHA-256 over the rows
    # sorted by raw name bytes, each row str(name) ‖ BranchId[16], `main` always present.
    def alias_fp(rows):
        table = dict(rows, main=MAIN)
        return hashlib.sha256(b"".join(string(n) + table[n] for n in sorted(table, key=lambda n: n.encode("utf-8")))).hexdigest()

    out["alias_fingerprints"] = {
        "F1": {"rows": {"main": "MAIN"}, "fingerprint": alias_fp({}),
               "note": "an empty alias table still has main's row"},
        "F2": {"rows": {"main": "MAIN", "draft": "B", "Zeta": "C"},
               "fingerprint": alias_fp({"draft": BRANCH_B, "Zeta": BRANCH_C}),
               "note": "three rows, in raw-byte order Zeta, draft, main (upper case sorts first)"},
    }
    assert alias_fp({}) == hashlib.sha256(string("main") + MAIN).hexdigest()
    assert alias_fp({"draft": BRANCH_B, "Zeta": BRANCH_C}) == hashlib.sha256(
        string("Zeta") + BRANCH_C + string("draft") + BRANCH_B + string("main") + MAIN).hexdigest()

    # sensitivity: no two encodable vectors share a digest
    ds = [v["digest"] for v in out["commands"].values()] + [v["digest"] for v in neg.values() if "digest" in v]
    ds += [v["digest"] for v in out["reproduced"].values()]
    assert len(set(ds)) == len(ds), "two vectors share a digest"
    # the boundary values are legal: a 255-byte tree name, a 16,384-byte message, U+0000 in an anchor name
    decode_command(command(r1, "tree.rename", p, args_rename(oid["c0"], bt, "x" * 255)))
    decode_command(command(r1, "anchor.create", p, args_anchor(b_(MAIN, [], intent(2007)), "a\0b", "m" * 16384)))

    text = json.dumps(out, indent=1, sort_keys=True, ensure_ascii=True) + "\n"
    if check:
        with open(OUT, "rb") as f:
            same = f.read() == text.encode("ascii")
        print("vectors.json reproduced byte for byte" if same else "vectors.json DIFFERS", file=sys.stderr if not same else sys.stdout)
        return 0 if same else 1
    with open(OUT, "w", newline="\n") as f:
        f.write(text)
    print("wrote", os.path.relpath(OUT), "-", len(out["commands"]), "commands,", len(neg), "negative cases")
    return 0


if __name__ == "__main__":
    sys.exit(main())
