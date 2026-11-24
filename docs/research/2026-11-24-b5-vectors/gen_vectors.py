"""B5 L0: Op v1 test vectors, encoded independently of any Rust code.

Reads the fixture table (§F) and G-1 of the signed-off spec, docs/work/1b-b5.md
r9 (D35), and encodes a chosen set of ops with their dependency closure, by the
spec's §A.1–§A.6, §B.4 and §B.5. Hashing is SHA-256 (hashlib) and signing is
Ed25519 (the `cryptography` package), RFC 8032 deterministic.

Run from the repository root:
    uv run --no-project --with cryptography==44.0.0 python docs/research/2026-11-24-b5-vectors/gen_vectors.py

It writes vectors.json next to this file. This is evidence for the B5
implementation (L0 in docs/work/1b-b5-impl.md), not repository tooling.
"""
import hashlib
import json
import os
import re
import struct
import sys

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

HERE = os.path.dirname(os.path.abspath(__file__))
SPEC = os.path.join(HERE, "..", "..", "work", "1b-b5.md")
# The fixture rows frozen at L0.5; later rows (AN6, D36) number after them (§F).
FROZEN_ROWS = 75

TAG_OP_ID = b"deve-notebook.op-id\0"
TAG_OP_SIG = b"deve-notebook.op-sig\0"
TAG_ENROL_SIG = b"deve-notebook.enrol-sig\0"
TAG_ENROL_DIGEST = b"deve-notebook.enrol-digest\0"
TAG_REPO = b"deve-notebook.repo-id\0"

SEEDS = {"R": 0x01, "D1": 0x02, "K": 0x03, "S": 0x04, "D2": 0x05, "D4": 0x07}
ACTOR_KIND = {"person": 0x01, "agent": 0x02, "external editor": 0x03, "plugin": 0x04, "peer": 0x05}
CAP = {"TEXT": 0x0001, "TREE": 0x0002, "UNDO_OWN": 0x0004, "UNDO_ANY": 0x0008, "ANCHOR": 0x0010}
BRANCH = {"MAIN": bytes(16), "B": bytes([0x42]) * 16, "C": bytes([0x43]) * 16}
ROOT_NODE, TRASH_NODE = bytes(32), bytes([0xFF]) * 32

# the ops to encode; their dependency closure is added automatically
SELECTED = ["g1", "g2", "g4", "c0", "t0", "tX", "g7", "e1", "m1", "m2", "k1", "uP", "uA",
            "v1", "AN3", "r1", "r3"]


def key(name):
    sk = Ed25519PrivateKey.from_private_bytes(bytes([SEEDS[name]]) * 32)
    pk = sk.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
    return sk, pk


def actor(name):
    if name == "ROOT":
        return bytes(32)
    b = name.encode("ascii")
    return b + bytes(32 - len(b))


def u8(n):
    return struct.pack(">B", n)


def u16(n):
    return struct.pack(">H", n)


def u32(n):
    return struct.pack(">I", n)


def u64(n):
    return struct.pack(">Q", n)


def s_(text):
    b = text.encode("utf-8")
    return u32(len(b)) + b


def idset(ids):
    ids = sorted(ids)
    assert all(a < b for a, b in zip(ids, ids[1:])), "set must be strictly increasing"
    return u32(len(ids)) + b"".join(ids)


# ---------------------------------------------------------------- spec parsing
HEADER = "| Op | Kind and payload | Target | Branch | Signer/author/grant | Intent | Parents | `auth_deps` | Expected |"
SEPARATOR = "|---|---|---|---|---|---|---|---|---|"


