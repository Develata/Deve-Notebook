"""B7: Op v1 vectors for the encodings the L0 set does not cover.

L0 (gen_vectors.py, vectors.json) has 18 ops and none of:
  - a creating `Move` of a `Dir` (child `New`, kind 0x01);
  - an `Undo` or a `Revert` whose target is `Tree`;
  - an `Anchor` with a non-empty frontier;
  - an `Insert` whose text is outside ASCII, with a character outside the BMP.

This script encodes them from the signed-off spec, docs/work/1b-b5.md r9
(D35, erratum D36), §A.1–§A.6, §B.3 and §F. It is a separate encoder written
for B7: it imports nothing from gen_vectors.py and reads no Rust code or
output. Hashing is SHA-256 (hashlib) and signing is Ed25519 (the
`cryptography` package), RFC 8032 deterministic.

Inputs are explicit (the OPS table below), not parsed from the spec:
  - §F rows transcribed with every field, keeping their §F intent numbers;
  - six hand-built ops (`b7*`), with intent numbers 7001–7006, outside the
    fixture table's numbering.

Cross-checks, all required for exit status 0:
  - the eight L0 ops this set depends on are re-encoded here and must equal
    vectors.json byte for byte (body, OpId, signature);
  - every intent number used for a §F row must equal L0's published number;
  - the six keys and `R1` must equal L0's;
  - every signature must verify under TAG_OP_SIG and not under the bare body.

Run from the repository root:
    uv run --no-project --with cryptography==44.0.0 python docs/research/2026-11-24-b5-vectors/gen_vectors_b7.py --check

Without --check it writes vectors_b7.json next to this file. With --check it
compares its output with that file byte for byte instead.
"""
import hashlib
import json
import os
import struct
import sys

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

HERE = os.path.dirname(os.path.abspath(__file__))
L0_FILE = os.path.join(HERE, "vectors.json")
OUT_FILE = os.path.join(HERE, "vectors_b7.json")

# §A.4
TAG_OP_ID = b"deve-notebook.op-id\x00"
TAG_OP_SIG = b"deve-notebook.op-sig\x00"
TAG_REPO = b"deve-notebook.repo-id\x00"

# §F "Setup": each seed is one byte repeated 32 times.
SEED_BYTE = {"R": 0x01, "D1": 0x02, "K": 0x03, "S": 0x04, "D2": 0x05, "D4": 0x07}
# §F "Setup": branches.
BRANCHES = {"MAIN": b"\x00" * 16, "B": b"\x42" * 16, "C": b"\x43" * 16}
# §A.2: reserved nodes.
NODE_ROOT = b"\x00" * 32

# §A.3 target tags; §A.6 payload tags, child tags, node kinds; §B.4.
T_REPOSITORY, T_TREE, T_DOC = 0x00, 0x01, 0x02
K_INSERT, K_DELETE, K_MOVE, K_UNDO, K_REVERT, K_ANCHOR, K_GRANT = 0x01, 0x02, 0x03, 0x04, 0x05, 0x10, 0x11
CHILD_NEW, CHILD_EXISTING = 0x00, 0x01
KIND_DIR, KIND_DOC = 0x01, 0x02
ACTOR_KINDS = {"person": 0x01, "agent": 0x02, "external editor": 0x03}
CAPS = {"TEXT": 0x0001, "TREE": 0x0002, "UNDO_OWN": 0x0004, "UNDO_ANY": 0x0008, "ANCHOR": 0x0010}
PROPOSALS_NONE, PROPOSALS_ANY, PROPOSALS_LIST = 0x00, 0x01, 0x02

# Every op, in dependency order. Fields follow the §F table's columns:
#   target: "Repo" | "Tree" | ("Doc", creating move)
#   who:    "root" or (signer, author, grant)
#   intent: the IntentId number n of IntentId::from_u64(n)
#   payload: a tuple, decoded by `payload` below
# §F rows keep their §F intent numbers (checked against L0's published
# table); `b7*` rows are hand-built for B7.
OPS = [
    # --- L0 dependencies (re-encoded and compared with vectors.json) ---
    ("g1", dict(target="Repo", branch="MAIN", who="root", intent=1, parents=[], deps=[],
                payload=("Grant", "D1", [("E", "external editor", "E"), ("P", "person", "P")], 1,
                         ("any",), ["TEXT", "TREE", "UNDO_OWN", "UNDO_ANY", "ANCHOR"], 0,
                         "laptop"))),
    ("g2", dict(target="Repo", branch="MAIN", who="root", intent=2, parents=[], deps=[],
                payload=("Grant", "K", [("A", "agent", "A")], 0, ("list", ["B"]),
                         ["TEXT", "TREE", "UNDO_OWN"], 0, "agent"))),
    ("c0", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=6, parents=[],
                deps=["g1"], payload=("MoveNew", "Doc", "ROOT", "notes.md"))),
    ("t0", dict(target=("Doc", "c0"), branch="MAIN", who=("D1", "P", "g1"), intent=7,
                parents=[], deps=["c0"], payload=("Insert", 0, "ab"))),
    ("tX", dict(target=("Doc", "c0"), branch="MAIN", who=("D1", "P", "g1"), intent=8,
                parents=["t0"], deps=[], payload=("Insert", 0, "X"))),
    ("k1", dict(target=("Doc", "c0"), branch="B", who=("K", "A", "g2"), intent=12,
                parents=["t0"], deps=["g2"], payload=("Insert", 0, "z"))),
    ("m1", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=31, parents=["c0"],
                deps=[], payload=("MoveNew", "Doc", "ROOT", "a.md"))),
    ("m2", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=33, parents=["m1"],
                deps=[], payload=("MoveExisting", "m1", "ROOT", "b.md"))),
    # --- §F rows not in L0 ---
    # m3: a creating Move of a Dir.
    ("m3", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=34, parents=["m2"],
                deps=[], payload=("MoveNew", "Dir", "ROOT", "d"))),
    ("m4", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=35, parents=["m3"],
                deps=[], payload=("MoveExisting", "m1", "m3", "a.md"))),
    ("m5", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=35, parents=["m4"],
                deps=[], payload=("MoveExisting", "c0", "m3", "notes.md"))),
    # tu: an Undo whose target is Tree; it undoes intent p10 (35) of P.
    ("tu", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=36, parents=["m5"],
                deps=[], payload=("Undo", "P", 35))),
    # AN2: a one-element frontier, admitted on branch B.
    ("AN2", dict(target="Repo", branch="B", who=("D1", "P", "g1"), intent=47, parents=[],
                 deps=["k1"], payload=("Anchor", "n2", "", ["k1"]))),
    # AN4: a two-element frontier; stage 9 rejects it (NotAntichain).
    ("AN4", dict(target="Repo", branch="MAIN", who=("D1", "P", "g1"), intent=49, parents=[],
                 deps=["tX"], payload=("Anchor", "n4", "", ["t0", "tX"]))),
    # --- hand-built for B7 ---
    # b7rv: a Revert whose target is Tree, of the tree Undo tu.
    ("b7rv", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=7001,
                  parents=["tu"], deps=[], payload=("Revert", ["tu"]))),
    # b7d: a creating Move of a Dir under a non-root directory, with a
    # non-ASCII name (5 bytes, 3 scalars).
    ("b7d", dict(target="Tree", branch="MAIN", who=("D1", "P", "g1"), intent=7002,
                 parents=["b7rv"], deps=[], payload=("MoveNew", "Dir", "m3",
                                                   "\N{LATIN SMALL LETTER E WITH ACUTE}t"
                                                   "\N{LATIN SMALL LETTER E WITH ACUTE}"))),
    # b7u1: an Insert of U+00E9 (2 bytes), U+20AC (3 bytes), U+1D11E
    # (4 bytes, outside the BMP) and "z" at scalar position 2 of "ab".
    ("b7u1", dict(target=("Doc", "c0"), branch="MAIN", who=("D1", "P", "g1"), intent=7003,
                  parents=["t0"], deps=[],
                  payload=("Insert", 2, "\N{LATIN SMALL LETTER E WITH ACUTE}\N{EURO SIGN}"
                                        "\N{MUSICAL SYMBOL G CLEF}z"))),
    # b7u2: a Delete of scalar position 3 of "ab" U+00E9 U+20AC U+1D11E "z",
    # the U+20AC (position 3 in UTF-16 units too).
    ("b7u2", dict(target=("Doc", "c0"), branch="MAIN", who=("D1", "P", "g1"), intent=7004,
                  parents=["b7u1"], deps=[], payload=("Delete", 3, 1))),
    # b7u3: a Delete of scalar position 4 of "ab" U+00E9 U+1D11E "z", the
    # "z", after the character outside the BMP: position 5 in UTF-16 units.
    ("b7u3", dict(target=("Doc", "c0"), branch="MAIN", who=("D1", "P", "g1"), intent=7006,
                  parents=["b7u2"], deps=[], payload=("Delete", 4, 1))),
    # b7an: a two-element frontier, admitted on MAIN, with a non-ASCII
    # message that has a character outside the BMP.
    ("b7an", dict(target="Repo", branch="MAIN", who=("D1", "P", "g1"), intent=7005, parents=[],
                  deps=["m1", "tX"],
                  payload=("Anchor", "b7",
                           "fronti\N{LATIN SMALL LETTER E WITH GRAVE}re \N{MUSICAL SYMBOL G CLEF}",
                           ["m1", "tX"]))),
]