def parse_table():
    """The §F fixture rows. Strict: the header must be followed by the
    separator row, every line of the table (each line starting with `|`, up
    to the first line that does not) must be a well-formed row, and a
    malformed row fails with its line number instead of ending the table."""
    with open(SPEC, encoding="utf-8", newline="") as f:  # SPEC may be overridden by --spec
        lines = f.read().split("\n")
    starts = [i for i, line in enumerate(lines) if line == HEADER]
    if len(starts) != 1:
        raise SystemExit(f"expected exactly one fixture table header, found {len(starts)}")
    i = starts[0] + 1
    if i >= len(lines) or lines[i] != SEPARATOR:
        raise SystemExit(f"line {i + 1}: expected the separator row after the header")
    rows = []
    for n in range(i + 1, len(lines)):
        line = lines[n]
        if not line.startswith("|"):
            break
        cells = [c.strip() for c in line.strip().strip("|").split(" | ")]
        if len(cells) != 9 or not re.fullmatch(r"`[^`]+`", cells[0]):
            raise SystemExit(f"line {n + 1}: malformed fixture row: {line[:80]}")
        rows.append(cells)
    if not rows:
        raise SystemExit("the fixture table has no rows")
    return rows


def names(cell):
    return [] if cell == "—" else re.findall(r"`([^`]+)`", cell)


def parse_row(cells):
    op, kind, target, branch, who, intent, parents, deps, expected = cells
    r = {"id": names(op)[0], "target": target, "branch": branch, "intent": names(intent)[0],
         "parents": names(parents), "deps": names(deps), "expected": expected,
         "rules": 1, "repo": "R1"}
    m = re.search(r" \(rules (\d+)\)$", kind)
    if m:
        r["rules"] = int(m.group(1))
        kind = kind[: m.start()]
    m = re.search(r" \(repo `(R\d)`\)$", kind)
    if m:
        r["repo"] = m.group(1)
        kind = kind[: m.start()]
    if who == "root":
        r["signer"], r["author"], r["grant"] = "R", "ROOT", None
    elif "/" in who:
        sg, au, gr = who.split("/")
        r["signer"], r["author"], r["grant"] = sg, au, names(gr)[0]
    else:  # a Grant signed by a device key
        r["signer"], r["author"], r["grant"] = who, "ROOT", None
    r["kind_text"] = kind
    return r


def payload_fields(r):
    k = r["kind_text"]
    m = re.fullmatch(r'Insert\{(\d+), "(.*)"\}', k)
    if m:
        return ("Insert", int(m.group(1)), m.group(2))
    m = re.fullmatch(r"Delete\{(\d+), (\d+)\}", k)
    if m:
        return ("Delete", int(m.group(1)), int(m.group(2)))
    m = re.fullmatch(r'Move New (Doc|Dir) under `([^`]+)`, name "(.*)"', k)
    if m:
        return ("Move", ("New", m.group(1)), m.group(2), m.group(3))
    m = re.fullmatch(r'Move Existing `([^`]+)` under `([^`]+)`, name "(.*)"', k)
    if m:
        return ("Move", ("Existing", m.group(1)), m.group(2), m.group(3))
    m = re.fullmatch(r"Undo \((\w+), `([^`]+)`\)", k)
    if m:
        return ("Undo", m.group(1), m.group(2))
    m = re.fullmatch(r"Revert (.*)", k)
    if m:
        return ("Revert", names(m.group(1)))
    m = re.fullmatch(r'Anchor "(.*)", message "(.*)", frontier (.*)', k)
    if m:
        return ("Anchor", m.group(1), m.group(2), names(m.group(3)))
    m = re.fullmatch(r"Revocation of `([^`]+)`, (Revoked|LeaseExpired)", k)
    if m:
        return ("Revocation", m.group(1), m.group(2))
    m = re.fullmatch(r"Grant: grantee `([^`]+)`; authors (.*); main ([01]); proposals (.*); caps (.*); "
                     r"lease (\d+); enrolment (.*); label \"(.*)\"", k)
    if m:
        authors = re.findall(r'(\w+) \(([a-z ]+), "([^"]*)"\)', m.group(2))
        props = m.group(4)
        caps = m.group(5)
        return ("Grant", m.group(1), authors, int(m.group(3)), props, caps, int(m.group(6)),
                m.group(7), m.group(8))
    raise ValueError("unparsed kind: " + k)