L0_DEPS = ["g1", "g2", "c0", "t0", "tX", "k1", "m1", "m2"]
SF_ROWS = ["m3", "m4", "m5", "tu", "AN2", "AN4"]
NEW_OPS = SF_ROWS + ["b7rv", "b7d", "b7u1", "b7u2", "b7u3", "b7an"]
# §F intent names of the §F rows' numbers, for the check against L0's table.
SF_INTENT_NAMES = {1: "g1", 2: "g2", 6: "c0", 7: "t0", 8: "tX", 12: "a1", 31: "m1", 33: "m2",
                   34: "m3", 35: "p10", 36: "tu", 47: "AN2", 49: "AN4"}
# Per case: the ops that are an instance of the uncovered encoding, and the
# companion ops that exercise it without being one (the deletes whose
# positions count the inserted scalars; the moves the tree Undo covers).
CASES = {
    "move_new_dir": {"instances": ["m3", "b7d"], "companions": []},
    "undo_tree": {"instances": ["tu"], "companions": ["m4", "m5"]},
    "revert_tree": {"instances": ["b7rv"], "companions": []},
    "anchor_nonempty_frontier": {"instances": ["AN2", "AN4", "b7an"], "companions": []},
    "insert_non_ascii": {"instances": ["b7u1"], "companions": ["b7u2", "b7u3"]},
}


def private_key(name):
    return Ed25519PrivateKey.from_private_bytes(bytes([SEED_BYTE[name]]) * 32)


def public_key(name):
    return private_key(name).public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)


def actor_id(name):
    """§F: ROOT is 32 zero bytes; any other actor is its ASCII name,
    zero-padded to 32 bytes."""
    if name == "ROOT":
        return b"\x00" * 32
    raw = name.encode("ascii")
    assert len(raw) <= 32
    return raw.ljust(32, b"\x00")


def intent_id(n):
    """IntentId::from_u64(n): 8 zero bytes, then n as a big-endian u64."""
    return b"\x00" * 8 + struct.pack(">Q", n)


def be8(n):
    return struct.pack(">B", n)


def be16(n):
    return struct.pack(">H", n)


def be32(n):
    return struct.pack(">I", n)


def be64(n):
    return struct.pack(">Q", n)


def text(s):
    """§A.1 str: u32 byte length (of the UTF-8), then the bytes."""
    raw = s.encode("utf-8")
    return be32(len(raw)) + raw


def id_set(ids):
    """§A.1 set<Id>: u32 count, then the IDs strictly increasing as byte
    strings."""
    ordered = sorted(ids)
    for a, b in zip(ordered, ordered[1:]):
        assert a < b, "duplicate in a set"
    return be32(len(ordered)) + b"".join(ordered)


class Encoder:
    def __init__(self):
        self.repo_r1 = hashlib.sha256(TAG_REPO + public_key("R") + b"\x00" * 16).digest()
        self.out = {}

    def op_id(self, name):
        return self.out[name]["op_id"]

    def node(self, name):
        return NODE_ROOT if name == "ROOT" else self.op_id(name)

    def target(self, t):
        if t == "Repo":
            return be8(T_REPOSITORY)
        if t == "Tree":
            return be8(T_TREE)
        kind, doc = t
        assert kind == "Doc"
        return be8(T_DOC) + self.node(doc)

    def payload(self, p):
        k = p[0]
        if k == "Insert":
            _, pos, s = p
            return be8(K_INSERT) + be32(pos) + text(s)
        if k == "Delete":
            _, pos, n = p
            return be8(K_DELETE) + be32(pos) + be32(n)
        if k == "MoveNew":
            _, kind, parent, name = p
            nk = {"Dir": KIND_DIR, "Doc": KIND_DOC}[kind]
            return be8(K_MOVE) + be8(CHILD_NEW) + be8(nk) + self.node(parent) + text(name)
        if k == "MoveExisting":
            _, child, parent, name = p
            return (be8(K_MOVE) + be8(CHILD_EXISTING) + self.node(child) + self.node(parent)
                    + text(name))
        if k == "Undo":
            _, author, n = p
            return be8(K_UNDO) + actor_id(author) + intent_id(n)
        if k == "Revert":
            _, targets = p
            return be8(K_REVERT) + id_set([self.op_id(t) for t in targets])
        if k == "Anchor":
            _, name, message, frontier = p
            return (be8(K_ANCHOR) + text(name) + text(message)
                    + id_set([self.op_id(f) for f in frontier]))
        if k == "Grant":
            _, grantee, authors, main, proposals, caps, lease, label = p
            entries = sorted((actor_id(a), ACTOR_KINDS[kd], lb) for a, kd, lb in authors)
            for a, b in zip(entries, entries[1:]):
                assert a[0] < b[0]
            out = be8(K_GRANT) + public_key(grantee)
            out += be32(len(entries)) + b"".join(a + be8(kd) + text(lb) for a, kd, lb in entries)
            out += be8(main)
            if proposals[0] == "any":
                out += be8(PROPOSALS_ANY)
            elif proposals[0] == "none":
                out += be8(PROPOSALS_NONE)
            else:
                out += be8(PROPOSALS_LIST) + id_set([BRANCHES[b] for b in proposals[1]])
            out += be16(sum(CAPS[c] for c in caps)) + be64(lease)
            out += be8(0)  # enrolment: none
            out += text(label)
            return out
        raise ValueError(k)

    def encode(self, name, f):
        assert not set(f["parents"]) & set(f["deps"])
        if f["who"] == "root":
            signer, author, grant = "R", "ROOT", None
        else:
            signer, author, grant = f["who"]
        body = be16(1) + self.repo_r1 + self.target(f["target"]) + BRANCHES[f["branch"]]
        body += public_key(signer) + actor_id(author)
        body += be8(0) if grant is None else be8(1) + self.op_id(grant)
        body += intent_id(f["intent"])
        body += id_set([self.op_id(p) for p in f["parents"]])
        body += id_set([self.op_id(d) for d in f["deps"]])
        body += self.payload(f["payload"])
        sig = private_key(signer).sign(TAG_OP_SIG + body)
        self.out[name] = {"body": body, "op_id": hashlib.sha256(TAG_OP_ID + body).digest(),
                          "signature": sig, "signer": signer}