# ---------------------------------------------------------------- encoding
class Encoder:
    def __init__(self, rows):
        self.rows = {r["id"]: r for r in rows}
        # §F "Intents": over the frozen rows, the Intent column by first
        # appearance, then the Undo target names not in that column; rows
        # appended after the freeze take the next numbers. Only Intent-column
        # names are published (the encoded ops need no other).
        numbers = {}
        for block in (rows[:FROZEN_ROWS], rows[FROZEN_ROWS:]):
            for r in block:
                numbers.setdefault(r["intent"], len(numbers) + 1)
            for r in block:
                m = re.fullmatch(r"Undo \((\w+), `([^`]+)`\)", r["kind_text"])
                if m:
                    numbers.setdefault(m.group(2), len(numbers) + 1)
        column = {r["intent"] for r in rows}
        self.numbers = numbers
        self.intents = {k: v for k, v in numbers.items() if k in column}
        self.op_ids = {}
        self.bodies = {}
        self.sigs = {}
        _, root_pk = key("R")
        self.repo = {"R1": hashlib.sha256(TAG_REPO + root_pk + bytes(16)).digest(),
                     "R2": hashlib.sha256(TAG_REPO + root_pk + bytes([0x01]) * 16).digest()}
        self.g1_request = None

    def intent_id(self, name):
        return bytes(8) + u64(self.numbers[name])

    def op_id(self, name):
        if name not in self.op_ids:
            self.encode(name)
        return self.op_ids[name]

    def node(self, name):
        return {"ROOT": ROOT_NODE, "TRASH": TRASH_NODE}.get(name) or self.op_id(name)

    def target(self, t):
        if t == "Repo":
            return u8(0x00)
        if t == "Tree":
            return u8(0x01)
        m = re.fullmatch(r"Doc\(`([^`]+)`\)", t)
        return u8(0x02) + self.op_id(m.group(1))

    def scope(self, props):
        if props == "none":
            return u8(0x00)
        if props == "any":
            return u8(0x01)
        branches = re.findall(r"\w+", props)
        return u8(0x02) + idset([BRANCH[b] for b in branches])

    def caps(self, caps):
        if caps == "all five":
            return u16(sum(CAP.values()))
        return u16(sum(CAP[c.strip()] for c in caps.split(",")))

    def payload(self, r):
        f = payload_fields(r)
        k = f[0]
        if k == "Insert":
            return u8(0x01) + u32(f[1]) + s_(f[2])
        if k == "Delete":
            return u8(0x02) + u32(f[1]) + u32(f[2])
        if k == "Move":
            child = (u8(0x00) + u8({"Dir": 0x01, "Doc": 0x02}[f[1][1]]) if f[1][0] == "New"
                     else u8(0x01) + self.node(f[1][1]))
            return u8(0x03) + child + self.node(f[2]) + s_(f[3])
        if k == "Undo":
            return u8(0x04) + actor(f[1]) + self.intent_id(f[2])
        if k == "Revert":
            return u8(0x05) + idset([self.op_id(t) for t in f[1]])
        if k == "Anchor":
            return u8(0x10) + s_(f[1]) + s_(f[2]) + idset([self.op_id(t) for t in f[3]])
        if k == "Revocation":
            return u8(0x12) + self.op_id(f[1]) + u8({"Revoked": 0x01, "LeaseExpired": 0x02}[f[2]])
        if k == "Grant":
            _, grantee, authors, main, props, caps, lease, enrol, label = f
            entries = sorted((actor(a), ACTOR_KIND[kind], lb) for a, kind, lb in authors)
            assert all(x[0] < y[0] for x, y in zip(entries, entries[1:]))
            body = key(grantee)[1]
            body += u32(len(entries)) + b"".join(a + u8(kd) + s_(lb) for a, kd, lb in entries)
            body += u8(main) + self.scope(props) + self.caps(caps) + u64(lease)
            if enrol == "none":
                body += u8(0)
            else:
                assert enrol == "Some(digest(G-1 request))", enrol
                body += u8(1) + self.g1()["digest"]
            body += s_(label)
            return u8(0x11) + body
        raise ValueError(k)

    def body(self, r):
        b = u16(r["rules"]) + self.repo[r["repo"]] + self.target(r["target"]) + BRANCH[r["branch"]]
        b += key(r["signer"])[1] + actor(r["author"])
        b += u8(0) if r["grant"] is None else u8(1) + self.op_id(r["grant"])
        b += self.intent_id(r["intent"])
        b += idset([self.op_id(p) for p in r["parents"]])
        b += idset([self.op_id(d) for d in r["deps"]])
        assert not set(r["parents"]) & set(r["deps"])
        b += self.payload(r)
        return b

    def encode(self, name):
        r = self.rows[name]
        body = self.body(r)
        self.bodies[name] = body
        self.op_ids[name] = hashlib.sha256(TAG_OP_ID + body).digest()
        self.sigs[name] = key(r["signer"])[0].sign(TAG_OP_SIG + body)

    def g1(self):
        """G-1's request (spec §F, "G-1, the enrolment pair")."""
        if self.g1_request is None:
            sk, pk = key("D2")
            req = u16(1) + self.repo["R1"] + s_("https://notes.example") + s_("p") + pk
            req += u8(1) + u8(0x00) + u16(CAP["TEXT"] | CAP["UNDO_OWN"])
            req += bytes([0x07]) * 32 + s_("phone")
            self.g1_request = {"request": req,
                               "digest": hashlib.sha256(TAG_ENROL_DIGEST + req).digest(),
                               "signature": sk.sign(TAG_ENROL_SIG + req)}
        return self.g1_request


def main():
    global SPEC
    args = sys.argv[1:]
    check = "--check" in args
    if "--spec" in args:
        SPEC = args[args.index("--spec") + 1]
    rows = [parse_row(c) for c in parse_table()]
    enc = Encoder(rows)
    for n in SELECTED:
        enc.op_id(n)
    g1 = enc.g1()
    # the 1 MiB body of the r8 review: t0 with 1,048,331 ASCII 'a'
    big = dict(enc.rows["t0"], kind_text='Insert{0, "' + "a" * 1_048_331 + '"}')
    big_body = enc.body(big)
    out = {
        "spec": "docs/work/1b-b5.md r9 (D35)",
        "tags": {k: v.decode("ascii").replace("\0", "\\0") for k, v in
                 {"op_id": TAG_OP_ID, "op_sig": TAG_OP_SIG, "enrol_sig": TAG_ENROL_SIG,
                  "enrol_digest": TAG_ENROL_DIGEST, "repo": TAG_REPO}.items()},
        "keys": {n: key(n)[1].hex() for n in SEEDS},
        "repos": {k: v.hex() for k, v in enc.repo.items()},
        "intents": enc.intents,
        "ops": {n: {"body": enc.bodies[n].hex(), "body_len": len(enc.bodies[n]),
                    "op_id": enc.op_ids[n].hex(), "signature": enc.sigs[n].hex(),
                    "signer": enc.rows[n]["signer"]}
                for n in sorted(enc.bodies)},
        "g1_request": {"request": g1["request"].hex(), "request_len": len(g1["request"]),
                       "digest": g1["digest"].hex(), "signature": g1["signature"].hex()},
        "t0_1mib": {"body_len": len(big_body),
                    "op_id": hashlib.sha256(TAG_OP_ID + big_body).hexdigest()},
    }
    data = (json.dumps(out, indent=1, sort_keys=True) + "\n").encode("utf-8")
    target = os.path.join(HERE, "vectors.json")
    if check:  # bytes, not text: a newline-only difference must fail
        with open(target, "rb") as f:
            same = f.read() == data
        print("vectors.json reproduced byte for byte" if same else "vectors.json DIFFERS")
        if not same:
            return 1
    else:
        with open(target, "wb") as f:
            f.write(data)
    anchors = {
        "G-1 request length": (out["g1_request"]["request_len"], 141),
        "G-1 digest prefix": (out["g1_request"]["digest"][:8], "8d736e5c"),
        "g4 body length": (out["ops"]["g4"]["body_len"], 269),
        "g4 OpId prefix": (out["ops"]["g4"]["op_id"][:8], "aa826e2d"),
        "1 MiB t0 body length": (out["t0_1mib"]["body_len"], 1_048_576),
        "1 MiB t0 OpId prefix": (out["t0_1mib"]["op_id"][:8], "b7e5fee1"),
    }
    bad = 0
    for k, (got, want) in anchors.items():
        ok = got == want
        bad += not ok
        print(("agree   " if ok else "DISAGREE"), k, got, want)
    print(f"{len(out['ops'])} ops encoded")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