def main():
    check = "--check" in sys.argv[1:]
    enc = Encoder()
    for name, fields in OPS:
        enc.encode(name, fields)

    with open(L0_FILE, encoding="utf-8") as f:
        l0 = json.load(f)
    bad = 0

    def verdict(ok, what):
        nonlocal bad
        bad += not ok
        print(("agree   " if ok else "DISAGREE"), what)

    for name in SEED_BYTE:
        verdict(public_key(name).hex() == l0["keys"][name], f"key {name} = L0")
    verdict(enc.repo_r1.hex() == l0["repos"]["R1"], "R1 = L0")
    for n, iname in sorted(SF_INTENT_NAMES.items()):
        verdict(l0["intents"].get(iname) == n, f"intent {iname} = {n} = L0")
    for name in L0_DEPS:
        mine, theirs = enc.out[name], l0["ops"][name]
        same = (mine["body"].hex() == theirs["body"] and mine["op_id"].hex() == theirs["op_id"]
                and mine["signature"].hex() == theirs["signature"])
        verdict(same, f"{name} re-encoded = L0 (body, OpId, signature)")
    for name in NEW_OPS:
        assert name not in l0["ops"], name
        o = enc.out[name]
        pk = private_key(o["signer"]).public_key()
        pk.verify(o["signature"], TAG_OP_SIG + o["body"])
        try:
            pk.verify(o["signature"], o["body"])
            untagged = True
        except InvalidSignature:
            untagged = False
        verdict(not untagged, f"{name} signature verifies only under TAG_OP_SIG")
    # Byte traps of §A.6, asserted on the bytes themselves.
    verdict(enc.out["m3"]["body"].endswith(b"\x03\x00\x01" + NODE_ROOT + text("d")),
            "m3's payload is Move New Dir (03 00 01) under ROOT")
    verdict(enc.out["b7d"]["body"].endswith(b"\x03\x00\x01" + enc.op_id("m3")
                                            + bytes.fromhex("00000005c3a974c3a9")),
            "b7d's payload is Move New Dir (03 00 01) under m3, name of 5 bytes")
    verdict(enc.out["tu"]["body"][34] == T_TREE, "tu's target tag is Tree (01, no DocId)")
    verdict(enc.out["b7rv"]["body"][34] == T_TREE, "b7rv's target tag is Tree (01, no DocId)")
    verdict(enc.out["b7u1"]["body"].endswith(
                bytes.fromhex("01" "00000002" "0000000a" "c3a9" "e282ac" "f09d849e" "7a")),
            "b7u1's payload: Insert at 2, a str of 10 UTF-8 bytes for 4 scalars")
    # b7u3's position counts scalars, not UTF-16 units: in the version it
    # edits, "z" is scalar 4 but UTF-16 unit 5.
    version = "ab\N{LATIN SMALL LETTER E WITH ACUTE}\N{MUSICAL SYMBOL G CLEF}z"
    utf16_units = len(version[:4].encode("utf-16-be")) // 2
    verdict(version[4] == "z" and utf16_units == 5
            and enc.out["b7u3"]["body"].endswith(bytes.fromhex("02" "00000004" "00000001")),
            "b7u3 deletes scalar 4 (\"z\", UTF-16 unit 5)")
    verdict(len("fronti\N{LATIN SMALL LETTER E WITH GRAVE}re \N{MUSICAL SYMBOL G CLEF}"
                .encode("utf-8")) == 15, "b7an's message: 15 bytes, 11 scalars")

    out = {
        "spec": "docs/work/1b-b5.md r9 (D35, erratum D36)",
        "cases": CASES,
        "intents": {n: OPS_BY[n]["intent"] for n in NEW_OPS},
        "ops": {n: {"body": enc.out[n]["body"].hex(), "body_len": len(enc.out[n]["body"]),
                    "op_id": enc.out[n]["op_id"].hex(),
                    "signature": enc.out[n]["signature"].hex(),
                    "signer": enc.out[n]["signer"]}
                for n in sorted(NEW_OPS)},
        "l0_dependencies": L0_DEPS,
    }
    data = (json.dumps(out, indent=1, sort_keys=True, ensure_ascii=True) + "\n").encode("utf-8")
    if check:  # bytes, not text
        with open(OUT_FILE, "rb") as f:
            same = f.read() == data
        verdict(same, "vectors_b7.json reproduced byte for byte")
    else:
        with open(OUT_FILE, "wb") as f:
            f.write(data)
        print("wrote", os.path.basename(OUT_FILE))
    print(f"{len(NEW_OPS)} new ops encoded; {len(L0_DEPS)} L0 ops re-encoded")
    return 1 if bad else 0


OPS_BY = dict(OPS)

if __name__ == "__main__":
    sys.exit(main())
